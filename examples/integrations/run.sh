#!/usr/bin/env bash
# Runs the validation-library prototypes against the shared field table and checks that every
# library reports the same accepted text and the same violations. Third-party packages run only
# inside a Podman container: `fetch` installs what the lockfiles name, with the network; a plain
# run has no network and mounts the repository read-only, with target/integrations writable.
#
#   examples/integrations/run.sh fetch   # once, with the network
#   examples/integrations/run.sh         # offline, as often as you like
#   examples/integrations/run.sh lock    # rewrite the lockfiles after changing a pin
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.."
root=$PWD
out=$root/target/integrations
# Rust 1.95 on Debian 12, by digest; the prototypes bring their own Python, which `fetch` installs.
image=${INTEGRATIONS_IMAGE:-docker.io/library/rust:1.95-bookworm@sha256:6258907abe69656e41cd992e0b705cdcfabcbbe3db374f92ed2d47121282d4a1}
mode=${1:-run}
case $mode in lock | fetch | run) ;; *) echo "Usage: $0 [fetch|lock]" >&2; exit 2 ;; esac

# The container runs the host's Node.js and uv (official builds, linked against an old glibc).
node_dir=$(dirname -- "$(dirname -- "$(readlink -f -- "$(command -v node)")")")
uv_bin=$(readlink -f -- "$(command -v uv)")
mkdir -p -- "$out"
mounts=(-v "$root:/work:ro" -v "$out:/out" -v "$node_dir:/opt/node:ro" -v "$uv_bin:/opt/uv/uv:ro")
network=(--network=none)
if [[ $mode == lock ]]; then
    mounts+=(-v "$root/examples/integrations:/work/examples/integrations")
fi
if [[ $mode != run ]]; then
    network=()
fi
if [[ $mode == run ]]; then
    # The WebAssembly module is ours and the same on every platform, so it is built here.
    cargo build --release --locked --offline -p text-policy-ffi --target wasm32-unknown-unknown
    rm -rf -- target/integrations/results
fi
podman run --rm "${network[@]}" "${mounts[@]}" -e HOME=/out/home --entrypoint bash "$image" \
    /work/examples/integrations/container.sh "$mode"

if [[ $mode == run ]]; then
    run_python=(uv run --offline --no-project python -I)
    "${run_python[@]}" examples/integrations/agree.py "$root" "$out/results"
    "${run_python[@]}" examples/integrations/ages.py check "$root" "$out/meta"
fi
