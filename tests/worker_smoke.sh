#!/usr/bin/env bash
# Build a tiny local fixture without pulling a base image.
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cat > "$tmp/check.c" <<'C'
#include <unistd.h>
#include <sys/prctl.h>
#include <fcntl.h>
#include <stdlib.h>
int main(void) {
  if (getuid()!=65534 || prctl(PR_GET_NO_NEW_PRIVS,0,0,0,0)!=1) return 1;
  if (open("/write",O_CREAT|O_RDWR,0600)>=0 || access("/var/run/docker.sock",F_OK)==0) return 2;
  if (access("/sys/class/net/eth0",F_OK)==0 || getenv("DESQLO_TOKEN")) return 3;
  if (open("/tmp/result",O_CREAT|O_RDWR,0600)<0) return 4;
  return 0;
}
C
cc -static -o "$tmp/check" "$tmp/check.c"
chmod 755 "$tmp/check"
image=$(tar -C "$tmp" -cf - check | docker import --change 'ENTRYPOINT ["/check"]' -)
trap 'docker image rm "$image" >/dev/null; rm -rf "$tmp"' EXIT
PYTHONPATH=scripts python3 -B - "$image" <<'PY'
import sys
import check_worker
image = sys.argv[1]
check_worker.verify(image)
try: result = check_worker.run(image, 20, lambda: True)
except check_worker.subprocess.CalledProcessError as exc: raise SystemExit(exc.stderr)
assert result[0] == "completed", result
print(result)
PY
if (( $# )); then
  DESQLO_E2E_CHECK_IMAGE="$image" "$@"
fi
