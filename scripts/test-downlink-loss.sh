#!/bin/sh
# Run unprivileged. All network changes are confined to a new, empty namespace.
set -eu
cd "$(dirname "$0")/.."
exec unshare --user --map-root-user --net sh -ec '
  ip link set lo up
  export XTABLES_LOCKFILE="$(mktemp)"
  trap "rm -f -- \"\$XTABLES_LOCKFILE\"" EXIT
  iptables -A OUTPUT -o lo -p tcp --sport 19191 -m statistic --mode nth --every 10 --packet 4 -j DROP
  export DESQLO_TEST_LOSS=1
  if [ "${1:-}" = "--display" ]; then
    shift
    scripts/test-direct-display.sh "$@"
  else
    (cd tests/e2e && ./node_modules/.bin/playwright test downlink.spec.mjs "$@")
  fi
  iptables -nvxL OUTPUT
  iptables -nvxL OUTPUT | grep -Eq "^[[:space:]]*[1-9][0-9]*[[:space:]]+[0-9]+[[:space:]]+DROP"
' sh "$@"
