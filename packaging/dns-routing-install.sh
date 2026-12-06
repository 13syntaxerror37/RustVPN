set -efu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
LC_ALL=C
export PATH LC_ALL
umask 077
die() { printf '%s\n' "$*" >&2; exit 1; }
[ "$(id -u)" = 0 ] && [ "$#" = 4 ] || die 'Administrator authorization is required.'
case $4 in dns|firewall) ;; *) die 'Invalid authorization scope.' ;; esac
case ${PKEXEC_UID-} in ''|0|*[!0-9]*) die 'Missing authorization identity.';; esac
case $1 in ''|0|*[!0-9]*) die 'Invalid application process.';; esac
case $2 in ''|*[!0-9a-f]*) die 'Invalid application checksum.';; esac
[ "${#2}" = 64 ] && [ "$(stat -c %u "/proc/$1")" = "$PKEXEC_UID" ] ||
    die 'The application process does not belong to the requesting user.'
version=$(systemctl --version | awk 'NR==1 {print $2}')
[ "$version" -ge 252 ] || die 'RustVPN encrypted DNS requires systemd 252 or newer.'
systemctl is-active --quiet systemd-resolved || die 'Start systemd-resolved before installing the DNS service.'
exec 9>/run/rustvpn-dns-install.lock
flock -x 9
temp=$(mktemp -d)
trap 'rm -rf -- "$temp"' EXIT
install -m 0700 "/proc/$1/exe" "$temp/service"
[ "$(sha256sum "$temp/service" | cut -d ' ' -f 1)" = "$2" ] || die 'The application changed during authorization.'
printf '%s\n' "$3" > "$temp/router-unit"
for directory in /usr/local /etc/systemd /etc/systemd/system; do
    [ ! -L "$directory" ] && [ "$(stat -c %u "$directory")" = 0 ] &&
        [ "$((0$(stat -c %a "$directory") & 022))" -eq 0 ] || die "Unsafe directory: $directory"
done
mkdir -p /usr/local/libexec
directory=/usr/local/libexec
[ ! -L "$directory" ] && [ "$(stat -c %u "$directory")" = 0 ] &&
    [ "$((0$(stat -c %a "$directory") & 022))" -eq 0 ] || die "Unsafe directory: $directory"
binary=/usr/local/libexec/rustvpn-service
unit=/etc/systemd/system/rustvpn-dns.service
old_worker=/etc/systemd/system/rustvpn-dns-worker@.service
for path in "$binary" "$unit" "$old_worker" /etc/rustvpn-firewall-owner; do
    [ ! -L "$path" ] || die "Refusing symbolic link: $path"
done
if [ -e "$unit" ]; then
    grep -Fxq 'ExecStart=/usr/local/libexec/rustvpn-service --dns-router' "$unit" ||
        die "Existing unit does not belong to RustVPN: $unit"
fi
if [ -e "$binary" ] && [ ! -f "$unit" ]; then die "Existing unrecognized service executable: $binary"; fi
if [ -e "$old_worker" ]; then
    grep -Fxq 'ExecStart=/usr/local/libexec/rustvpn-service --dns-worker %i' "$old_worker" ||
        die "Existing worker unit does not belong to RustVPN: $old_worker"
fi
if [ -f "$unit" ]; then
    [ ! -e /run/rustvpn-riseup-ipv6 ] || die 'Disconnect Riseup before updating the RustVPN service.'
    [ ! -e /run/rustvpn-killswitch-armed ] || die 'Release the kill switch before updating the RustVPN service.'
    systemctl stop rustvpn-dns.service
fi
install -o root -g root -m 0755 "$temp/service" "$binary"
install -o root -g root -m 0644 "$temp/router-unit" "$unit"
if [ "$4" = firewall ]; then
    printf '%s\n' "$PKEXEC_UID" > "$temp/firewall-owner"
    install -o root -g root -m 0644 "$temp/firewall-owner" /etc/rustvpn-firewall-owner
fi
if [ -e "$old_worker" ]; then rm -- "$old_worker"; fi
systemctl daemon-reload
systemctl enable --now rustvpn-dns.service
