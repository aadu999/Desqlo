#!/bin/sh
# Always run the optional desktop round trip in a new disposable display.
set -eu
cd "$(dirname "$0")/../tests/e2e"
unset DISPLAY WAYLAND_DISPLAY XAUTHORITY SESSION_MANAGER DBUS_SESSION_BUS_ADDRESS
exec xvfb-run -a -s '-screen 0 1280x720x24 -nolisten tcp -noreset' \
  env DESQLO_TEST_XVFB=1 ./node_modules/.bin/playwright test downlink.spec.mjs "$@"
