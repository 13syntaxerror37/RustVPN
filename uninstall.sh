#!/usr/bin/env bash
# Run as the desktop user. Source and downloaded profiles outside app directories are retained.
set -euo pipefail
export LC_ALL=C

usage() { printf 'Usage: bash %s {[--audit]}\n' "$0"; }
die() { printf 'Error: %s\n' "$*" >&2; exit 1; }
[[ $EUID != 0 ]] || die 'Run this as your desktop user. System cleanup requests sudo when needed.'

config=${XDG_CONFIG_HOME:-"$HOME/.config"}
data=${XDG_DATA_HOME:-"$HOME/.local/share"}
state=${XDG_STATE_HOME:-"$HOME/.local/state"}
cache=${XDG_CACHE_HOME:-"$HOME/.cache"}
for path in "$config" "$data" "$state" "$cache"; do
    [[ $path = /* && $path != / ]] || die "Invalid account directory: $path"
done
user_paths=(
    "$config/RustVPN" "$config/RustQtVPN" "$config/rustvpn" "$config/rust-qt-vpn"
    "$data/RustVPN" "$data/RustQtVPN/Tunnel" "$data/rustvpn" "$data/rust-qt-vpn"
    "$state/rustvpn" "$state/rust-qt-vpn" "$cache/RustVPN" "$cache/RustQtVPN/Tunnel"
    "$cache/rustvpn" "$cache/rust-qt-vpn"
)
user_paths+=("$HOME/.local/bin/rustvpn" "$config/autostart/rustvpn-login.desktop" "${XDG_RUNTIME_DIR:-/run/user/$EUID}/rustvpn-leak-baseline" "$config/autostart/rustvpn.desktop" "$config/autostart/rust-qt-vpn.desktop"
    "$data/applications/rustvpn.desktop" "$data/applications/rust-qt-vpn.desktop")

profiles() {
    local ids uuid props name kind plugin
    command -v nmcli >/dev/null || return 0
    ids=$(nmcli -t -f UUID connection show) || return
    while IFS= read -r uuid; do
        [[ $uuid =~ ^[0-9a-fA-F]{8}(-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}$ ]] || continue
        props=$(nmcli --escape no -g connection.id,connection.type connection show uuid "$uuid") || return
        name=${props%%$'\n'*}
        kind=${props##*$'\n'}
        case "$kind:$name" in
            'vpn:Tunnel Riseup'|'vpn:RustVPN Riseup'|'vpn:RustVPN Riseup / DNS '*|'vpn:RustVPN Riseup / IPv6 pending '*)
                plugin=$(nmcli --escape no -g vpn.service-type connection show uuid "$uuid") || return
                [[ $plugin == org.freedesktop.NetworkManager.openvpn ]] || continue
                ;;
            'wireguard:RustVPN Cloudflare'|'wireguard:RustVPN Cloudflare / DNS '*|\
            'wireguard:RustVPN Proton VPN'|'wireguard:RustVPN Proton VPN / DNS '*) ;;
            *) continue ;;
        esac
        printf '%s\t%s\n' "$uuid" "$name"
    done <<< "$ids"
    return 0
}

system_paths=(
    /etc/systemd/system/rustvpn.service /etc/systemd/system/rustvpn-dns.service /etc/systemd/system/rustvpn-dns-worker@.service
    /etc/systemd/system/tunnel-riseup.service
    "/etc/sudoers.d/95-rustvpn-dns-$EUID"
    /usr/local/rustvpn/rustvpn-service /usr/local/libexec/rustvpn-service /usr/local/libexec/rustvpn-dns-routing
    /etc/systemd/resolved.conf.d/95-rustvpn-routing.conf
    /etc/NetworkManager/conf.d/95-rustvpn-resolved.conf
    /run/systemd/resolved.conf.d/zzzz-rustvpn-service.conf
    /run/systemd/resolved.conf.d/zzzz-rustvpn-dns-runtime.conf
    /run/systemd/resolved.conf.d/zzzz-tunnel-dns-runtime.conf
    /var/lib/rustvpn /etc/rustvpn-firewall-owner /run/rustvpn-firewall.sock
    /var/lib/tunnel-riseup
)
list_existing() {
    local path
    for path; do [[ ! -e $path && ! -L $path ]] || printf '%s\n' "$path"; done
}
audit() {
    printf '%s\n' 'RustVPN NetworkManager profiles'
    profiles || :
    printf '\n%s\n' 'Known app files visible to this account'
    list_existing "${user_paths[@]}" "${system_paths[@]}" \
        "$config/systemd/user/rustvpn-dns-user.service" "$config/systemd/user/tunnel-dns-user.service"
    printf '\n%s\n' 'Service and executable locations'
    for unit in rustvpn.service rustvpn-dns.service 'rustvpn-dns-worker@.service' tunnel-riseup.service; do
        systemctl show "$unit" -p FragmentPath -p LoadState --no-pager 2>/dev/null || :
    done
    if command -v pacman >/dev/null; then
        pacman -Q rustvpn rust-qt-vpn 2>/dev/null || :
    fi
    return 0
}

cleanup() {
    if pgrep -u "$EUID" -x 'rustvpn|rust-qt-vpn' >/dev/null; then
        die 'Quit RustVPN from its tray menu before cleanup.'
    fi
    local unit saved uuid name path
    saved=$(profiles) || { printf 'Could not read legacy NetworkManager profiles. Continuing system cleanup.\n' >&2; saved=; }
    for unit in rustvpn-dns-user.service tunnel-dns-user.service; do
        if systemctl --user is-active --quiet "$unit"; then systemctl --user stop "$unit"; fi
        if [[ -e "$config/systemd/user/$unit" || -L "$config/systemd/user/$unit" ]]; then
            systemctl --user disable "$unit"
            rm -- "$config/systemd/user/$unit"
        fi
    done
    systemctl --user daemon-reload || :
    while IFS=$'\t' read -r uuid name; do
        [[ -n $uuid ]] || continue
        printf 'Removing NetworkManager profile %s (%s)\n' "$name" "$uuid"
        nmcli --wait 15 connection delete uuid "$uuid" || printf 'Could not delete legacy profile %s.\n' "$uuid" >&2
    done <<< "$saved"
    sudo /bin/bash -s -- "$EUID" <<'SYSTEM_CLEANUP'
set -euo pipefail
export LC_ALL=C
uid=$1
[[ $uid =~ ^[0-9]+$ && $uid != 0 ]] || exit 1
for unit in rustvpn.service rustvpn-dns.service tunnel-riseup.service; do
    if [[ $(systemctl show "$unit" -p LoadState --value) != not-found ]]; then
        systemctl disable --now "$unit" || printf 'Could not disable %s cleanly. Continuing network cleanup.\n' "$unit" >&2
    fi
done
mapfile -t workers < <(systemctl list-units --all --plain --no-legend 'rustvpn-dns-worker@*.service' | awk '{print $1}')
for unit in "${workers[@]}"; do systemctl stop "$unit"; done
if command -v pacman >/dev/null; then
    for package in rustvpn rust-qt-vpn; do
        if pacman -Q "$package" >/dev/null 2>&1; then pacman -R -- "$package"; fi
    done
fi
rm -f -- /etc/systemd/system/rustvpn.service /etc/systemd/system/rustvpn-dns.service /etc/systemd/system/rustvpn-dns-worker@.service \
    /etc/systemd/system/tunnel-riseup.service "/etc/sudoers.d/95-rustvpn-dns-$uid"
# Leave the previous helper available if another user's rule still names it.
if ! compgen -G '/etc/sudoers.d/95-rustvpn-dns-*' >/dev/null; then
    rm -f -- /usr/local/libexec/rustvpn-dns-routing
fi
rustvpn_files=()
if [[ ! -L /usr/local/rustvpn ]]; then
    rustvpn_files+=(/usr/local/rustvpn/rustvpn-service)
fi
for file in "${rustvpn_files[@]}" /usr/local/libexec/tunnel-dns-select /usr/local/libexec/rustvpn-dns-select /usr/local/libexec/rustvpn-service /usr/local/bin/rustvpn /usr/local/bin/rust-qt-vpn \
    /usr/local/share/applications/rustvpn.desktop /usr/local/share/applications/rust-qt-vpn.desktop \
    /usr/local/lib/systemd/system/rustvpn.service /usr/local/lib/systemd/system/rustvpn-dns.service /usr/local/lib/systemd/system/rustvpn-dns-worker@.service \
    /usr/local/lib/systemd/user/rustvpn-dns-user.service /usr/local/lib/systemd/user/tunnel-dns-user.service; do
    if command -v pacman >/dev/null && pacman -Qo -- "$file" >/dev/null 2>&1; then
        printf 'Review package-owned path: %s\n' "$file"
    else
        rm -f -- "$file"
    fi
done
if [[ -d /usr/local/rustvpn && ! -L /usr/local/rustvpn ]]; then
    rmdir -- /usr/local/rustvpn 2>/dev/null || :
fi
# A crashed service can leave kernel routes even when no profile exists.
# Remove only RustVPN's reserved interface names with a VPN link type.
if command -v ip >/dev/null; then
    for family in -4 -6; do
        ip "$family" rule del priority 11027 not fwmark 42427 lookup 42427 protocol 187 2>/dev/null || :
    done
    for device in rustvpn0 tunriseup rustwarp rustproton rustmasque; do
        [[ -e /sys/class/net/$device ]] || continue
        detail=$(ip -details -json link show dev "$device") || continue
        if grep -Eq '"info_kind"[[:space:]]*:[[:space:]]*"tun"' <<< "$detail"; then
            ip tuntap delete dev "$device" mode tun || printf 'Could not delete interface %s.\n' "$device" >&2
        elif grep -Eq '"info_kind"[[:space:]]*:[[:space:]]*"(ovpn|ovpn-dco)"' <<< "$detail"; then
            ip link delete dev "$device" || printf 'Could not delete interface %s.\n' "$device" >&2
        else
            printf 'Kept interface %s with an unrecognized link type.\n' "$device" >&2
        fi
    done
fi
if command -v nft >/dev/null; then
    tables=$(nft list tables)
    for spec in 'inet rustvpn_killswitch' 'ip6 rustvpn_ipv6'; do
        read -r family table <<< "$spec"
        grep -Fxq "table $spec" <<< "$tables" || continue
        marker='RustVPN kill switch'
        [[ $family != ip6 ]] || marker='RustVPN Riseup IPv6 guard'
        rules=$(nft list table "$family" "$table")
        grep -Eq "^[[:space:]]*comment \"$marker\";?$" <<< "$rules" || { echo "Unrecognized table $spec" >&2; exit 1; }
        nft delete table "$family" "$table"
    done
fi
rm -f -- /etc/rustvpn-firewall-owner /run/rustvpn-firewall.sock /run/rustvpn-killswitch-armed /run/rustvpn-riseup-ipv6{,.tmp} /run/rustvpn-masque /run/rustvpn-bridge /run/rustvpn-openvpn-status /run/rustvpn-wireguard-status
rm -rf -- /var/lib/rustvpn /var/lib/tunnel-riseup /run/rustvpn-dns-selector /run/tunnel-dns-selector /run/rustvpn-openvpn
rm -f -- /run/rustvpn-dns-status /run/rustvpn-dns-error /run/rustvpn-dns-version /run/rustvpn-dns-install.lock /run/rustvpn-dns-setup.lock
remove_dropin() {
    local path=$1 expected=$2
    [[ -e $path || -L $path ]] || return 1
    if [[ ! -L $path ]] && printf '%s' "$expected" | cmp -s - "$path"; then rm -- "$path"; return 0; fi
    printf 'Kept customized drop-in: %s\n' "$path"
    return 1
}
changed=no
for name in zzzz-rustvpn-service.conf zzzz-rustvpn-dns-runtime.conf zzzz-tunnel-dns-runtime.conf; do
    path=/run/systemd/resolved.conf.d/$name
    if [[ -e $path || -L $path ]]; then rm -- "$path"; changed=yes; fi
done
if remove_dropin /etc/systemd/resolved.conf.d/95-rustvpn-routing.conf $'[Resolve]\nDomains=\n'; then changed=yes; fi
if remove_dropin /etc/NetworkManager/conf.d/95-rustvpn-resolved.conf $'[main]\nsystemd-resolved=true\n'; then
    if command -v nmcli >/dev/null; then nmcli general reload conf || :; fi
fi
systemctl daemon-reload
if [[ $changed == yes ]] && systemctl is-active --quiet systemd-resolved; then
    version=$(systemctl --version | awk 'NR==1 {print $2}')
    if [[ $version =~ ^[0-9]+$ && $version -ge 256 ]]; then
        systemctl kill --signal=HUP --kill-whom=main systemd-resolved
    else
        systemctl restart systemd-resolved
    fi
    resolvectl flush-caches
fi
printf 'Review any additional legacy install paths below.\n'
find /etc /usr/local -maxdepth 5 \( -type f -o -type l \) \
    \( -iname '*rustvpn*' -o -iname '*rust-qt-vpn*' -o -iname '*tunnel-riseup*' -o -iname '*tunnel-dns*' \) -print
SYSTEM_CLEANUP
    for path in "${user_paths[@]}"; do rm -rf -- "$path"; done
    printf '%s\n' 'Known RustVPN settings, credentials and logs removed. Source files were kept.'
    audit
}

case ${1-} in
    --audit) audit ;;
    "") cleanup ;;
    *) usage; exit 2 ;;
esac
