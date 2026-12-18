# OSKit

Build your own operating system, try it in a virtual machine, and put it on a USB stick.
Written in Rust. Runs on Windows, Linux and macOS.

## Download
Get the build for your computer from the GitHub **Releases** page (or the **Actions** tab for the latest build).

| System | Installer | Archive (no install) |
|---|---|---|
| Windows x64 | `OSKit-<version>-windows-x64-setup.exe` or `OSKit-<version>-windows-x64.msi` | `OSKit-windows-x64.zip` |
| macOS Apple Silicon | `OSKit-<version>-macos-arm64.dmg` | `OSKit-macos-arm64.tar.gz` |
| macOS Intel | `OSKit-<version>-macos-intel.dmg` | `OSKit-macos-intel.tar.gz` |
| Linux x64 | `OSKit-<version>-linux-amd64.deb`, `OSKit-<version>-linux-x86_64.rpm`, `OSKit-<version>-linux-x86_64.AppImage` | `OSKit-linux-x64.tar.gz` |
| Linux ARM64 | `OSKit-<version>-linux-arm64.deb`, `OSKit-<version>-linux-aarch64.rpm`, `OSKit-<version>-linux-aarch64.AppImage` | `OSKit-linux-arm64.tar.gz` |

With an archive, keep the `base` folder next to the program. On macOS, right-click the app and choose Open the first time (it is not code-signed). An AppImage needs `chmod +x` before it runs. On Windows, SmartScreen may warn about an unsigned installer.

## Using it
1. **Start** – pick a template (Mini Linux, own kernel, rescue stick, or an existing ISO).
2. **Basics** – name it, choose Intel/AMD or ARM64.
3. **Boot screen** – colours, title, logo, progress style, with a live preview.
4. **System** – kernel settings (Linux parameters, or which commands your own kernel has), start-up script, welcome text.
5. **Test** – runs in QEMU. Logs, snapshots, restart fresh.
6. **USB stick** – lists only USB drives, needs you to type ERASE, writes and verifies.
7. **Share** – a recipe is one small `.oskit` file.

You need [QEMU](https://qemu.org) for step 5 (`brew install qemu`, `winget install SoftwareFreedomConservancy.QEMU`, or your Linux package manager).

## What is built
* `boot/` – UEFI boot program + the OSKit kernel (`no_std` Rust, x86_64 and aarch64): boot screen, command line, own serial/PS2 drivers in standalone mode, Linux loader.
* `core/` – recipes, disk-image builder (GPT + FAT32), initramfs writer, QEMU control, USB writer.
* `app/` – the window (egui).
* `base/` – Linux kernel, BusyBox and drivers per CPU type (from Ubuntu packages); made by `scripts/make-base-pack.sh`.

## Building
```
rustup target add x86_64-unknown-uefi aarch64-unknown-uefi   # nightly + rust-src also works
scripts/build-boot.sh
scripts/make-all-base-packs.sh   # Ubuntu (or Debian) machine with sudo
cargo run -p oskit --release
cargo run --release -p oskit-core --example boottest x86_64 linux   # automatic VM boot test
```

## Known limits
* Standalone kernel mode: PS/2 keyboard only (USB keyboards work only if the firmware emulates PS/2). Intel/AMD only.
* Secure Boot must be off on the target computer. Apple Silicon Macs cannot boot custom USB systems.
* Windows and macOS USB listing/writing is written but untested; Linux is tested.
* Linux systems here are BusyBox-based (shell, networking, editor). They are not a full desktop distribution.

## Community
[Contributing](CONTRIBUTING.md) · [Code of Conduct](CODE_OF_CONDUCT.md) · [Security policy](SECURITY.md) · [Support](SUPPORT.md) · [Changelog](CHANGELOG.md) · [MIT License](LICENSE)
