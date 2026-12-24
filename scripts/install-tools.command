#!/bin/sh
# Installs what OSKit uses: QEMU (virtual machine), compilers and Tor (for the privacy relay). Uses Homebrew.
# Nothing happens until you type y.
if ! command -v brew >/dev/null 2>&1; then
  echo "Homebrew is not installed. Get it from https://brew.sh and run this again."
  read -r _; exit 1
fi
echo "This will run:"
echo "  brew install qemu llvm lld go zig rustup tor"
echo "  rustup-init -y --no-modify-path"
echo "  rustup target add x86_64-unknown-uefi aarch64-unknown-uefi x86_64-unknown-linux-musl aarch64-unknown-linux-musl"
printf "Continue? (y/n) "; read -r a
[ "$a" = y ] || { echo "Cancelled."; exit 0; }
BIN="/Applications/OSKit.app/Contents/MacOS/oskit"
if [ -x "$BIN" ]; then
  # OSKit installs them and remembers which, so "Remove tools" can undo exactly that.
  "$BIN" install-tools
else
  brew install qemu llvm lld go zig rustup tor && rustup-init -y --no-modify-path \
    && "$HOME/.cargo/bin/rustup" target add x86_64-unknown-uefi aarch64-unknown-uefi x86_64-unknown-linux-musl aarch64-unknown-linux-musl
fi
echo "Done. Press Return to close."; read -r _
