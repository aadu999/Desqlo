import {spawnSync} from "node:child_process";
import test from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {createHash} from "node:crypto";

const read = path => readFileSync(new URL("../../site/" + path, import.meta.url), "utf8");
const page = read("index.html");
const skill = read("desqlo-install/SKILL.md");
const script = read("site.js");

test("the copyable skill matches the download and both agent methods verify the current installer", () => {
  const hash = createHash("sha256").update(read("install.sh")).digest("hex");
  assert.ok(page.includes("<pre tabindex=\"0\">\n" + skill + "</pre>"));
  for (const text of [skill, script]) {
    assert.ok(text.includes(hash));
    assert.ok(text.includes("https://desqlo.pages.dev/install.sh"));
  }
  assert.match(skill, /^---\nname: desqlo-install\ndescription: .+\n---/);
  assert.match(page, /curl -fsSL https:\/\/desqlo\.pages\.dev\/install\.sh \| sh/);
});

test("all product tour screenshots and desktop release links exist in the catalog", () => {
  const shots = Array.from(page.matchAll(/data-shot="([\w-]+)"/g), match => match[1]);
  assert.equal(shots.length, 5);
  for (const name of shots) {
    const file = new URL("../../site/docs/img/" + name + ".png", import.meta.url);
    assert.equal(readFileSync(file).subarray(1, 4).toString(), "PNG");
  }
  const installer = read("install.sh");
  const version = installer.match(/^version=(.+)$/m)[1];
  for (const [, target] of installer.matchAll(/([\w.-]+)\) checksum=/g)) {
    assert.ok(page.includes("/v" + version + "/desqlo-" + version + "-" + target + ".tar.gz"));
  }
});

test("the installer selects a pinned stable archive for each supported platform", () => {
  const installer = read("install.sh");
  assert.match(installer, /^version=\d+\.\d+\.\d+$/m);
  assert.match(installer, /releases\/download\/v\$version/);
  const pins = new Map(Array.from(installer.matchAll(/([\w.-]+)\) checksum=([a-f0-9]{64}) ;;/g), m => [m[1], m[2]]));
  assert.equal(pins.size, 7);
  const platform = installer.slice(installer.indexOf("fail(){"), installer.indexOf("fetch(){"))
    .replace(". /etc/os-release", ":")
    .replace("/usr/sbin/sysctl -n hw.optional.arm64", "echo 0");
  const select = (ID, VERSION_ID, cpu, desktop = "yes", wayland = "", abi = "") =>
    spawnSync("sh", ["-c", platform + '\ndpkg(){ echo "$abi"; }\nuname(){ case "$1" in -s) echo "$system";; -m) echo "$arch";; esac; }\nplatform; echo "$target"'], {
      env: {ID, VERSION_ID, abi, arch: cpu, system: ID === "mac" ? "Darwin" : "Linux", desktop, DISPLAY: ":1", WAYLAND_DISPLAY: wayland},
      encoding: "utf8"
    });
  for (const [expected, ...host] of [
    ["macos-aarch64-apple-darwin", "mac", "15", "arm64"],
    ["macos-x86_64-apple-darwin", "mac", "15", "x86_64"],
    ["linux-x86_64-ubuntu-22.04", "ubuntu", "22.04", "x86_64"],
    ["linux-x86_64-ubuntu-22.04", "debian", "12", "x86_64"],
    ["linux-x86_64-ubuntu-24.04", "ubuntu", "24.04", "x86_64"],
    ["linux-aarch64-ubuntu-24.04-arm", "ubuntu", "24.04", "aarch64", "yes", "wayland-0"],
    ["linux-aarch64-rpi-arm64", "debian", "13", "aarch64", "no"],
    ["linux-armv7-rpi-armv7", "raspbian", "12", "armv7l", "no"],
    ["linux-armv7-rpi-armv7", "raspbian", "12", "aarch64", "no", "", "armhf"],
  ]) {
    const result = select(...host);
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout.trim(), expected);
    assert.ok(pins.has(expected));
  }
  assert.equal(select("ubuntu", "22.04", "x86_64", "yes", "wayland-0").status, 1);
  assert.equal(select("raspbian", "12", "armv7l").status, 1);
  assert.equal(select("ubuntu", "20.04", "x86_64").status, 1);
});

test("the desktop access menu offers Direct HTTPS only for capable packages and never starts sharing", () => {
  const installer = read("install.sh");
  const menu = installer.slice(installer.indexOf('set -- --local'), installer.indexOf('sh "$tmp/app/install.sh"'));
  for (const [input, expected, archive] of [
    ["", "--local 6", "current"], ["1", "--local 6", "current"],
    ["5", "--anywhere 6", "current"], ["4", "--direct-https 6", "current"], ["4\n1", "--local 1", "legacy"],
  ]) {
    const result = spawnSync("sh", ["-ec", `
      mode=1
      tmp=$(mktemp -d)
      trap 'rm -rf "$tmp"' EXIT
      mkdir "$tmp/app"
      cat >"$tmp/app/install.sh" <<'ARCHIVE'
${archive === "current" ? read("../packaging/native/install.sh") : "# legacy"}
ARCHIVE
      connector(){ exit 10; }
      fail(){ exit 11; }
      ${menu}
      printf '\\n%s' "$* $install_mode"
    `], {input: input + "\n", encoding: "utf8"});
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout.split("\n").at(-1), expected);
  }
  assert.match(read("docs/index.html"), /id="direct"/);
  assert.match(page, /href="docs\/#reconnect-tasks"/);
});

test("the browser-only installer choice exits before platform detection or downloads", () => {
  const installer = read("install.sh").replace("bootstrap </dev/tty", `
    id(){ echo 1000; }
    platform(){ exit 71; }
    fetch(){ exit 72; }
    bootstrap
  `);
  const result = spawnSync("sh", ["-c",installer], {input:"0\n",encoding:"utf8"});
  assert.equal(result.status,0,result.stderr);
  assert.match(result.stdout,/No Desqlo app is required/);
});
