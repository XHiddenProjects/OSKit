#!/bin/sh
# Builds the boot program for both CPU types into assets/.
# Needs: rustup target add x86_64-unknown-uefi aarch64-unknown-uefi
set -e
cd "$(dirname "$0")/../boot"
for pair in x86_64:bootx64 aarch64:bootaa64; do
    arch=${pair%:*}
    cargo build --release --target "$arch-unknown-uefi" $BOOT_CARGO_FLAGS
    cp "target/$arch-unknown-uefi/release/oskit-boot.efi" "../assets/${pair#*:}.efi"
done
