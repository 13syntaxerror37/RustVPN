#!/bin/sh
set -eu
cd -- "$(dirname -- "$0")"
case ${1-} in
    -h|--help)
        echo 'Usage: ./install.sh [--pinned | --update-engine ENGINE... | --reset-engine ENGINE...]'
        echo 'Engines: openvpn3 gotatun usque lyrebird arti quinn rustls'
        exit 0 ;;
esac
[ "$(id -u)" != 0 ] || { echo 'Run install.sh as your desktop user.' >&2; exit 1; }
mkdir -p build
if [ ! -x build/engine-versions ] || [ transport/engines.rs -nt build/engine-versions ] ||
    [ core/src/json.rs -nt build/engine-versions ]; then
    rustc --edition 2021 transport/engines.rs -o build/engine-versions.tmp
    mv -f -- build/engine-versions.tmp build/engine-versions
fi
build/engine-versions "$@"
sh build.sh
sudo /bin/sh packaging/dns-routing-install.sh build/rustvpn packaging/rustvpn.service "$(id -u)"
shared_binary=/usr/local/rustvpn/rustvpn-service
if [ ! -x "$shared_binary" ]; then
    printf 'Cannot execute %s as the desktop user. Check directory traversal permissions with namei -l.\n' "$shared_binary" >&2
    exit 1
fi
bindir="$HOME/.local/bin"
apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
install -d "$bindir" "$apps"
# The desktop and service can share executable pages from one root-owned file.
tmp=$(mktemp -d "$bindir/.rustvpn.XXXXXXXX")
entry=$(mktemp "$apps/.rustvpn.XXXXXXXX")
trap 'rm -f -- "$tmp/rustvpn" "$entry"; rmdir -- "$tmp"' EXIT
ln -s "$shared_binary" "$tmp/rustvpn"
# Desktop entry Exec uses its own escaping and can launch outside the shell PATH.
RUSTVPN_EXEC="$bindir/rustvpn" awk '
/^Exec=/ {
    path=ENVIRON["RUSTVPN_EXEC"]
    if (path ~ /[[:cntrl:]]/) exit 1
    printf "Exec=%c", 34
    for (i=1;i<=length(path);i++) {
        c=substr(path,i,1)
        if (c==sprintf("%c",92)) printf "%c%c%c",92,92,92
        else if (c==sprintf("%c",34) || c=="$" || c==sprintf("%c",96)) printf "%c%c",92,92
        else if (c=="%") printf "%%"
        printf "%s",c
    }
    printf "%c\n",34
    next
}
{print}' packaging/rustvpn.desktop > "$entry"
chmod 644 "$entry"
mv -fT -- "$tmp/rustvpn" "$bindir/rustvpn"
mv -f -- "$entry" "$apps/rustvpn.desktop"
echo "Installed $bindir/rustvpn"
