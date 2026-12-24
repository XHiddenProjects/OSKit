#!/bin/sh
# Builds an .rpm:  package-rpm.sh <x86_64|aarch64> <oskit-binary> <version> <output-dir>
# Installs to /opt/oskit with a command and a menu entry. Needs the `rpm` package (rpmbuild).
set -e
arch=$1 bin=$2 version=$3 out=$4
here="$(cd "$(dirname "$0")/.." && pwd)"
top="$(mktemp -d)"; mkdir -p "$top/stage/opt/oskit" "$top/stage/usr/bin" "$top/stage/usr/share/applications" "$top/stage/usr/share/icons/hicolor/256x256/apps" "$top/SPECS"
install -m 755 "$bin" "$top/stage/opt/oskit/oskit"
cp -R "$here/base" "$top/stage/opt/oskit/base"
cp "$here/README.md" "$top/stage/opt/oskit/"
cp "$here/packaging/linux/oskit.png" "$top/stage/usr/share/icons/hicolor/256x256/apps/oskit.png"
ln -s /opt/oskit/oskit "$top/stage/usr/bin/oskit"
printf '[Desktop Entry]\nType=Application\nName=OSKit\nComment=Build your own operating system\nExec=oskit\nIcon=oskit\nTerminal=false\nCategories=Utility;System;\n' > "$top/stage/usr/share/applications/oskit.desktop"
cat > "$top/SPECS/oskit.spec" <<SPEC
Name: oskit
Version: $version
Release: 1
Summary: Build your own operating system
License: MIT
URL: https://github.com/XHiddenProjects/OSKit
BuildArch: $arch
Requires: polkit
Recommends: qemu-img
Recommends: qemu-system-x86
Recommends: edk2-ovmf
Recommends: qemu-system-aarch64
Recommends: edk2-aarch64
Recommends: clang
Recommends: lld
Recommends: gcc
Recommends: gcc-c++
Recommends: golang
Recommends: rustup
Recommends: tor
AutoReqProv: no
%global debug_package %{nil}
%define __os_install_post %{nil}
%description
OSKit lets anyone design an operating system, test it in a virtual machine
and write it to a bootable USB stick.
%install
cp -a $top/stage/. %{buildroot}/
%files
/opt/oskit
/usr/bin/oskit
/usr/share/applications/oskit.desktop
/usr/share/icons/hicolor/256x256/apps/oskit.png
SPEC
rpmbuild -bb --quiet --define "_topdir $top" --define "_rpmdir $out" --define "_rpmfilename OSKit-%{version}-linux-%{arch}.rpm" --target "$arch-linux" "$top/SPECS/oskit.spec"
rm -rf "$top"
