#!/bin/sh
# Collects the Linux kernel, busybox and a few drivers into base/<arch>/.
# Run on Ubuntu/Debian with a root filesystem that has linux-image, linux-modules
# and busybox-static installed or unpacked.
#   make-base-pack.sh <x86_64|aarch64> <root-dir> <kernel-version>
set -e
arch=$1 root=$2 ver=$3
out="$(cd "$(dirname "$0")/.." && pwd)/base/$arch"
rm -rf "$out"; mkdir -p "$out/modules"
kernel="$root/boot/vmlinuz-$ver"
# ARM64 kernels are shipped gzip-compressed, which firmware cannot start.
if gzip -t "$kernel" 2>/dev/null; then gzip -dc "$kernel" > "$out/vmlinuz"; else cp "$kernel" "$out/vmlinuz"; fi
if [ -x "$root/usr/bin/busybox" ]; then cp "$root/usr/bin/busybox" "$out/busybox"; else cp "$root/bin/busybox" "$out/busybox"; fi

mods="$root/lib/modules/$ver"
[ -d "$mods" ] || mods="$root/usr/lib/modules/$ver"
n=10
# Listed so that each driver comes after what it depends on.
for m in hid usbhid hid-generic failover net_failover virtio_net e1000 e1000e r8169 libphy realtek; do
    f=$(find "$mods/kernel" -name "$m.ko*" | head -1)
    [ -n "$f" ] || continue
    case $f in
        *.zst) zstd -qdc "$f" > "$out/modules/$n-$m.ko" ;;
        *) cp "$f" "$out/modules/$n-$m.ko" ;;
    esac
    n=$((n + 1))
done
echo "$ver" > "$out/VERSION"
du -sh "$out"
