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
binary=build/mustela-service
desktop=build/mustela
switch=keep
icon=ui/assets/mustela.png
case ${1-} in
    --appimage)
        [ "$#" = 5 ] && [ -f "$2" ] && [ -f "$4" ] || { echo 'Missing AppImage or service package.' >&2; exit 1; }
        [ "$3" != --install-gui ] || gui_install=true
        desktop=$2
        binary=$4
        [ "$5" != --disconnect ] || switch=disconnect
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
bindir="$HOME/.local/bin"
apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
data="${XDG_DATA_HOME:-$HOME/.local/share}/mustela"
[ ! -L "$data" ] || { echo 'Refusing a symbolic link for the Mustela data directory.' >&2; exit 1; }
install -d "$bindir" "$apps"
install -d -m 0700 "$data"
tmp=$(mktemp -d "$data/.install.XXXXXXXX")
entry=$(mktemp "$apps/.mustela.XXXXXXXX")
trap 'rm -f -- "$entry"; rm -rf -- "$tmp"' EXIT
mkdir "$tmp/desktop"
if [ "${1-}" = --appimage ]; then
    install -m 0755 "$desktop" "$tmp/desktop/MustelaVPN.AppImage"
    (cd "$tmp/desktop" && env -u APPIMAGE -u APPDIR -u TARGET_APPIMAGE -u APPIMAGE_EXTRACT_AND_RUN \
        ./MustelaVPN.AppImage --appimage-extract >/dev/null)
    mv -- "$tmp/desktop/squashfs-root" "$tmp/desktop/app"
    install -m 0755 packaging/launch-installed "$tmp/desktop/launch"
else
    install -m 0755 "$desktop" "$tmp/desktop/launch"
fi
install -m 0644 "$icon" "$data/icon.png"
helper=$PWD/packaging/dns-routing-install.sh
if "$gui_install"; then
    command -v pkexec >/dev/null 2>&1 || { echo 'Install Polkit to set up the Mustela VPN service from the desktop.' >&2; exit 1; }
    chmod u+x "$helper"
    pkexec --disable-internal-agent "$helper" "$binary" "$switch"
else
    sudo /bin/sh "$helper" "$binary" packaging/mustela.service "$(id -u)" "$switch"
fi
if [ -e "$data/desktop" ]; then mv -T -- "$data/desktop" "$tmp/previous-desktop"; fi
if ! mv -T -- "$tmp/desktop" "$data/desktop"; then
    if [ -e "$tmp/previous-desktop" ]; then mv -T -- "$tmp/previous-desktop" "$data/desktop"; fi
    exit 1
fi
# Stage the launcher beside the destination, which can be on a different filesystem.
launcher=$(mktemp "$bindir/.mustela.XXXXXXXX")
trap 'rm -f -- "$entry" "$launcher"; rm -rf -- "$tmp"' EXIT
rm -- "$launcher"
ln -s "$data/desktop/launch" "$launcher"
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
mv -fT -- "$launcher" "$bindir/mustela"
mv -f -- "$entry" "$apps/mustela.desktop"
rm -f -- "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps/mustela.png"
echo "Installed $bindir/mustela"
