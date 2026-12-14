#!/bin/sh
# The native Server owns the connector. Confirm sharing in the Cloudflare tab.
set -eu
case "$(uname)" in
 Darwin) exec open "$HOME/Applications/Desqlo Server.app" --args --quick ;;
 Linux) exec "$HOME/.local/bin/desqlo-server-setup" --quick ;;
 *) exit 2 ;;
esac
