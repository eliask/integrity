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
packages=/work/target/release-packages
# Until text-policy is on crates.io, Cargo resolves it and bounded-unicode through these patches:
# the packaged crates in `run`, the checkout's sources for the third-party crates in `lock` and
# `fetch`.
patch() {
    printf -- '--config=patch.crates-io.%s.path="%s"\n' text-policy "$1/text-policy$2" bounded-unicode "$1/bounded-unicode$2"
}
mapfile -t sources < <(patch /work "")

case $mode in
lock)
    # New lockfiles from the pins in each manifest. Cargo has no publication cutoff: after this,
    # run.sh fetch and run.sh, and move any crate the age check names back with
    # `cargo update -p CRATE --precise VERSION`.
    (cd "$here/js" && npm install --package-lock-only --ignore-scripts)
    (cd "$here/python" && uv lock)
    (cd "$here/rust" && cargo generate-lockfile "${sources[@]}")
    ;;
fetch)
    # Install exactly what the lockfiles name, with no install scripts, into /out, and record the
    # registries' publication times, which the age check reads offline.
    uv python install 3.12
    mkdir -p /out/js
    cp "$here/js/package.json" "$here/js/package-lock.json" "$here/js/.npmrc" /out/js/
    (cd /out/js && npm ci --ignore-scripts && npm audit signatures) | tee /out/meta/npm-audit-signatures.txt
    (cd "$here/python" && uv sync --locked)
    cargo fetch --locked --manifest-path "$here/rust/Cargo.toml" "${sources[@]}"
    uv run --no-project python -I "$here/ages.py" fetch /work /out/meta
    ;;
run)
    export UV_PYTHON_DOWNLOADS=never
    # Each binding installed from its package, never read from the checkout.
    cp "$here/js/run.mjs" "$here/js/app.mjs" /out/js/
    (cd /out/js && npm install --offline --no-save --ignore-scripts "$packages"/js/text-policy-*.tgz)
    node /out/js/run.mjs /work /out/results
    (cd "$here/python" && uv sync --locked --offline &&
        uv pip install --offline --no-deps --python /out/python/bin/python "$packages"/python/text_policy-*.whl &&
        uv run --locked --offline --no-sync python -I run.py /work /out/results)
    rm -rf /out/crates
    mkdir -p /out/crates
    for crate in "$packages"/crates/*.crate; do tar -xzf "$crate" -C /out/crates; done
    version=$(basename "$packages"/crates/text-policy-*.crate .crate)
    mapfile -t packaged < <(patch /out/crates "-${version#text-policy-}")
    CARGO_TARGET_DIR=/out/target-examples cargo run --release --locked --offline --manifest-path "$here/rust/Cargo.toml" "${packaged[@]}" -- /work /out/results
    ;;
esac
