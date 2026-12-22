#!/bin/sh
# Optional controller tools live outside app bundles and installer-managed paths.
set -eu
dest=${1:?archive root}/scripts
mkdir -p "$dest"
cp scripts/model_worker.py scripts/delegate.py "$dest/"
cp packaging/native/worker-guide.md "$dest/README.md"
chmod 0644 "$dest/model_worker.py" "$dest/delegate.py" "$dest/README.md"
