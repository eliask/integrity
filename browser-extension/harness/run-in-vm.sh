#!/usr/bin/env bash
# Build the extension, copy it and the fixtures into the test VM, copy every fixture in a real
# Firefox there, and fetch the results and screenshots into target/extension-harness/.
#
# Usage: browser-extension/harness/run-in-vm.sh [WIDTH...] [-- fixture.html...]
# The VM needs Firefox unpacked at ~/ffx/firefox, geckodriver at ~/ffx/bin, and Xvfb, openbox,
# xclip, xdotool and ImageMagick installed. See browser-extension/README.md.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.."

vm=${VM_SH:-target/vm-suite/vm.sh}
out=target/extension-harness
widths=()
only=()
while (($#)); do
    if [[ $1 == -- ]]; then
        shift
        only=("$@")
        break
    fi
    widths+=("$1")
    shift
done
((${#widths[@]})) || widths=(1280)

uv run --offline --no-project python -I scripts/build-extension.py
node --test browser-extension/tests/*.test.mjs >/dev/null

remote=ffx/run
"$vm" ssh "rm -rf ~/$remote && mkdir -p ~/$remote"
tar -C . -cf - target/extension.zip browser-extension/harness | "$vm" ssh "tar -C ~/$remote -xf -"

for width in "${widths[@]}"; do
    "$vm" ssh "bash -s" <<EOF
set -euo pipefail
cd ~/$remote
export DISPLAY=:99
sudo sysctl -q -w kernel.apparmor_restrict_unprivileged_userns=0
pkill -x Xvfb || true; pkill -x geckodriver || true; pkill -f 'http.server 8765' || true; pkill -x openbox || true
sleep 0.5
Xvfb :99 -screen 0 ${width}x900x24 -nolisten tcp >/dev/null 2>&1 &
sleep 1
openbox >/dev/null 2>&1 &
python3 -I -m http.server 8765 --bind 127.0.0.1 --directory browser-extension/harness/fixtures >/dev/null 2>&1 &
~/ffx/bin/geckodriver --port 4444 --allow-system-access >geckodriver.log 2>&1 &
sleep 1.5
python3 -I browser-extension/harness/drive.py --firefox ~/ffx/firefox/firefox \
    --package target/extension.zip --fixtures browser-extension/harness/fixtures.json \
    --out shots --width ${width} --height 900 ${only[@]+--only ${only[*]}}
pkill -x geckodriver || true; pkill -f 'http.server 8765' || true; pkill -x openbox || true; pkill -x Xvfb || true
EOF
done

mkdir -p "$out"
"$vm" ssh "tar -C ~/$remote/shots -cf - ." | tar -C "$out" -xf -
for width in "${widths[@]}"; do
    node browser-extension/harness/compare.mjs "$out/results-$width.json"
done
