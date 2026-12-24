#!/bin/sh
# Builds a .deb:  package-deb.sh <amd64|arm64> <oskit-binary> <version> <output-dir>
# The program and its base files go to /opt/oskit, with a command and a menu entry.
set -e
arch=$1 bin=$2 version=$3 out=$4
here="$(cd "$(dirname "$0")/.." && pwd)"
root="$(mktemp -d)"; chmod 755 "$root"
install -d "$root/opt/oskit" "$root/usr/bin" "$root/usr/share/applications" "$root/usr/share/icons/hicolor/256x256/apps" "$root/DEBIAN"
cp "$here/packaging/linux/oskit.png" "$root/usr/share/icons/hicolor/256x256/apps/oskit.png"
install -m 755 "$bin" "$root/opt/oskit/oskit"
cp -R "$here/base" "$root/opt/oskit/base"
cp "$here/README.md" "$root/opt/oskit/"
ln -s /opt/oskit/oskit "$root/usr/bin/oskit"
cat > "$root/usr/share/applications/oskit.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=OSKit
Comment=Build your own operating system
Exec=oskit
Icon=oskit
Terminal=false
Categories=Utility;System;
DESKTOP
size=$(du -sk "$root/opt" | cut -f1)
cat > "$root/DEBIAN/control" <<CONTROL
Package: oskit
Version: $version
Section: utils
Priority: optional
Architecture: $arch
Installed-Size: $size
Maintainer: XHiddenProjects <noreply@users.noreply.github.com>
Depends: libc6, pkexec | policykit-1
Recommends: qemu-system-x86, qemu-system-arm, qemu-utils, ovmf, qemu-efi-aarch64, clang, lld, gcc, g++, golang, rustup, tor
Homepage: https://github.com/XHiddenProjects/OSKit
Description: Build your own operating system
 OSKit lets anyone design an operating system, test it in a virtual
 machine and write it to a bootable USB stick.
CONTROL
mkdir -p "$out"
dpkg-deb --root-owner-group --build "$root" "$out/OSKit-$version-linux-$arch.deb" >/dev/null
rm -rf "$root"
