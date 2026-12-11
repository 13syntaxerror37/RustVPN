#!/bin/sh
set -eu
cd -- "$(dirname -- "$0")"
[ "$(uname -s)" = Linux ] || { echo 'install.sh builds and installs the Linux version.' >&2; exit 1; }
case ${1-} in
    -h|--help)
        echo 'Usage: ./install.sh [--pinned | --update-engine ENGINE | --update-crate CRATE | --update-go-module MODULE]'
        exit 0 ;;
esac
[ "$(id -u)" != 0 ] || { echo 'Run the installer as your desktop user.' >&2; exit 1; }
binary=build/mustela-service
desktop=build/mustela
icon=ui/assets/mustela.png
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
bindir="$HOME/.local/bin"
apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
data="${XDG_DATA_HOME:-$HOME/.local/share}/mustela"
[ ! -L "$data" ] || { echo 'Refusing a symbolic link for the Mustela data directory.' >&2; exit 1; }
install -d "$bindir" "$apps"
install -d -m 0700 "$data"
tmp=$(mktemp -d "$data/.install.XXXXXXXX")
entry=$(mktemp "$apps/.mustela.XXXXXXXX")
trap 'rm -f -- "$entry"; rm -rf -- "$tmp"' EXIT
target=$data/mustela
install -m 0755 "$desktop" "$tmp/mustela"
install -m 0644 "$icon" "$data/icon.png"
sudo /bin/sh "$PWD/packaging/dns-routing-install.sh" "$binary" packaging/mustela.service "$(id -u)" disconnect
mv -fT -- "$tmp/mustela" "$target"
launcher_dir=$(mktemp -d "$bindir/.mustela.XXXXXXXX")
trap 'rm -f -- "$entry"; rm -rf -- "$tmp" "$launcher_dir"' EXIT
ln -s -- "$target" "$launcher_dir/mustela"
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
mv -fT -- "$launcher_dir/mustela" "$bindir/mustela"
autostart="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/mustela-login.desktop"
if [ -f "$autostart" ] && [ ! -L "$autostart" ] && grep -Fxq 'Name=Mustela VPN' "$autostart"; then
    login_entry=$(mktemp "$(dirname -- "$autostart")/.mustela.XXXXXXXX")
    if awk '/^Exec=/ {print $0 " --tray"; next} {print}' "$entry" > "$login_entry"; then
        mv -fT -- "$login_entry" "$autostart"
    else
        rm -f -- "$login_entry"
    fi
fi
# Retire only the AppImage cache created by older Mustela installers.
legacy=$data/desktop
if [ -d "$legacy" ] && [ ! -L "$legacy" ] && [ -f "$legacy/MustelaVPN.AppImage" ]; then
    rm -rf -- "$legacy/app"
    rm -f -- "$legacy/launch" "$legacy/MustelaVPN.AppImage"
    rmdir -- "$legacy" 2>/dev/null || :
fi
mv -f -- "$entry" "$apps/mustela.desktop"
rm -f -- "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps/mustela.png"
echo "Installed $bindir/mustela"
