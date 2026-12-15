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
    assert.ok(page.includes("/desktop-" + version + "/desqlo-" + version + "-" + target + ".tar.gz"));
  }
});
