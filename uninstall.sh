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

launcher=$HOME/.local/bin/mustela
binary=/usr/local/mustela/mustela-service
unit=/etc/systemd/system/mustela.service
user_paths=(
    "$config/Mustela VPN/Mustela VPN.conf" "$config/autostart/mustela-login.desktop"
    "$data/Mustela VPN/Mustela VPN" "$data/mustela" "$data/applications/mustela.desktop"
    "$state/mustela" "$data/icons/hicolor/256x256/apps/mustela.png"
)

if [[ $# == 1 && $1 == --audit ]]; then
    for path in "$launcher" "${user_paths[@]}" "$binary" "$unit" \
        /usr/local/mustela/MustelaVPN.AppImage         /usr/share/polkit-1/actions/org.mustela.vpn.install-service.policy         /etc/mustela-firewall-owner /var/lib/mustela /run/systemd/resolved.conf.d/zzzz-mustela-service.conf; do
        if [[ -e $path || -L $path ]]; then printf '%s\n' "$path"; fi
    done
    exit 0
fi
download=
if [[ $# == 1 && $1 == --remove-appimage ]]; then
    download=${MUSTELA_UNINSTALL_IMAGE:-}
    [[ $download = /* && $download != /usr/local/mustela/* && -f $download && ! -L $download && -O $download ]] ||
        die 'Run --uninstall --remove-appimage from your downloaded Mustela VPN AppImage.'
    [[ $(od -An -tx1 -j8 -N3 -- "$download" | tr -d '[:space:]') == 414902 ]] ||
        die 'The selected file is not an AppImage.'
elif [[ $# != 0 ]]; then
    die 'Usage: ./uninstall.sh [--audit | --remove-appimage]'
fi
if pgrep -u "$EUID" -x mustela >/dev/null; then
    pkill -TERM -u "$EUID" -x mustela || :
    for ((attempt=0; attempt<50; ++attempt)); do
        if ! pgrep -u "$EUID" -x mustela >/dev/null; then break; fi
        sleep 0.1
    done
    if pgrep -u "$EUID" -x mustela >/dev/null; then
        die 'Mustela VPN did not exit. Uninstallation was stopped.'
    fi
fi

if [[ -e $unit || -L $unit || -e $binary || -L $binary ]]; then
    sudo /bin/bash -s <<'SYSTEM_CLEANUP'
set -euo pipefail
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
umask 077
exec 9>/run/mustela-dns-install.lock
flock -x 9

directory=/usr/local/mustela
binary=$directory/mustela-service
unit=/etc/systemd/system/mustela.service
if [[ ! -e $unit && ! -L $unit && ! -e $binary && ! -L $binary ]]; then exit 0; fi
if [[ -L $directory || -L $binary || ! -x $binary || ! -f $binary || -L $unit || ! -f $unit ]] ||
    ! grep -Fxq "ExecStart=$binary --dns-router" "$unit"; then
    printf 'Cannot identify a current Mustela VPN installation at %s.\n' "$directory" >&2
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
rm -f -- /var/lib/mustela/block-offline
systemctl disable --now mustela.service
recovery_tmp=$(mktemp -d /tmp/mustela-recovery.XXXXXXXX)
trap 'rm -rf -- "$recovery_tmp"' EXIT
env -u TARGET_APPIMAGE TMPDIR="$recovery_tmp" APPIMAGE_EXTRACT_AND_RUN=1 "$binary" --recover-network
rm -f -- /etc/mustela-firewall-owner /run/mustela-firewall.sock \
    /run/mustela-{dns-status,dns-error,dns-version,openvpn-status,wireguard-status,masque,bridge} \
    /run/mustela-riseup-ipv6{,.tmp} /run/mustela-killswitch-armed
rm -rf -- /var/lib/mustela /run/mustela-openvpn
rm -f -- "$unit" "$binary" "$directory/MustelaVPN.AppImage" "$directory/install-service" \
    /usr/share/polkit-1/actions/org.mustela.vpn.install-service.policy
rm -rf -- "$directory/app"
rmdir -- "$directory" 2>/dev/null || :
systemctl daemon-reload
SYSTEM_CLEANUP
fi

if [[ -L $launcher && $(readlink -- "$launcher") == "$binary" ]]; then rm -- "$launcher"; fi
rm -rf -- "${user_paths[@]}"
rmdir -- "$config/Mustela VPN" "$data/Mustela VPN" 2>/dev/null || :
if [[ -n $download ]]; then rm -- "$download"; fi
printf '%s\n' 'Mustela VPN removed.'
