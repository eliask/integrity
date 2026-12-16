#!/usr/bin/env bash
# Run every experiment against the builds from build.sh, 20 valid trials per cell and build,
# then count them into summary.jsonl. Pass the same work directory as to build.sh, if any.
# Earlier rows in WORK/results are removed first. The prompt experiment, whose writes are
# milliseconds apart, runs two shells at a time so CPU contention does not stretch the gaps;
# the others run six.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
work=${1:-$here/../../../target/zle-noflsh}
rm -rf -- "$work/results"
trials() { uv run --offline --no-project python -I "$here/trials.py" --work "$work" "$@"; }
trials run prompt --jobs 2
for experiment in command inside-zle removed-bytes stty; do
    trials run "$experiment" --jobs 6
done
trials summary
