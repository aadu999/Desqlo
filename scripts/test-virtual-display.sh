#!/bin/sh
set -eu
unset DISPLAY WAYLAND_DISPLAY XAUTHORITY
exec xvfb-run -a -s '-screen 0 1280x720x24 -nolisten tcp -noreset' env DESQLO_TEST_XVFB=1 \
  cargo test --locked -p desqlo-agent --test virtual_display -- --ignored
