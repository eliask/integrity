#!/usr/bin/env bash
# Run every block against the builds from build.sh, then count them into summary.jsonl. Pass the
# same work directory as to build.sh, if any. Earlier rows in WORK/results are removed first.
# Trials run one at a time; the whole run takes several hours in an emulated VM.
# The last block attaches gdb (see signal-path.py).
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
work=${1:-$here/../../../target/readline-noflsh}
rm -rf -- "$work/results"
py() { uv run --offline --no-project python -I "$@"; }
trials() { py "$here/trials.py" --work "$work" "$@"; }

# Bash 5.3 patch 20, stock against the rltty.c commit
trials run one --pair 5.3
trials run positions --pair 5.3
trials run split --pair 5.3
trials run regress --pair 5.3 --runs 10
trials run cost --pair 5.3 --runs 10
trials run output --pair 5.3 --runs 5
trials run pending --pair 5.3 --runs 10
# Bash devel, stock against the rltty.c commit; the callback program likewise
trials run one --pair devel
trials run positions --pair devel
trials run split --pair devel
trials run callback --pair devel
# Bash devel and the callback program, stock against both commits
trials run one --pair devel-both
trials run positions --pair devel-both
trials run split --pair devel-both
trials run regress --pair devel-both --runs 10
trials run cost --pair devel-both --runs 10
trials run pending --pair devel-both --runs 10
trials run callback --pair devel-both
# The code path that abandons a paste, stock builds
py "$here/signal-path.py" --work "$work" --runs 3
trials summary
