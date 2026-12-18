#!/bin/sh
# Downloads Ubuntu's Linux kernel, drivers and BusyBox for both CPU types and
# turns them into base/x86_64 and base/aarch64. Needs sudo (to add package sources).
set -e
here="$(cd "$(dirname "$0")/.." && pwd)"
# Use the release this machine runs (Ubuntu 26.04 "resolute" on the build servers).
. /etc/os-release
suite="${VERSION_CODENAME:-resolute}"
tmp="$(mktemp -d)"
sudo dpkg --add-architecture arm64
sudo tee /etc/apt/sources.list.d/oskit-arm64.sources >/dev/null <<SRC
Types: deb
URIs: http://ports.ubuntu.com/ubuntu-ports
Suites: $suite $suite-updates
Components: main universe
Architectures: arm64
Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg
SRC
# Keep the main archive from being asked for arm64 packages it does not have.
for f in /etc/apt/sources.list.d/ubuntu.sources; do
    [ -f "$f" ] && ! grep -q '^Architectures' "$f" && sudo sed -i '/^Types:/a Architectures: amd64' "$f"
done
sudo apt-get update -q
for pair in amd64:x86_64 arm64:aarch64; do
    deb=${pair%:*}; name=${pair#*:}
    ver=$(apt-cache depends "linux-image-generic:$deb" | awk '/Depends: linux-image-[0-9]/{print $2}' | head -1 | sed "s/^linux-image-//; s/:$deb\$//")
    echo "== $name: kernel $ver"
    mkdir -p "$tmp/$deb" && cd "$tmp/$deb"
    apt-get download "linux-image-$ver:$deb" "linux-modules-$ver:$deb" "busybox-static:$deb" >/dev/null
    for f in *.deb; do dpkg -x "$f" root; done
    chmod -R u+rwX root
    sh "$here/scripts/make-base-pack.sh" "$name" "$tmp/$deb/root" "$ver"
done
rm -rf "$tmp"
