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
[ "$version" -ge 252 ] || die 'RustVPN encrypted DNS requires systemd 252 or newer.'
systemctl is-active --quiet systemd-resolved || die 'Start systemd-resolved before installing the DNS service.'
exec 9>/run/rustvpn-dns-install.lock
flock -x 9
temp=$(mktemp -d)
staged_binary=
trap 'rm -rf -- "$temp"; if [ -n "$staged_binary" ]; then rm -f -- "$staged_binary"; fi' EXIT
install -m 0700 "$1" "$temp/service"
install -m 0600 "$2" "$temp/router-unit"
for directory in /usr/local /etc/systemd /etc/systemd/system; do
    [ ! -L "$directory" ] && [ "$(stat -c %u "$directory")" = 0 ] &&
        [ "$((0$(stat -c %a "$directory") & 022))" -eq 0 ] || die "Unsafe directory: $directory"
done
directory=/usr/local/rustvpn
if [ ! -e "$directory" ] && [ ! -L "$directory" ]; then
    install -d -m 0755 "$directory"
fi
[ ! -L "$directory" ] && [ "$(stat -c %u "$directory")" = 0 ] &&
    [ "$((0$(stat -c %a "$directory") & 022))" -eq 0 ] || die "Unsafe directory: $directory"
[ -d "$directory" ] || die "Expected a directory: $directory"
binary=$directory/rustvpn-service
legacy_binary=/usr/local/libexec/rustvpn-service
unit=/etc/systemd/system/rustvpn.service
old_unit=/etc/systemd/system/rustvpn-dns.service
old_worker=/etc/systemd/system/rustvpn-dns-worker@.service
for path in "$binary" "$unit" "$old_unit" "$old_worker" /etc/rustvpn-firewall-owner; do
    [ ! -L "$path" ] || die "Refusing symbolic link: $path"
done
migrate_legacy_binary=no
for path in "$unit" "$old_unit"; do
    if [ -e "$path" ]; then
        if grep -Fxq "ExecStart=$legacy_binary --dns-router" "$path"; then
            migrate_legacy_binary=yes
        elif ! grep -Fxq "ExecStart=$binary --dns-router" "$path"; then
            die "Existing unit does not belong to RustVPN: $path"
        fi
    fi
done
if [ -e "$binary" ] && [ ! -f "$unit" ] && [ ! -f "$old_unit" ]; then
    die "Existing unrecognized service executable: $binary"
fi
if [ -e "$old_worker" ]; then
    grep -Fxq 'ExecStart=/usr/local/libexec/rustvpn-service --dns-worker %i' "$old_worker" ||
        die "Existing worker unit does not belong to RustVPN: $old_worker"
fi
for path in "$unit" "$old_unit"; do
    if [ -f "$path" ] && systemctl is-active --quiet "${path##*/}"; then
        [ ! -e /run/rustvpn-riseup-ipv6 ] || die 'Disconnect Riseup before updating the RustVPN service.'
        [ ! -e /run/rustvpn-wireguard-status ] && [ ! -e /run/rustvpn-masque ] || die 'Disconnect the VPN before updating the RustVPN service.'
        [ ! -e /run/rustvpn-killswitch-armed ] || die 'Release the kill switch before updating the RustVPN service.'
    fi
done
if [ -f "$unit" ]; then systemctl stop rustvpn.service; fi
if [ -f "$old_unit" ]; then
    systemctl disable --now rustvpn-dns.service
    rm -- "$old_unit"
fi
staged_binary=$(mktemp "$directory/.rustvpn-service.XXXXXXXX")
install -o root -g root -m 0755 "$temp/service" "$staged_binary"
mv -fT -- "$staged_binary" "$binary"
install -o root -g root -m 0644 "$temp/router-unit" "$unit"
printf '%s\n' "$uid" > "$temp/firewall-owner"
install -o root -g root -m 0644 "$temp/firewall-owner" /etc/rustvpn-firewall-owner
if [ -e "$old_worker" ]; then rm -- "$old_worker"; fi
systemctl daemon-reload
systemctl enable --now rustvpn.service
if [ "$migrate_legacy_binary" = yes ] && [ ! -L "${legacy_binary%/*}" ] &&
   [ -f "$legacy_binary" ] && [ ! -L "$legacy_binary" ] &&
   [ "$(stat -c %u "$legacy_binary")" = 0 ]; then
    if { command -v pacman >/dev/null && pacman -Qo -- "$legacy_binary" >/dev/null 2>&1; } ||
       { command -v dpkg-query >/dev/null && dpkg-query -S "$legacy_binary" >/dev/null 2>&1; }; then
        printf 'Kept package-owned legacy executable: %s\n' "$legacy_binary"
    else
        rm -- "$legacy_binary"
    fi
fi
