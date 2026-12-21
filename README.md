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
1. **Start** – pick a template (Mini Linux, own kernel, desktop kernel, rescue stick, secure Linux, or an existing OS from its installer: Windows, Linux, Android, others).
2. **Basics** – name it, choose Intel/AMD or ARM64.
3. **Boot screen** – colours or a fade, title size, footer, logo, progress style, with a live preview.
4. **Boot menu** – up to 9 start-up choices with a countdown.
5. **Desktop** – design the graphical desktop of your own OS: wallpaper (gradient), accent, taskbar (top or bottom, clock, label), icon size, built-in apps, your own apps (text or a kernel command) – with a live preview.
6. **System** – Linux: prompt, time zone, environment, extra files, kernel options, start-up script. Own kernel: commands, your own commands (text or code in OSKit Script), files that exist at start-up, text size, a blinking cursor with copy and paste.
7. **Code** – your own programs in the **OSKit language** (one source that becomes C, C++, Rust, Go or Zig – see [docs/LANGUAGE.md](docs/LANGUAGE.md)), in C, C++, Rust, Go, Zig directly, or as a ready-made file from any language: inside a Linux system, or as your own boot program or kernel.
8. **Security** – password, hardened kernel and settings, fewer tools, and a security check.
9. **Advanced** – build options and the whole recipe as editable text.
10. **Test** – runs in QEMU with memory steps, network, extra disk. Logs, snapshots, restart fresh.
11. **USB stick** – lists only USB drives, needs you to type ERASE, writes and verifies.
12. **Share** – a recipe is one small `.oskit` file.

The own kernel is a small but real command-line system: history (Up/Down), Tab completion, variables (`set X=5`, `$X`), aliases, a memory disk (`ls cat write append rm hexdump source`), output redirection (`> file`, `>> file`), `lspci`, `uptime`, copy and paste, custom commands and a desktop.

You need [QEMU](https://qemu.org) for step 9 (`brew install qemu`, `winget install SoftwareFreedomConservancy.QEMU`, or your Linux package manager).

## Full operating system, library and formats

* **Full operating system** (Desktop step): the stick installs itself on first start with accounts, network setup, settings, files and an App Store. See [docs/FULL-OS.md](docs/FULL-OS.md).
* **My OS library**: every build is kept; open it to keep editing, copy it or delete it.
* **Wallpaper pictures** and ready-made **app kinds** (text, command, menu, notepad, calculator, monitor) need no code.
* **Save as**: `.img`, `.iso` (UEFI CD/DVD, read-only), `.vhd`, `.vmdk` (+ `-flat.vmdk`) and `.ffu` (experimental, unsigned).
* **Uninstalling**: the Windows uninstaller asks whether to remove the tools OSKit installed. On macOS run `Remove tools.command` first; on Linux use the *Remove the tools OSKit installed* button or `oskit remove-tools`, then remove the package (`sudo apt remove oskit && sudo apt autoremove` also drops recommended packages nothing else needs).

## QEMU and compilers

OSKit tests systems in QEMU and compiles your own code with the compilers on your computer. You do not have to find them yourself:

* **Windows setup program** – leave "Download and install QEMU ... " ticked (uses winget).
* **Debian / Ubuntu `.deb`, Fedora / openSUSE `.rpm`** – the packages recommend QEMU, firmware, clang, lld, gcc, Go and rustup, so your package manager installs them with OSKit.
* **macOS `.dmg`** – double-click `Install tools.command` (uses Homebrew, asks first).
* **Any install, any time** – the *Tools OSKit uses* card on the Start page lists what is missing and installs it after you approve the exact commands.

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
* Linux systems built here are BusyBox-based (text shell, networking, editor) and have no graphical desktop. For a Linux desktop use "Existing OS" with a desktop installer (Ubuntu, Mint, Fedora...). The graphical desktop in OSKit is for your own kernel (keyboard controlled, no mouse yet).
* Windows, macOS and Android cannot be built from scratch (their makers do not allow it). OSKit runs their installers in the test machine and copies them to USB if you provide the file. macOS only works on Apple hardware, and phones need their maker's tools.
* The password for systems you build is not disk encryption.

## Community
[Contributing](CONTRIBUTING.md) · [Code of Conduct](CODE_OF_CONDUCT.md) · [Security policy](SECURITY.md) · [Support](SUPPORT.md) · [Changelog](CHANGELOG.md) · [MIT License](LICENSE)
