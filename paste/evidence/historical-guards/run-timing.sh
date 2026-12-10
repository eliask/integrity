#!/usr/bin/env bash
# Timing trials for the earlier prompt guard, one-shot flush and disabled signal keys.
set -euo pipefail

historic=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
cd -- "$historic/../../.."
mkdir -p target
scratch=$(mktemp -d "$PWD/target/guard-timing.XXXXXX")
trap 'rm -r -- "$scratch"' EXIT
export TMPDIR="$scratch" UV_NO_CACHE=1
sha256sum --strict -c "$historic/SHA256SUMS"

probe() {
    local kind=$1 shell=$2
    shift 2
    if [[ $shell == zsh && -n ${PASTE_ZSH_MODULES:-} ]]; then
        set -- "$@" --zsh-modules "$PASTE_ZSH_MODULES"
    fi
    uv run --offline --no-project python -I "$historic/race-probes.py" "$kind" "$shell" "$@"
}

bash_guard=(--guard "$historic/paste-guard.bash")
bash_flush=(--discard "$historic/discard-after-signal.bash")
zsh_guard=(--guard "$historic/paste-guard.zsh")
zsh_flush=(--discard "$historic/discard-after-signal.zsh")
bash_keys=(--variant "$historic/nointr.bash" --env NOINTR_BIND=kill)
zsh_keys=(--variant "$historic/nointr.zsh" --env NOINTR_BIND=break)

POS=100,1000,1700,1800,2000,3000,4000,4090,4100,4200,8000,16000
POS8=100,1700,2000,4000,4100,4200,8000,16000
SPECS=C@start,C@middle,C@end,C@start+C@end,Z@start+C@end,Q@middle+C@end
OFFS=0,1,2,3,4,5,6,8,10,12,15,20,30

