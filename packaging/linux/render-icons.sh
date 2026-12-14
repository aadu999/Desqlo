#!/bin/sh
# Renders the hicolor PNG app icons from the SVG sources. The PNGs are committed, so
# this only needs to run after editing an SVG.
#
#   packaging/linux/render-icons.sh            # auto-detect a renderer
#   RENDERER=chrome packaging/linux/render-icons.sh
#
# Renderers, in order of preference: rsvg-convert, inkscape, chrome (Playwright from
# tests/e2e, using /usr/bin/google-chrome when present), magick (ImageMagick MSVG).
# 16/24/32 px come from icons/desqlo-small.svg (full-bleed, thicker strokes);
# larger sizes come from icons/hicolor/scalable/apps/desqlo.svg.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
icons="$here/icons"
small_svg="$icons/desqlo-small.svg"
sizes="16 24 32 48 64 128 256 512 1024"

pick_renderer() {
    if command -v rsvg-convert >/dev/null 2>&1; then echo rsvg; return; fi
    if command -v inkscape >/dev/null 2>&1; then echo inkscape; return; fi
    if command -v node >/dev/null 2>&1 && [ -d "$repo/tests/e2e/node_modules/playwright" ]; then
        echo chrome; return
    fi
    if command -v magick >/dev/null 2>&1; then echo magick; return; fi
    echo "error: no SVG renderer found (rsvg-convert, inkscape, node+playwright, magick)" >&2
    exit 1
}

renderer=${RENDERER:-$(pick_renderer)}
echo "Rendering with: $renderer"

jobs=""
for name in desqlo desqlo-server desqlo-console; do
for size in $sizes; do
    src="$icons/hicolor/scalable/apps/$name.svg"
    if [ "$size" -le 32 ] && [ "$name" = desqlo ]; then src=$small_svg; fi
    out="$icons/hicolor/${size}x${size}/apps/$name.png"
    mkdir -p "$(dirname "$out")"
    jobs="$jobs$src $size $out
"
done
done

case $renderer in
    rsvg)
        printf '%s' "$jobs" | while read -r src size out; do
            rsvg-convert -w "$size" -h "$size" -o "$out" "$src"
        done
        ;;
    inkscape)
        printf '%s' "$jobs" | while read -r src size out; do
            inkscape "$src" --export-type=png --export-filename="$out" -w "$size" -h "$size" >/dev/null
        done
        ;;
    chrome)
        # shellcheck disable=SC2016 # the JS template literals are not shell expansions
        printf '%s' "$jobs" | (cd "$repo/tests/e2e" && node --input-type=module -e '
import { chromium } from "playwright";
import { readFileSync, existsSync } from "node:fs";
const jobs = readFileSync(0, "utf8").trim().split("\n").map((l) => l.split(" "));
const opts = process.platform === "darwin" || existsSync("/usr/bin/google-chrome") ? { channel: "chrome" } : {};
const browser = await chromium.launch(opts);
const page = await browser.newPage({ deviceScaleFactor: 1 });
for (const [src, sizeStr, out] of jobs) {
  const size = Number(sizeStr);
  const data = readFileSync(src).toString("base64");
  await page.setViewportSize({ width: size, height: size });
  await page.setContent(
    `<html><body style="margin:0;background:transparent">` +
    `<img id="i" style="display:block" width="${size}" height="${size}" ` +
    `src="data:image/svg+xml;base64,${data}"></body></html>`);
  await page.waitForFunction(() => document.getElementById("i").complete);
  await page.screenshot({ path: out, omitBackground: true });
}
await browser.close();
')
        ;;
    magick)
        printf '%s' "$jobs" | while read -r src size out; do
            magick -background none -density 384 "$src" -resize "${size}x${size}" \
                -define png:exclude-chunks=date,time -strip "PNG32:$out"
        done
        ;;
    *)
        echo "error: unknown RENDERER=$renderer" >&2
        exit 1
        ;;
esac

printf '%s' "$jobs" | while read -r _ _ out; do
    echo "  ${out#"$repo"/}"
done
