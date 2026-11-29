#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
python3.11 -m venv "$root/data/asr-runtime"
"$root/data/asr-runtime/bin/python" -m pip install -r "$root/tools/asr-requirements.txt"
