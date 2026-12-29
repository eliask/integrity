#!/usr/bin/env bash
# Runs inside the container that run.sh starts: the repository at /work, read-only except in
# `lock`, and /out writable. `lock` and `fetch` have the network; `run` has none.
set -euo pipefail
mode=$1
here=/work/examples/integrations
export PATH=/opt/node/bin:/opt/uv:$PATH
export CARGO_HOME=/out/cache/cargo UV_CACHE_DIR=/out/cache/uv npm_config_cache=/out/cache/npm
export UV_PYTHON_INSTALL_DIR=/out/cache/python UV_PYTHON=3.12 UV_PROJECT_ENVIRONMENT=/out/python
mkdir -p /out/cache /out/results /out/meta

case $mode in
lock)
    # New lockfiles from the pins in each manifest. Cargo has no publication cutoff: after this,
    # run.sh fetch and run.sh, and move any crate the age check names back with
    # `cargo update -p CRATE --precise VERSION`.
    (cd "$here/js" && npm install --package-lock-only --ignore-scripts)
    (cd "$here/python" && uv lock)
    (cd "$here/rust" && cargo generate-lockfile)
    ;;
fetch)
    # Install exactly what the lockfiles name, with no install scripts, into /out, and record the
    # registries' publication times, which the age check reads offline.
    uv python install 3.12
    mkdir -p /out/js
    cp "$here/js/package.json" "$here/js/package-lock.json" "$here/js/.npmrc" /out/js/
    (cd /out/js && npm ci --ignore-scripts && npm audit signatures) | tee /out/meta/npm-audit-signatures.txt
    (cd "$here/python" && uv sync --locked)
    cargo fetch --locked --manifest-path "$here/rust/Cargo.toml"
    uv run --no-project python -I "$here/ages.py" fetch /work /out/meta
    ;;
run)
    export UV_PYTHON_DOWNLOADS=never
    # The C library for the Python binding, built here; the WebAssembly module comes from the host.
    CARGO_TARGET_DIR=/out/target cargo build --release --locked --offline --manifest-path /work/Cargo.toml -p text-policy-ffi
    cp "$here/js/run.mjs" "$here/js/app.mjs" /out/js/
    TEXT_POLICY_WASM=/work/target/wasm32-unknown-unknown/release/text_policy_ffi.wasm node /out/js/run.mjs /work /out/results
    (cd "$here/python" && uv sync --locked --offline &&
        TEXT_POLICY_LIB=/out/target/release/libtext_policy_ffi.so uv run --locked --offline --no-sync python -I run.py /work /out/results)
    CARGO_TARGET_DIR=/out/target-examples cargo run --release --locked --offline --manifest-path "$here/rust/Cargo.toml" -- /work /out/results
    ;;
esac
