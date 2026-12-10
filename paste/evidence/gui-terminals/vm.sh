#!/usr/bin/env bash
set -euo pipefail

rig=$(cd -- "$(dirname -- "$0")" && pwd)
vm=$rig/vm
port=22213
ssh_guest=(ssh -F /dev/null -p "$port" -i "$vm/id_ed25519"
    -o IdentitiesOnly=yes -o BatchMode=yes -o ConnectTimeout=8
    -o StrictHostKeyChecking=accept-new -o UserKnownHostsFile="$vm/known_hosts"
    debian@127.0.0.1)

running() {
    [[ -s $vm/qemu.pid ]] && (exec 9<>/dev/tcp/127.0.0.1/"$port") 2>/dev/null
}

case ${1:-} in
    start)
        launch=(-daemonize)
        if [[ $# == 2 && $2 == --foreground ]]; then
            launch=()
        elif [[ $# != 1 ]]; then
            echo "Usage: $0 start [--foreground]" >&2
            exit 2
        fi
        if running; then
            echo 'VM is already running.'
            exit 0
        fi
        if [[ -c /dev/kvm ]] && (exec 9<>/dev/kvm) 2>/dev/null; then
            cpu=(-accel kvm -cpu host)
        else
            cpu=(-accel 'tcg,thread=multi' -cpu max)
        fi
        printf 'Starting VM with %s. SSH on 127.0.0.1:%s.\n' "${cpu[1]}" "$port"
        exec qemu-system-x86_64 -name integrity-rig -machine q35 "${cpu[@]}" \
            -m 4096 -smp 4 -display none -monitor none -no-reboot \
            -nic "user,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:$port-:22" \
            -drive "file=$vm/overlay.qcow2,if=virtio,format=qcow2" \
            -drive "file=$vm/seed.img,if=virtio,format=raw,readonly=on" \
            -serial "file:$vm/serial.log" -pidfile "$vm/qemu.pid" "${launch[@]}"
        ;;
    wait)
        for ((attempt=0; attempt<90; attempt++)); do
            if "${ssh_guest[@]}" true 2>/dev/null; then
                echo 'Guest SSH is ready.'
                exit 0
            fi
            sleep 2
        done
        echo "Guest SSH did not become ready. See $vm/serial.log." >&2
        exit 1
        ;;
    ssh)
        shift
        exec "${ssh_guest[@]}" "$@"
        ;;
    stop)
        if "${ssh_guest[@]}" true 2>/dev/null; then
            "${ssh_guest[@]}" sudo systemctl poweroff --no-block
            for ((attempt=0; attempt<45; attempt++)); do
                if [[ ! -s $vm/qemu.pid ]]; then
                    echo 'VM is stopped.'
                    exit 0
                fi
                sleep 1
            done
            echo "VM has not exited. See $vm/serial.log." >&2
            exit 1
        elif running; then
            echo "VM is running but SSH is unavailable. See $vm/serial.log." >&2
            exit 1
        fi
        echo 'VM is stopped.'
        ;;
    *)
        echo "Usage: $0 {start [--foreground]|wait|stop|ssh [guest-command ...]}" >&2
        exit 2
        ;;
esac
