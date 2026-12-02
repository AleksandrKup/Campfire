#!/usr/bin/env bash
set -euo pipefail

portable=$(realpath "${1:?Expected the staged Linux build}")
version=${2:?Expected application version}
timestamp=${3:?Expected source timestamp}
output=${4:?Expected output directory}
source_root=$(git rev-parse --show-toplevel)

test "$(dpkg --print-architecture)" = amd64
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
package="$stage/campfire"
install -d "$package/DEBIAN" "$package/usr/lib/campfire" "$package/usr/bin" \
    "$package/usr/share/applications" "$package/usr/share/icons/hicolor/256x256/apps" "$stage/debian"
install -m 0755 "$portable/Campfire" "$package/usr/lib/campfire/Campfire"
install -m 0644 "$portable/Campfire.manifest.json" "$package/usr/lib/campfire/Campfire.manifest.json"
install -m 0755 "$source_root/tools/linux-release/ubuntu/campfire" "$package/usr/bin/campfire"
install -m 0644 "$source_root/tools/linux-release/ubuntu/campfire.desktop" "$package/usr/share/applications/"
install -m 0644 "$source_root/assets/Campfire.png" "$package/usr/share/icons/hicolor/256x256/apps/campfire.png"
desktop-file-validate "$package/usr/share/applications/campfire.desktop"

maintainer='Campfire maintainers <AleksandrKup@users.noreply.github.com>'
cat > "$stage/debian/control" <<EOF
Source: campfire
Section: net
Priority: optional
Maintainer: $maintainer

Package: campfire
Architecture: amd64
Description: Private peer-to-peer voice and chat for friends
EOF
shared=$(cd "$stage" && dpkg-shlibdeps -O -e "$package/usr/lib/campfire/Campfire")
[[ "$shared" == shlibs:Depends=?* ]]
size=$(du -sk "$package/usr" | cut -f 1)
cat > "$package/DEBIAN/control" <<EOF
Package: campfire
Version: $version
Section: net
Priority: optional
Architecture: amd64
Maintainer: $maintainer
Installed-Size: $size
Depends: ${shared#shlibs:Depends=}, ca-certificates, fonts-noto-color-emoji, libegl1, libgl1, libxkbcommon-x11-0
Recommends: pulseaudio-utils, xdg-desktop-portal, gstreamer1.0-gl, gstreamer1.0-libav, gstreamer1.0-plugins-bad, gstreamer1.0-plugins-good
Description: Private peer-to-peer voice and chat for friends
 Campfire provides voice calls, chat, file transfer, and screen sharing.
EOF
SOURCE_DATE_EPOCH="$timestamp" dpkg-deb --root-owner-group --build "$package" \
    "$output/Campfire-v$version-ubuntu-24.04-amd64.deb"
