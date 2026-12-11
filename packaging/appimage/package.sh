#!/bin/sh
set -eu
cd -- "$(dirname -- "$0")/../.."
version=$(sed -n 's/^project(RustVPN VERSION \([0-9][0-9.]*\) LANGUAGES CXX)$/\1/p' CMakeLists.txt)
[ -n "$version" ] && [ "$(uname -m)" = x86_64 ]
tools=$(mktemp -d)
trap 'rm -rf -- "$tools"' EXIT

# Pin the release asset IDs and hashes. The upstream continuous tags can move.
download_tool() {
    gh api -H 'Accept: application/octet-stream' "repos/$1/releases/assets/$2" > "$tools/$3"
    printf '%s  %s\n' "$4" "$tools/$3" | sha256sum -c -
    chmod u+x "$tools/$3"
}
download_tool linuxdeploy/linuxdeploy 817816807 linuxdeploy-x86_64.AppImage \
    36afdc02a991409fc418c110ecc23b1d0e89b792b437551d64a165c585efb0a1
download_tool linuxdeploy/linuxdeploy-plugin-qt 525032210 linuxdeploy-plugin-qt-x86_64.AppImage \
    cfc1055b2b9dbc08412b579f20990b7b41a17b61beaa5847dc9477c96c9e9617
download_tool AppImage/appimagetool 715388534 appimagetool-x86_64.AppImage \
    e8c1169c4af66c3184d7ee110713d4be04befe671fa358e2c1591ee840553b03
download_tool AppImage/type2-runtime 657374641 runtime-x86_64 \
    617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46

appdir=$tools/AppDir
share=$appdir/usr/share/rustvpn
install -d "$share/packaging"
install -m 0755 install.sh uninstall.sh "$share/"
install -m 0644 packaging/dns-routing-install.sh packaging/rustvpn.service "$share/packaging/"
sed 's/^Icon=.*/Icon=rustvpn/' packaging/rustvpn.desktop > "$tools/rustvpn.desktop"
export APPIMAGE_EXTRACT_AND_RUN=1
export QMAKE=/usr/bin/qmake6
"$tools/linuxdeploy-x86_64.AppImage" --appdir "$appdir" --executable build/rustvpn \
    --desktop-file "$tools/rustvpn.desktop" --icon-file packaging/appimage/rustvpn.svg --plugin qt
rm -f -- "$appdir/AppRun"
install -m 0755 packaging/appimage/AppRun "$appdir/AppRun"

mkdir -p dist
image=RustVPN-v$version-x86_64.AppImage
"$tools/appimagetool-x86_64.AppImage" --runtime-file "$tools/runtime-x86_64" "$appdir" "dist/$image"
(cd dist && sha256sum "$image" > "$image.sha256")
QT_QPA_PLATFORM=offscreen "dist/$image" --smoke-test
"dist/$image" --uninstall --audit
# Exercise the installed service execution mode without changing the runner's network.
sudo unshare --mount --net --propagation private sh -eu -c '
    mount -t tmpfs tmpfs /run
    mount -t tmpfs tmpfs /tmp
    TMPDIR=/tmp APPIMAGE_EXTRACT_AND_RUN=1 "$1" --restore-firewall
' sh "$(realpath "dist/$image")"
