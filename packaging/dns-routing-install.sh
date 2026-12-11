#!/bin/sh
set -efu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
LC_ALL=C
export PATH LC_ALL
umask 077
die() { printf '%s\n' "$*" >&2; exit 1; }
[ "$(id -u)" = 0 ] || die 'Administrator approval is required to install the service.'
directory=/usr/local/mustela
unit=/etc/systemd/system/mustela.service
legacy_policy=/usr/share/polkit-1/actions/org.mustela.vpn.install-service.policy
owner=/etc/mustela-firewall-owner
if [ "$#" = 1 ] && [ -n "${PKEXEC_UID-}" ]; then
    uid=$PKEXEC_UID
    unit_source=$(dirname -- "$0")/mustela.service
else
    [ "$#" = 3 ] || die 'Run the desktop installer to install the service.'
    uid=$3
    unit_source=$2
    [ -z "${PKEXEC_UID-}" ] || [ "$PKEXEC_UID" = "$uid" ] ||
        die 'The desktop user does not match the authenticated installer.'
fi
case $uid in ''|0|*[!0-9]*) die 'Invalid desktop user.';; esac
version=$(systemctl --version | awk 'NR==1 {print $2}')
[ "$version" -ge 252 ] || die 'Mustela VPN encrypted DNS requires systemd 252 or newer.'
systemctl is-active --quiet systemd-resolved || die 'Start systemd-resolved before installing Mustela VPN.'
exec 9>/run/mustela-dns-install.lock
flock -x 9
for path in /usr/local /etc/systemd /etc/systemd/system; do
    [ -d "$path" ] && [ ! -L "$path" ] && [ "$(stat -c %u "$path")" = 0 ] &&
        [ "$((0$(stat -c %a "$path") & 022))" -eq 0 ] || die "Unsafe directory: $path"
done
for path in "$directory" "$directory/mustela-service" "$unit" "$owner"; do
    [ ! -L "$path" ] || die "Refusing symbolic link: $path"
done
if [ -e "$directory" ]; then
    [ -d "$directory" ] && [ "$(stat -c %u "$directory")" = 0 ] &&
        [ "$((0$(stat -c %a "$directory") & 022))" -eq 0 ] || die "Unsafe directory: $directory"
fi
if [ -e "$unit" ]; then
    [ -f "$unit" ] && grep -Fxq "ExecStart=$directory/mustela-service --dns-router" "$unit" ||
        die "Unrecognized Mustela VPN service: $unit"
fi
if [ -d "$directory" ]; then
    unexpected=$(find "$directory" -mindepth 1 -maxdepth 1 \
        ! -name mustela-service ! -name MustelaVPN.AppImage ! -name app ! -name install-service \
        ! -name '.mustela-service.*' -print -quit)
    [ -z "$unexpected" ] || die "Unexpected file in the Mustela VPN installation: $unexpected"
fi

temp=$(mktemp -d /usr/local/.mustela-install.XXXXXXXX)
trap 'rm -rf -- "$temp"' EXIT
install -d -m 0755 "$temp/new"
install -m 0755 "$1" "$temp/new/mustela-service"
install -m 0644 "$unit_source" "$temp/new-unit"
# Type 2 AppImage magic is stored in the ELF identification padding.
magic=$(od -An -tx1 -j8 -N3 "$temp/new/mustela-service" | tr -d '[:space:]')
if [ "$magic" = 414902 ]; then
    mv -- "$temp/new/mustela-service" "$temp/new/MustelaVPN.AppImage"
    (cd "$temp" && env -u APPIMAGE -u APPDIR -u TARGET_APPIMAGE -u APPIMAGE_EXTRACT_AND_RUN \
        "$temp/new/MustelaVPN.AppImage" --appimage-extract >/dev/null)
    app=$temp/squashfs-root
    resources=$app/usr/share/mustela/packaging
    # Verify the AppDir before taking the running service down.
    [ -x "$app/usr/bin/mustela" ] && [ -d "$app/usr/lib" ] && [ -d "$app/usr/plugins" ] ||
        die 'The AppImage is missing the desktop or service files.'
    install -m 0755 "$resources/launch-installed" "$temp/new/mustela-service"
    install -m 0644 "$resources/mustela.service" "$temp/new-unit"
    # The extractor inherits the installer's private umask. Restore access to
    # the packaged files before handing the AppDir to the desktop user.
    chmod -R a+rX,go-w "$app"
    chmod 0755 "$app/usr/bin/mustela"
    mv -- "$app" "$temp/new/app"
elif [ "$#" = 1 ]; then
    die 'Select a Mustela VPN AppImage.'
fi
grep -Fxq "ExecStart=$directory/mustela-service --dns-router" "$temp/new-unit" ||
    die 'The package contains an invalid Mustela VPN unit.'

for item in unit owner; do
    case $item in unit) path=$unit;; owner) path=$owner;; esac
    if [ -f "$path" ]; then cp -p -- "$path" "$temp/previous-$item"; fi
done
if [ -f "$unit" ]; then
    if systemctl is-active --quiet mustela.service; then
        [ ! -e /run/mustela-openvpn-status ] && [ ! -e /run/mustela-riseup-ipv6 ] &&
            [ ! -e /run/mustela-wireguard-status ] && [ ! -e /run/mustela-masque ] ||
            die 'Disconnect the VPN before updating the Mustela VPN service.'
        [ ! -e /run/mustela-killswitch-armed ] || die 'Release the kill switch before updating the Mustela VPN service.'
    fi
    systemctl stop mustela.service
fi
service_ready() {
    systemctl daemon-reload && systemctl enable --now mustela.service || return 1
    attempts=0
    while [ "$attempts" -lt 80 ]; do
        if [ -s /run/mustela-dns-version ] && systemctl is-active --quiet mustela.service; then return 0; fi
        attempts=$((attempts + 1))
        sleep 0.25
    done
    return 1
}
apply_install() {
    if [ -d "$directory" ]; then mv -- "$directory" "$temp/previous" || return 1; fi
    mv -- "$temp/new" "$directory" && install -m 0644 "$temp/new-unit" "$unit" &&
        printf '%s\n' "$uid" > "$temp/new-owner" && install -m 0644 "$temp/new-owner" "$owner" || return 1
    if [ -d "$directory/app" ]; then
        desktop_user=$(getent passwd "$uid" | cut -d: -f1)
        [ -n "$desktop_user" ] &&
            runuser -u "$desktop_user" -- test -x "$directory/app/usr/bin/mustela" &&
            runuser -u "$desktop_user" -- test -x "$directory/app/usr/plugins/platforms" || return 1
    fi
    rm -f -- /run/mustela-dns-version && service_ready
}
if ! apply_install; then
    systemctl disable --now mustela.service || :
    if [ ! -d "$temp/new" ]; then rm -rf -- "$directory"; fi
    if [ -d "$temp/previous" ]; then mv -- "$temp/previous" "$directory"; fi
    for item in unit owner; do
        case $item in unit) path=$unit;; owner) path=$owner;; esac
        if [ -f "$temp/previous-$item" ]; then install -m 0644 "$temp/previous-$item" "$path"
        else rm -f -- "$path"; fi
    done
    rm -f -- /run/mustela-dns-version
    if [ -f "$unit" ]; then
        service_ready || die 'The previous installation was restored but its service could not start.'
        die 'The upgrade failed. The previous installation was restored.'
    fi
    systemctl daemon-reload
    die 'The Mustela VPN service could not start.'
fi
rm -f -- "$legacy_policy"
