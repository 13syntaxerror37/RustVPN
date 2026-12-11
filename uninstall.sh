#!/usr/bin/env bash
set -euo pipefail

die() { printf '%s\n' "$*" >&2; exit 1; }
[[ $EUID != 0 ]] || die 'Run uninstall.sh as your desktop user.'

config=${XDG_CONFIG_HOME:-"$HOME/.config"}
data=${XDG_DATA_HOME:-"$HOME/.local/share"}
state=${XDG_STATE_HOME:-"$HOME/.local/state"}
for path in "$config" "$data" "$state"; do
    [[ $path = /* && $path != / ]] || die "Invalid account directory: $path"
done

launcher=$HOME/.local/bin/rustvpn
binary=/usr/local/rustvpn/rustvpn-service
unit=/etc/systemd/system/rustvpn.service
user_paths=(
    "$config/RustVPN/RustVPN.conf" "$config/autostart/rustvpn-login.desktop"
    "$data/RustVPN/RustVPN" "$data/rustvpn" "$data/applications/rustvpn.desktop"
    "$state/rustvpn"
)

if [[ $# == 1 && $1 == --audit ]]; then
    for path in "$launcher" "${user_paths[@]}" "$binary" "$unit" \
        /etc/rustvpn-firewall-owner /var/lib/rustvpn /run/systemd/resolved.conf.d/zzzz-rustvpn-service.conf; do
        if [[ -e $path || -L $path ]]; then printf '%s\n' "$path"; fi
    done
    exit 0
fi
[[ $# == 0 ]] || die 'Usage: ./uninstall.sh [--audit]'
if pgrep -u "$EUID" -x rustvpn >/dev/null; then
    die 'Quit RustVPN from its tray menu before uninstalling.'
fi

if [[ -e $unit || -L $unit || -e $binary || -L $binary ]]; then
    sudo /bin/bash -s <<'SYSTEM_CLEANUP'
set -euo pipefail
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
umask 077
exec 9>/run/rustvpn-dns-install.lock
flock -x 9

directory=/usr/local/rustvpn
binary=$directory/rustvpn-service
unit=/etc/systemd/system/rustvpn.service
if [[ ! -e $unit && ! -L $unit && ! -e $binary && ! -L $binary ]]; then exit 0; fi
if [[ -L $directory || -L $binary || ! -x $binary || ! -f $binary || -L $unit || ! -f $unit ]] ||
    ! grep -Fxq "ExecStart=$binary --dns-router" "$unit"; then
    printf 'Cannot identify a current RustVPN installation at %s.\n' "$directory" >&2
    exit 1
fi

for path in /usr/local "$directory" "$binary" /etc/systemd /etc/systemd/system "$unit"; do
    if [[ -L $path || $(stat -c %u -- "$path") != 0 ]] ||
        (( 0$(stat -c %a -- "$path") & 022 )); then
        printf 'Unsafe installation path: %s\n' "$path" >&2
        exit 1
    fi
done

# Stop recovery from rearming the offline kill switch.
rm -f -- /var/lib/rustvpn/block-offline
systemctl disable --now rustvpn.service
recovery_tmp=$(mktemp -d /tmp/rustvpn-recovery.XXXXXXXX)
trap 'rm -rf -- "$recovery_tmp"' EXIT
env -u TARGET_APPIMAGE TMPDIR="$recovery_tmp" APPIMAGE_EXTRACT_AND_RUN=1 "$binary" --recover-network
rm -f -- /etc/rustvpn-firewall-owner /run/rustvpn-firewall.sock \
    /run/rustvpn-{dns-status,dns-error,dns-version,openvpn-status,wireguard-status,masque,bridge} \
    /run/rustvpn-riseup-ipv6{,.tmp} /run/rustvpn-killswitch-armed
rm -rf -- /var/lib/rustvpn /run/rustvpn-openvpn
rm -f -- "$unit" "$binary"
rmdir -- "$directory" 2>/dev/null || :
systemctl daemon-reload
SYSTEM_CLEANUP
fi

if [[ -L $launcher && $(readlink -- "$launcher") == "$binary" ]]; then rm -- "$launcher"; fi
rm -rf -- "${user_paths[@]}"
rmdir -- "$config/RustVPN" "$data/RustVPN" 2>/dev/null || :
printf '%s\n' 'RustVPN removed.'
