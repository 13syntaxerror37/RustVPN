#!/bin/sh
set -eu
cd -- "$(dirname -- "$0")"
case ${1-} in
    -h|--help)
        echo 'Usage: ./install.sh [--pinned | --update-engine ENGINE | --update-crate CRATE | --update-go-module MODULE]'
        exit 0 ;;
esac
[ "$(id -u)" != 0 ] || { echo 'Run the installer as your desktop user.' >&2; exit 1; }
binary=build/rustvpn
case ${1-} in
    --appimage)
        [ "$#" = 2 ] && [ -f "$2" ] || { echo 'Missing AppImage file.' >&2; exit 1; }
        binary=$2
        ;;
    *)
        mkdir -p build
        if [ ! -x build/engine-versions ] || [ transport/engines.rs -nt build/engine-versions ] ||
            [ core/src/json.rs -nt build/engine-versions ]; then
            rustc --edition 2021 transport/engines.rs -o build/engine-versions.tmp
            mv -f -- build/engine-versions.tmp build/engine-versions
        fi
        unset RUSTVPN_UPDATE_CRATE RUSTVPN_UPDATE_GO
        case ${1-} in
            --update-crate|--update-go-module)
                [ "$#" = 2 ] || { echo 'Specify one dependency to update.' >&2; exit 1; }
                if [ "$1" = --update-crate ]; then
                    awk -v name="$2" '/^\[/ { section = ($0 == "[dependencies]") } section && $1 == name && $2 == "=" { found = 1 } END { exit !found }' core/Cargo.toml ||
                        { echo 'Unknown direct Rust dependency.' >&2; exit 1; }
                    RUSTVPN_UPDATE_CRATE=$2
                    export RUSTVPN_UPDATE_CRATE
                else
                    awk -v name="$2" '$1 == name && $2 ~ /^v[0-9]/ { found = 1 } END { exit !found }' transport/go.mod ||
                        { echo 'Unknown direct Go dependency.' >&2; exit 1; }
                    RUSTVPN_UPDATE_GO=$2
                    export RUSTVPN_UPDATE_GO
                fi
                set -- --pinned
                ;;
        esac
        build/engine-versions "$@"
        sh build.sh
        ;;
esac
sudo /bin/sh packaging/dns-routing-install.sh "$binary" packaging/rustvpn.service "$(id -u)"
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
