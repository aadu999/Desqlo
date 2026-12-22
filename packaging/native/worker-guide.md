# Optional Aether workers

The desktop apps and gateway run without Python. The installer neither copies
nor starts these helpers. To run a model worker, keep the whole extracted
`scripts` folder on a trusted controller with Python 3.10 or newer. No pip
packages are needed. Keep it separate from enrolled desktops and use the
same release as your gateway. Check the options offline from the archive root.

```sh
python3 -B scripts/model_worker.py --help
```

For incident reviews, the gateway administrator configures named workers and
estimated daily charges with DESQLO_MODEL_POLICY. An example for two roles is

```sh
export DESQLO_MODEL_POLICY='{"daily_cents":90,"workers":[{"name":"first","role":"analysis","cents":10},{"name":"auditor","role":"review","cents":20}]}'
```

Apply the setting to the gateway service and restart it during a maintenance
window. Provision each worker once on the gateway in a private directory
using the gateway's actual database path and fresh filenames.

```sh
umask 077
desqlo-server --db /path/to/desqlo.db add-delegate first --role analysis > first.token
desqlo-server --db /path/to/desqlo.db add-delegate auditor --role review > auditor.token
```

Transfer only the assigned token to each controller through a secret manager.
Use a separate provider key. Both files must be owner-only. Tokens expire after
24 hours. Never include secrets in the archive or pass their contents on the
command line. Replace example origins, paths and model with approved values.

```sh
python3 -B scripts/model_worker.py --server https://desk.example.com \
  --token-file /private/first.token --role analysis \
  --model-origin https://model.example.com --model-key-file /private/model.key \
  --model approved-model --poll --max-jobs 1
```

Run the reviewer separately with `--role review` and its auditor token. Use
an OpenAI-compatible chat completions endpoint. Each worker polls until it
claims one matching job. Restart it for further work. The provider receives
task instructions and selected inputs, including analyst results for review.
Approve recipients and the evidence preview before sharing. Charges can apply
even after cancellation. Separate identities do not guarantee independent
judgment. A recommendation cannot verify recovery.
