#!/bin/sh
set -efu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
LC_ALL=C
export PATH LC_ALL
umask 077
die() { printf '%s\n' "$*" >&2; exit 1; }
# Usage: dns-routing-install.sh EXECUTABLE UNIT DESKTOP-UID [LIBRARY-DIRECTORY]
# The AppImage passes the libraries it bundles. Source installs link system libraries.
[ "$(id -u)" = 0 ] && { [ "$#" = 3 ] || [ "$#" = 4 ]; } || die 'Run install.sh as the desktop user.'
uid=$3
libraries=${4-}
case $uid in ''|0|*[!0-9]*) die 'Invalid desktop user.';; esac
version=$(systemctl --version | awk 'NR==1 {print $2}')
[ "$version" -ge 252 ] || die 'RustVPN encrypted DNS requires systemd 252 or newer.'
systemctl is-active --quiet systemd-resolved || die 'Start systemd-resolved before installing the DNS service.'
exec 9>/run/rustvpn-dns-install.lock
flock -x 9
temp=$(mktemp -d)
staged_binary=
staged_library=
trap 'rm -rf -- "$temp"; if [ -n "$staged_binary" ]; then rm -f -- "$staged_binary"; fi
if [ -n "$staged_library" ]; then rm -rf -- "$staged_library"; fi' EXIT
install -m 0700 "$1" "$temp/service"
install -m 0600 "$2" "$temp/router-unit"
if [ -n "$libraries" ]; then
    [ -d "$libraries" ] || die "Missing library directory: $libraries"
    mkdir "$temp/lib"
    # Copy links as links and refuse them, so the root copy never reads a path outside the stage.
    cp -RP -- "$libraries/." "$temp/lib/"
    [ -z "$(find "$temp/lib" ! -type f ! -type d)" ] || die 'The bundled libraries contain links or special files.'
fi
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
library=$directory/lib
unit=/etc/systemd/system/rustvpn.service
for path in "$binary" "$library" "$unit" /etc/rustvpn-firewall-owner; do
    [ ! -L "$path" ] || die "Refusing symbolic link: $path"
done
if [ -e "$unit" ]; then
    [ -f "$unit" ] && grep -Fxq "ExecStart=$binary --dns-router" "$unit" ||
        die "Existing unit does not use the current RustVPN layout: $unit"
elif [ -e "$binary" ]; then
    die "Existing unrecognized service executable: $binary"
fi
if [ -f "$unit" ]; then
    if systemctl is-active --quiet rustvpn.service; then
        [ ! -e /run/rustvpn-openvpn-status ] && [ ! -e /run/rustvpn-riseup-ipv6 ] &&
            [ ! -e /run/rustvpn-wireguard-status ] && [ ! -e /run/rustvpn-masque ] ||
            die 'Disconnect the VPN before updating the RustVPN service.'
        [ ! -e /run/rustvpn-killswitch-armed ] || die 'Release the kill switch before updating the RustVPN service.'
    fi
    systemctl stop rustvpn.service
fi
staged_binary=$(mktemp "$directory/.rustvpn-service.XXXXXXXX")
install -o root -g root -m 0755 "$temp/service" "$staged_binary"
if [ -n "$libraries" ]; then
    staged_library=$(mktemp -d "$directory/.lib.XXXXXXXX")
    cp -R -- "$temp/lib/." "$staged_library/"
    chown -R root:root "$staged_library"
    chmod -R u=rwX,go=rX "$staged_library"
fi
mv -fT -- "$staged_binary" "$binary"
staged_binary=
# The AppImage service finds its libraries in $directory/lib. A source install removes them.
if [ -d "$library" ]; then rm -rf -- "$library"; fi
if [ -n "$staged_library" ]; then
    mv -T -- "$staged_library" "$library"
    staged_library=
fi
install -o root -g root -m 0644 "$temp/router-unit" "$unit"
printf '%s\n' "$uid" > "$temp/firewall-owner"
install -o root -g root -m 0644 "$temp/firewall-owner" /etc/rustvpn-firewall-owner
systemctl daemon-reload
systemctl enable --now rustvpn.service
