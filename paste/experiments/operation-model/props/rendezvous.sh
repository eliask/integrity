#!/usr/bin/env bash
# How does a program find a userspace property service? Through a name it inherits (an environment variable
# or a path), or through the terminal fd it already holds. For each way of starting a program, say whether
# each name survives. The terminal fd needs no name: it is present whenever the program has a terminal.
# Run from a pty (script -qec) so that fd 0 is a terminal in every row.
svc=/run/user/$(id -u)/e4-props.sock
export E4_SVC=$svc
touch "$svc"
key=~/.ssh/e4key
sshopts=(-i "$key" -o IdentitiesOnly=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR localhost)
probe='printf "env=%s tty=%s\n" "${E4_SVC:+kept}" "$(test -t 0 && echo yes || echo no)"'
row() { printf '%-34s ' "$1"; shift; "$@" 2>&1 | tail -1; }
row "direct child"                      bash -c "$probe"
row "env -i"                            env -i bash -c "$probe"
row "sudo (env_reset, default)"         sudo -n bash -c "$probe"
row "sudo -u root env_keep absent"      sudo -n -u root bash -c "$probe"
row "ssh localhost, with pty"           ssh -tt "${sshopts[@]}" "$probe"
row "ssh localhost, no pty"             ssh "${sshopts[@]}" "$probe"
row "setsid"                            setsid -w bash -c "$probe"
row "systemd-run --user --pty"          systemd-run --user --pty --quiet bash -c "$probe"
row "private mount namespace, new /run" sudo -n unshare -m bash -c "mount -t tmpfs tmpfs /run && printf 'path=%s ' \"\$(test -e $svc && echo visible || echo gone)\"; $probe"
rm -f "$svc"