# A paste in two parts at the prompt
probe chunked bash "${bash_guard[@]}" --jobs 4
probe chunked zsh "${zsh_guard[@]}" --jobs 4
probe chunked bash --jobs 4 --delays single,0,1,5,100 --splits before
probe chunked zsh --jobs 4 --delays single,0,1,5,100 --splits before
probe chunked bash --jobs 4 --delays 0,1 --splits before --runs 40
probe chunked zsh --jobs 4 --controls C --delays 0,1 --splits before --runs 40
probe chunked bash "${bash_keys[@]}" --jobs 4 --delays single,0,1,5,100 --splits before,after
probe chunked zsh "${zsh_keys[@]}" --jobs 4 --delays single,0,1,5,100 --splits before,after
# One large chunk at the prompt
probe large bash --jobs 4 --controls C,Q --positions "$POS"
probe large bash --jobs 4 --controls C,Q --positions 3500,3900,4000,4050,4090 --runs 40
probe large zsh --jobs 4 --controls C --positions "$POS"
probe large bash "${bash_guard[@]}" --jobs 4 --positions "$POS8"
probe large zsh "${zsh_guard[@]}" --jobs 4 --controls C --positions "$POS8"
probe large zsh --jobs 3 --controls Q,Z --positions "$POS8"
probe large zsh "${zsh_guard[@]}" --jobs 3 --controls Q,Z --positions "$POS8"
probe large bash "${bash_keys[@]}" --jobs 4 --controls C --positions "$POS8"
probe large zsh "${zsh_keys[@]}" --jobs 4 --controls C --positions "$POS8"
# Position and number of control characters
probe positions bash --jobs 4 --specs "$SPECS"
probe positions zsh --jobs 3 --specs "$SPECS"
probe positions bash "${bash_guard[@]}" --jobs 4 --specs "$SPECS"
probe positions zsh "${zsh_guard[@]}" --jobs 4 --specs "$SPECS"
# A paste into cat that arrives in parts
probe cat bash "${bash_guard[@]}" "${bash_flush[@]}" --jobs 4 --controls C --delays single,0,2,5,10,15,20,25,30,40,50,75,100,200
probe cat zsh "${zsh_guard[@]}" "${zsh_flush[@]}" --jobs 4 --controls C --delays single,0,2,5,10,15,20,25,30,40,50,75,100,200
probe cat bash "${bash_guard[@]}" "${bash_flush[@]}" --jobs 4 --controls C --delays 10,15,20,25,30 --runs 40
probe cat zsh "${zsh_guard[@]}" "${zsh_flush[@]}" --jobs 4 --controls C --delays 10,15,20,25,30 --runs 40
probe cat bash "${bash_guard[@]}" "${bash_flush[@]}" --jobs 4 --controls Q,Z --delays single,10,30,100
probe cat bash "${bash_guard[@]}" --jobs 4 --controls C --delays single,0,20,100
probe cat bash "${bash_guard[@]}" "${bash_flush[@]}" --jobs 4 --controls C --delays single --fill 4000,8000,12000,16000,20000,24000,32000,64000
probe cat zsh "${zsh_guard[@]}" "${zsh_flush[@]}" --jobs 4 --controls C --delays single --fill 4000,8000,12000,16000,20000,24000,32000,64000
probe cat zsh "${zsh_guard[@]}" "${zsh_flush[@]}" --jobs 4 --controls Q,Z --delays single,10,30,100
probe capacity bash --runs 50
# A paste as a command ends
probe cmdend bash "${bash_guard[@]}" "${bash_flush[@]}" --jobs 4 --controls C --offsets "$OFFS" --runs 40
probe cmdend zsh "${zsh_guard[@]}" "${zsh_flush[@]}" --jobs 4 --controls C --offsets "$OFFS" --runs 40
probe cmdend bash --rc 'stty noflsh' "${bash_guard[@]}" "${bash_flush[@]}" --jobs 4 --controls C --offsets "$OFFS" --runs 40
probe cmdend zsh --rc 'stty noflsh' "${zsh_guard[@]}" "${zsh_flush[@]}" --jobs 4 --controls C --offsets "$OFFS" --runs 40
probe cmdend bash --rc 'stty noflsh' "${bash_guard[@]}" --jobs 4 --controls C --offsets "$OFFS" --runs 40
probe cmdend zsh --rc 'stty noflsh' "${zsh_guard[@]}" --jobs 4 --controls C --offsets "$OFFS" --runs 40
probe cmdend bash "${bash_keys[@]}" "${bash_flush[@]}" --jobs 4 --controls C --offsets "$OFFS" --protect intr --runs 40
probe cmdend zsh "${zsh_keys[@]}" "${zsh_flush[@]}" --jobs 4 --controls C --offsets "$OFFS" --protect intr --runs 40
for control in Q Z; do
    probe cmdend bash "${bash_guard[@]}" "${bash_flush[@]}" --jobs 4 --controls "$control" --offsets "$OFFS" --runs 10
    probe cmdend zsh "${zsh_guard[@]}" "${zsh_flush[@]}" --jobs 4 --controls "$control" --offsets "$OFFS" --runs 10
done
# The user's own ^C with the candidate
probe keys bash --jobs 4 --runs 10
probe keys bash --variant "$historic/nointr.bash" --jobs 4 --runs 10
probe keys bash --variant "$historic/nointr.bash" --env NOINTR_BIND=clear --jobs 4 --runs 10
probe keys bash "${bash_keys[@]}" --jobs 4 --runs 10
probe keys zsh --jobs 4 --runs 10
probe keys zsh --variant "$historic/nointr.zsh" --jobs 4 --runs 10
probe keys zsh "${zsh_keys[@]}" --jobs 4 --runs 10
# tmux
uv run --offline --no-project python -I -B "$historic/tmux-check.py"
probe tmux bash --writes --sizes 300,5000,20000,64000 --runs 3
probe tmux bash --jobs 3 --runs 10 --controls C --positions 100
probe tmux zsh --jobs 3 --runs 10 --controls C --positions 100
probe tmux bash "${bash_guard[@]}" --jobs 3 --runs 10 --controls C --positions 100,4200,8000,16000
probe tmux zsh "${zsh_guard[@]}" --jobs 3 --runs 10 --controls C --positions 100,4200,8000,16000
probe tmux bash "${bash_guard[@]}" "${bash_flush[@]}" --jobs 3 --runs 10 --controls C --into cat --fill 4000,16000,24000,32000,64000
probe tmux zsh "${zsh_guard[@]}" "${zsh_flush[@]}" --jobs 3 --runs 10 --controls C --into cat --fill 4000,16000,24000,32000,64000
