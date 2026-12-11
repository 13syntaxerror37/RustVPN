#!/bin/sh
set -efu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
LC_ALL=C
export PATH LC_ALL
umask 077
die() { printf '%s\n' "$*" >&2; exit 1; }
[ "$(id -u)" = 0 ] && [ "$#" = 3 ] || die 'Run install.sh as the desktop user.'
uid=$3
case $uid in ''|0|*[!0-9]*) die 'Invalid desktop user.';; esac
version=$(systemctl --version | awk 'NR==1 {print $2}')
[ "$version" -ge 252 ] || die 'Mustela VPN encrypted DNS requires systemd 252 or newer.'
systemctl is-active --quiet systemd-resolved || die 'Start systemd-resolved before installing the DNS service.'
exec 9>/run/mustela-dns-install.lock
flock -x 9
temp=$(mktemp -d)
staged_binary=
if [ -n "${PKEXEC_UID-}" ] && [ "$PKEXEC_UID" != "$uid" ]; then
    die 'The desktop user does not match the authenticated installer.'
fi
trap 'rm -rf -- "$temp"; if [ -n "$staged_binary" ]; then rm -f -- "$staged_binary"; fi' EXIT
install -m 0700 "$1" "$temp/service"
install -m 0600 "$2" "$temp/router-unit"
for directory in /usr/local /etc/systemd /etc/systemd/system; do
    [ ! -L "$directory" ] && [ "$(stat -c %u "$directory")" = 0 ] &&
        [ "$((0$(stat -c %a "$directory") & 022))" -eq 0 ] || die "Unsafe directory: $directory"
done
directory=/usr/local/mustela
if [ ! -e "$directory" ] && [ ! -L "$directory" ]; then
    install -d -m 0755 "$directory"
fi
[ ! -L "$directory" ] && [ "$(stat -c %u "$directory")" = 0 ] &&
    [ "$((0$(stat -c %a "$directory") & 022))" -eq 0 ] || die "Unsafe directory: $directory"
[ -d "$directory" ] || die "Expected a directory: $directory"
binary=$directory/mustela-service
unit=/etc/systemd/system/mustela.service
for path in "$binary" "$unit" /etc/mustela-firewall-owner; do
    [ ! -L "$path" ] || die "Refusing symbolic link: $path"
done
if [ -e "$unit" ]; then
    [ -f "$unit" ] && grep -Fxq "ExecStart=$binary --dns-router" "$unit" ||
        die "Existing unit does not use the current Mustela VPN layout: $unit"
elif [ -e "$binary" ]; then
    die "Existing unrecognized service executable: $binary"
fi
if [ -f "$unit" ]; then
    if systemctl is-active --quiet mustela.service; then
        [ ! -e /run/mustela-openvpn-status ] && [ ! -e /run/mustela-riseup-ipv6 ] &&
            [ ! -e /run/mustela-wireguard-status ] && [ ! -e /run/mustela-masque ] ||
            die 'Disconnect the VPN before updating the Mustela VPN service.'
        [ ! -e /run/mustela-killswitch-armed ] || die 'Release the kill switch before updating the Mustela VPN service.'
    fi
    cp -p -- "$binary" "$temp/previous-service"
    cp -p -- "$unit" "$temp/previous-unit"
    if [ -f /etc/mustela-firewall-owner ]; then
        cp -p -- /etc/mustela-firewall-owner "$temp/previous-owner"
    fi
    systemctl stop mustela.service
fi
staged_binary=$(mktemp "$directory/.mustela-service.XXXXXXXX")
install -o root -g root -m 0755 "$temp/service" "$staged_binary"
mv -fT -- "$staged_binary" "$binary"
install -o root -g root -m 0644 "$temp/router-unit" "$unit"
printf '%s\n' "$uid" > "$temp/firewall-owner"
install -o root -g root -m 0644 "$temp/firewall-owner" /etc/mustela-firewall-owner
service_ready() {
    systemctl daemon-reload && systemctl enable --now mustela.service || return 1
    attempts=0
    while [ "$attempts" -lt 80 ]; do
        if [ -s /run/mustela-dns-version ] && systemctl is-active --quiet mustela.service; then
            return 0
        fi
        attempts=$((attempts + 1))
        sleep 0.25
    done
    return 1
}
rm -f -- /run/mustela-dns-version
if ! service_ready; then
    systemctl disable --now mustela.service || :
    if [ -f "$temp/previous-unit" ]; then
        install -o root -g root -m 0755 "$temp/previous-service" "$staged_binary"
        mv -fT -- "$staged_binary" "$binary"
        install -o root -g root -m 0644 "$temp/previous-unit" "$unit"
        if [ -f "$temp/previous-owner" ]; then
            install -o root -g root -m 0644 "$temp/previous-owner" /etc/mustela-firewall-owner
        else
            rm -f -- /etc/mustela-firewall-owner
        fi
        rm -f -- /run/mustela-dns-version
        service_ready || die 'The upgrade failed and the previous service could not be restarted.'
        die 'The upgrade failed. The previous service was restored.'
    fi
    rm -f -- "$binary" "$unit" /etc/mustela-firewall-owner
    systemctl daemon-reload
    die 'The Mustela VPN service could not start.'
fi
