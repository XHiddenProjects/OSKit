#!/bin/sh
# Removes the tools (QEMU, compilers) that OSKit itself installed, using the same package manager.
# Programs you installed yourself are left alone. Run this before you drag OSKit to the Trash.
BIN="/Applications/OSKit.app/Contents/MacOS/oskit"
[ -x "$BIN" ] || BIN="$(command -v oskit)"
[ -x "$BIN" ] || { echo "OSKit was not found."; read -r _; exit 1; }
printf "Remove the programs OSKit installed? (y/n) "; read -r a
[ "$a" = y ] || { echo "Cancelled."; exit 0; }
"$BIN" remove-tools
echo "Done. Press Return to close."; read -r _
