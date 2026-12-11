#!/bin/sh
# Install or remove the RustVPN system service from a running AppImage.
# Started by "RustVPN-*.AppImage --install-service" or "--uninstall" as the desktop user.
set -eu
die() { printf '%s\n' "$*" >&2; exit 1; }
[ "$(id -u)" != 0 ] || die 'Run the RustVPN AppImage as your desktop user.'
[ "$#" = 1 ] || die 'Usage: RustVPN.AppImage --install-service | --uninstall'
appdir=${APPDIR:-}
[ -n "$appdir" ] && [ -d "$appdir/usr/share/rustvpn" ] || die 'Run this option from the RustVPN AppImage.'
share=$appdir/usr/share/rustvpn
case $1 in
    install) ;;
    uninstall) exec bash "$share/uninstall.sh" ;;
    *) die 'Usage: RustVPN.AppImage --install-service | --uninstall' ;;
esac
# Administrator tools cannot read the user's AppImage mount, so stage a copy first.
if [ -t 0 ]; then
    elevate=sudo
elif command -v pkexec >/dev/null 2>&1; then
    elevate=pkexec
else
    die 'Install polkit (pkexec), or run "RustVPN.AppImage --install-service" from a terminal.'
fi
stage=$(mktemp -d "${TMPDIR:-/tmp}/rustvpn-service.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
cp -- "$appdir/usr/bin/rustvpn" "$stage/rustvpn-service"
mkdir -- "$stage/lib"
# Copy library contents, not links, so the root service never follows a path in the mount.
cp -RL -- "$appdir/usr/lib/." "$stage/lib/"
cp -- "$share/rustvpn.service" "$share/dns-routing-install.sh" "$stage/"
"$elevate" /bin/sh "$stage/dns-routing-install.sh" "$stage/rustvpn-service" "$stage/rustvpn.service" "$(id -u)" "$stage/lib"
echo 'Installed the RustVPN system service.'
