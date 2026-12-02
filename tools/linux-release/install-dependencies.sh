#!/usr/bin/env bash
set -euo pipefail
# shellcheck source=/dev/null
source /etc/os-release

case "$1" in
    debian-13|ubuntu-24.04)
        case "$1" in
            debian-13) test "$ID:$VERSION_ID" = debian:13 ;;
            ubuntu-24.04) test "$ID:$VERSION_ID" = ubuntu:24.04 ;;
        esac
        sed -i 's|http://|https://|g' /etc/apt/sources.list.d/*.sources
        apt_options=(-o Acquire::https::CaInfo=/tmp/campfire-build-ca.pem -o Acquire::Retries=3)
        apt-get "${apt_options[@]}" -o APT::Update::Error-Mode=any -qq update
        DEBIAN_FRONTEND=noninteractive apt-get "${apt_options[@]}" -qy install --no-install-recommends \
            binutils build-essential ca-certificates clang cmake fonts-noto-color-emoji git libclang-dev nasm pkg-config python3 \
            libasound2-dev libdrm-dev libegl1-mesa-dev libgbm-dev libgl-dev libpipewire-0.3-dev \
            libpulse-dev libva-dev libwayland-dev libwebkit2gtk-4.1-dev libx11-dev libxcb-randr0-dev libxcb-shm0-dev \
            libxcb-xfixes0-dev libxcursor-dev libxi-dev libxkbcommon-dev libxkbcommon-x11-0 libxrandr-dev
        if [[ "$1" == ubuntu-24.04 ]]; then
            DEBIAN_FRONTEND=noninteractive apt-get "${apt_options[@]}" -qy install --no-install-recommends desktop-file-utils dpkg-dev
        fi
        rm -rf /var/lib/apt/lists/*
        ;;
    alt-p11)
        test "$ID:$ALT_BRANCH_ID" = altlinux:p11
        printf '%s\n' \
            'rpm [p11] https://ftp.altlinux.org/pub/distributions/ALTLinux p11/branch/x86_64 classic' \
            'rpm [p11] https://ftp.altlinux.org/pub/distributions/ALTLinux p11/branch/noarch classic' \
            > /etc/apt/sources.list
        find /etc/apt/sources.list.d -type f -name '*.list' -exec sed -i '/^rpm /s/^/#/' '{}' +
        apt_options=(-o Acquire::https::CaInfo=/tmp/campfire-build-ca.pem -o Acquire::Retries=3)
        apt-get "${apt_options[@]}" -qq update
        apt-get "${apt_options[@]}" -qy install \
            binutils ca-certificates clang libclang19 cmake gcc-c++ git gzip make nasm pkg-config python3 tar util-linux \
            libalsa-devel libdrm-devel libglvnd-devel pipewire-libs-devel libpulseaudio-devel \
            libva-devel libgbm-devel libwayland-client-devel libwayland-egl-devel libX11-devel libxcb-devel libXcursor-devel libXi-devel \
            libxkbcommon-devel libxkbcommon-x11 libXrandr-devel 'pkgconfig(webkit2gtk-4.1)'
        apt-get clean
        ;;
    centos-stream-10)
        test "$ID:$VERSION_ID" = centos:10
        dnf -qy install epel-release
        dnf -qy --setopt=install_weak_deps=False --enablerepo=crb install \
            binutils ca-certificates clang clang-devel cmake diffutils findutils gcc gcc-c++ git gzip make nasm \
            pkgconf-pkg-config python3 tar util-linux \
            alsa-lib-devel libdrm-devel libva-devel libX11-devel libxcb-devel libXcursor-devel libXi-devel \
            libxkbcommon-devel libxkbcommon-x11 libXrandr-devel mesa-libGL-devel pipewire-devel pulseaudio-libs-devel wayland-devel webkit2gtk4.1-devel
        dnf clean all
        ;;
    *)
        echo "Unsupported release platform: $1" >&2
        exit 2
        ;;
esac
