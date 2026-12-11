#!/bin/sh
set -eu
cd -- "$(dirname -- "$0")"
case ${1-} in
    -h|--help)
        echo 'Usage: ./install.sh [--pinned | --update-engine ENGINE | --update-crate CRATE | --update-go-module MODULE]'
        exit 0 ;;
esac
[ "$(id -u)" != 0 ] || { echo 'Run the installer as your desktop user.' >&2; exit 1; }
gui_install=false
binary=build/mustela
icon=ui/assets/mustela.png
case ${1-} in
    --appimage)
        [ "$#" -ge 2 ] && [ -f "$2" ] || { echo 'Missing AppImage file.' >&2; exit 1; }
        [ "${3-}" != --install-gui ] || gui_install=true
        binary=$2
        icon=packaging/mustela.png
        ;;
    *)
        mkdir -p build
        if [ ! -x build/engine-versions ] || [ transport/engines.rs -nt build/engine-versions ] ||
            [ core/src/json.rs -nt build/engine-versions ]; then
            rustc --edition 2021 transport/engines.rs -o build/engine-versions.tmp
            mv -f -- build/engine-versions.tmp build/engine-versions
        fi
        unset MUSTELA_UPDATE_CRATE MUSTELA_UPDATE_GO
        case ${1-} in
            --update-crate|--update-go-module)
                [ "$#" = 2 ] || { echo 'Specify one dependency to update.' >&2; exit 1; }
                if [ "$1" = --update-crate ]; then
                    awk -v name="$2" '/^\[/ { section = ($0 == "[dependencies]") } section && $1 == name && $2 == "=" { found = 1 } END { exit !found }' core/Cargo.toml ||
                        { echo 'Unknown direct Rust dependency.' >&2; exit 1; }
                    MUSTELA_UPDATE_CRATE=$2
                    export MUSTELA_UPDATE_CRATE
                else
                    awk -v name="$2" '$1 == name && $2 ~ /^v[0-9]/ { found = 1 } END { exit !found }' transport/go.mod ||
                        { echo 'Unknown direct Go dependency.' >&2; exit 1; }
                    MUSTELA_UPDATE_GO=$2
                    export MUSTELA_UPDATE_GO
                fi
                set -- --pinned
                ;;
        esac
        build/engine-versions "$@"
        sh build.sh
        ;;
esac
helper=$PWD/packaging/dns-routing-install.sh
if "$gui_install"; then
    command -v pkexec >/dev/null 2>&1 || { echo 'Install Polkit to set up the Mustela VPN service from the desktop.' >&2; exit 1; }
    installed_helper=/usr/local/mustela/install-service
    if [ -x "$installed_helper" ]; then
        pkexec --disable-internal-agent "$installed_helper" "$binary"
    else
        chmod u+x "$helper"
        pkexec --disable-internal-agent "$helper" "$binary"
    fi
else
    sudo /bin/sh "$helper" "$binary" packaging/mustela.service "$(id -u)"
fi
shared_binary=/usr/local/mustela/mustela-service
if [ ! -x "$shared_binary" ]; then
    printf 'Cannot execute %s as the desktop user. Check directory traversal permissions with namei -l.\n' "$shared_binary" >&2
    exit 1
fi
bindir="$HOME/.local/bin"
apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
data="${XDG_DATA_HOME:-$HOME/.local/share}/mustela"
[ ! -L "$data" ] || { echo 'Refusing a symbolic link for the Mustela data directory.' >&2; exit 1; }
install -d "$bindir" "$apps"
install -d -m 0700 "$data"
install -m 0644 "$icon" "$data/icon.png"
# The desktop and service can share executable pages from one root-owned file.
tmp=$(mktemp -d "$bindir/.mustela.XXXXXXXX")
entry=$(mktemp "$apps/.mustela.XXXXXXXX")
trap 'rm -f -- "$tmp/mustela" "$entry"; rmdir -- "$tmp"' EXIT
ln -s "$shared_binary" "$tmp/mustela"
# Desktop entry Exec uses its own escaping and can launch outside the shell PATH.
MUSTELA_EXEC="$bindir/mustela" MUSTELA_ICON="$data/icon.png" awk '
/^Icon=/ {
    path=ENVIRON["MUSTELA_ICON"]
    if (path ~ /[[:cntrl:]]/) exit 1
    printf "Icon="
    for (i=1;i<=length(path);i++) {
        c=substr(path,i,1)
        if (c==sprintf("%c",92)) printf "%c",92
        printf "%s",c
    }
    printf "\n"
    next
}
/^Exec=/ {
    path=ENVIRON["MUSTELA_EXEC"]
    if (path ~ /[[:cntrl:]]/) exit 1
    printf "Exec="
    printf "%c", 34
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
{print}' packaging/mustela.desktop > "$entry"
chmod 644 "$entry"
mv -fT -- "$tmp/mustela" "$bindir/mustela"
mv -f -- "$entry" "$apps/mustela.desktop"
rm -f -- "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps/mustela.png"
echo "Installed $bindir/mustela"
