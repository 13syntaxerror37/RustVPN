#!/bin/sh
# Package a Release build as RustVPN-<version>-<arch>.AppImage.
# Usage: packaging/appimage/build-appimage.sh [BUILD-DIRECTORY] [OUTPUT-DIRECTORY]
set -eu
cd -- "$(dirname -- "$0")/../.."
build=$(realpath -- "${1:-build}")
output=$(realpath -m -- "${2:-dist}")
die() { printf '%s\n' "$*" >&2; exit 1; }
[ -x "$build/rustvpn" ] || die "Build RustVPN first: $build/rustvpn is missing."
command -v patchelf >/dev/null 2>&1 || die 'Missing tool: patchelf'
arch=$(uname -m)
[ "$arch" = x86_64 ] || die "AppImage packaging is set up for x86_64, not $arch."
version=$(sed -n 's/^project(RustVPN VERSION \([0-9][0-9.]*\) .*/\1/p' CMakeLists.txt)
[ -n "$version" ] || die 'Could not read the RustVPN version from CMakeLists.txt.'
repository=${GITHUB_REPOSITORY:-13syntaxerror37/RustVPN}

# Pinned linuxdeploy releases, verified before use.
tools=$build/appimage-tools
mkdir -p -- "$tools"
fetch() {
    name=$1 url=$2 sum=$3
    if [ ! -x "$tools/$name" ] || ! printf '%s  %s\n' "$sum" "$tools/$name" | sha256sum -c --quiet - 2>/dev/null; then
        curl --disable --fail --location --silent --show-error --proto =https --output "$tools/$name.part" "$url"
        printf '%s  %s\n' "$sum" "$tools/$name.part" | sha256sum -c --quiet - || die "Checksum mismatch for $name"
        chmod 0755 -- "$tools/$name.part"
        mv -f -- "$tools/$name.part" "$tools/$name"
    fi
}
fetch linuxdeploy-x86_64.AppImage \
    https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage \
    c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d
fetch linuxdeploy-plugin-qt-x86_64.AppImage \
    https://github.com/linuxdeploy/linuxdeploy-plugin-qt/releases/download/1-alpha-20250213-1/linuxdeploy-plugin-qt-x86_64.AppImage \
    15106be885c1c48a021198e7e1e9a48ce9d02a86dd0a1848f00bdbf3c1c92724
fetch linuxdeploy-plugin-appimage-x86_64.AppImage \
    https://github.com/linuxdeploy/linuxdeploy-plugin-appimage/releases/download/1-alpha-20250213-1/linuxdeploy-plugin-appimage-x86_64.AppImage \
    992d502a248e14ab185448ddf6f6e7d25558cb84d4623c354c3af350c25fccb3
# Build machines and containers often lack FUSE.
export APPIMAGE_EXTRACT_AND_RUN=1
export PATH="$tools:$PATH"
if [ -z "${QMAKE:-}" ]; then
    QMAKE=$(command -v qmake6 || command -v qmake) || die 'Missing tool: qmake6 (Qt 6 development tools)'
    export QMAKE
fi

appdir=$build/AppDir
rm -rf -- "$appdir"
install -D -m 0755 "$build/rustvpn" "$appdir/usr/bin/rustvpn"
share=$appdir/usr/share/rustvpn
install -D -m 0644 packaging/rustvpn.service "$share/rustvpn.service"
install -m 0644 packaging/dns-routing-install.sh uninstall.sh packaging/appimage/appimage-service.sh "$share/"
install -D -m 0644 packaging/appimage/rustvpn.svg "$appdir/usr/share/icons/hicolor/scalable/apps/rustvpn.svg"
desktop=$build/rustvpn.desktop
sed -e 's/^Icon=.*/Icon=rustvpn/' -e "\$a X-AppImage-Version=$version" packaging/rustvpn.desktop > "$desktop"

# Wayland sessions need the Qt Wayland platform plugin when it is installed.
plugins=$("$QMAKE" -query QT_INSTALL_PLUGINS)
wayland=
for plugin in libqwayland-generic.so libqwayland-egl.so; do
    if [ -f "$plugins/platforms/$plugin" ]; then wayland="${wayland:+$wayland;}$plugin"; fi
done
if [ -n "$wayland" ]; then export EXTRA_PLATFORM_PLUGINS="$wayland"; fi

linuxdeploy-x86_64.AppImage --appdir "$appdir" --executable "$appdir/usr/bin/rustvpn" \
    --desktop-file "$desktop" --icon-file "$appdir/usr/share/icons/hicolor/scalable/apps/rustvpn.svg" --plugin qt
# The service installer copies usr/lib next to the executable, so search both layouts.
patchelf --set-rpath '$ORIGIN/lib:$ORIGIN/../lib' "$appdir/usr/bin/rustvpn"

mkdir -p -- "$output"
target=$output/RustVPN-$version-$arch.AppImage
rm -f -- "$target" "$target.zsync"
# Update information lets AppImage tools find newer releases on GitHub.
(
    cd -- "$output"
    LDAI_OUTPUT="RustVPN-$version-$arch.AppImage" \
    LDAI_UPDATE_INFORMATION="gh-releases-zsync|${repository%%/*}|${repository#*/}|latest|RustVPN-*-$arch.AppImage.zsync" \
        linuxdeploy-plugin-appimage-x86_64.AppImage --appdir "$appdir"
)
[ -f "$target" ] || die "linuxdeploy did not create $target"
printf 'Created %s\n' "$target"
