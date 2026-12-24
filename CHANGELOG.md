# Changelog

All notable changes to OSKit are listed here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses [Semantic Versioning](https://semver.org/).

## [0.6.0] - 2026-12-23

### Added
- Mouse, touch and keyboard in the full operating system: USB mice, touch screens and tablets (with a drawn pointer), click and long-press/right-click, mouse wheel scrolling. The keyboard still works everywhere.
- Right-click (or long-press) menus on desktop icons and list items: open, pin to or unpin from the taskbar, properties, uninstall.
- Pinned apps on the taskbar, a network icon with the address in the top bar, a battery outline when the computer reports a battery (the charge level cannot be read by firmware, so no percentage is shown), and a VPN badge while the browser's privacy tunnel is on.
- Task Manager (small background services that run between key presses, with start and stop) and Device Manager (PCI, storage, network, display, USB and input devices, plus loading `.efi` drivers from `\oskit\drivers`, administrators only).
- Running programs: `.efi` programs (including `.exe` files built for UEFI) and scripts (`.sh`, `.bat`, `.cmd`, `.osk`, `.run`, run line by line through the OSKit shell). Programs for Windows, Linux or macOS are recognised and explained, not run.
- Web browser: text-first and private by design. It never runs scripts or loads images, frames, cookies or third-party content; blocks known ad and tracking hosts, strips tracking parameters, offers HTTPS-only mode, history, bookmarks, downloads (never run automatically) and page info. Works with websites on the local network and the internet. Extensions (a small store of reviewed packs that only block sites or filter text, plus your own site lists) and an on-device page assistant (summaries and questions).
- Privacy relay built into the OSKit app (new "Privacy relay" page), running on the same computer: leave from this computer, through the Tor network from a country you pick (about 50 countries, needs the free `tor` program), or through your own proxies tagged by country. Relays can be chained for more than one hop, and backup relays are tried if one does not answer. A direct connection is never used as a backup, because it would show your real address. A standalone version for another computer is in `docs/relay/oskit-relay.py`. The browser has relay, token, exit country and backup relay settings.
- Secure Boot signing (new "Secure Boot" page): makes your own signing key, signs the boot program of every new build (needs `sbsigntool` or `osslsigncode`), and puts the public certificate on the disk to enrol in the computer's firmware. Secure Boot status is shown in About.
- Network and Servers app in the full OS: adapters and addresses, fixed or automatic address, Wi-Fi scan with signal bars (only where the firmware has a Wi-Fi driver), connection test, and a web server that shares the Shared folder (runs in the background, administrators only).
- A longer first-start setup: how the computer will be used, privacy choices for the browser, and a review of your name, account and choices before anything is written.
- OSL: `loop`, `until`, `unless` and `repeat` statements, available in every target language.

### Changed
- A shorter list of starting points: Mini Linux, My own kernel, Full operating system and Use an existing OS (rescue and secure setups are options of the others).
- Tor is installed with OSKit (Windows installer task, macOS install script, Debian and Fedora recommended packages, and the Tools page) so the privacy relay can pick a country.
- A more refined look for the app: tighter corners, soft shadows, slimmer scrollbars.
- The Windows app no longer flashes command windows when it runs tools.
- The build is split into a reusable workflow. If GitHub cannot start a macOS runner, the Mac apps are rebuilt on macOS 14, then macOS 15, and a release is published only when every system has its files.

### Fixed
- Pop-up messages in the full OS no longer run past the edge of their card, and the network message lists each network card once.
- The mouse pointer is drawn as soon as a mouse is found, instead of after the first movement.
- A clearer message when a secure (HTTPS) site cannot be opened, pointing to the privacy relay.
- Code scanning alert "Access of invalid pointer" in the Wi-Fi scan (reported twice): the answer from the Wi-Fi driver is now checked for null and read through typed, aligned references with a capped count.
- Compiler warnings about an unused value and a deprecated id function in the app.

### Security
- The built-in relay listens only on 127.0.0.1, needs a token and refuses addresses on your own network. The signing key stays on your computer and is never written to a disk. The web server shares only the Shared folder, answers only GET, and sends no scripts.
- Loading a driver or running an `.efi` program gives it full control of the computer. Administrators must confirm, and downloads are never run automatically.
- The privacy relay hides your address from websites but not from the relay or its exit: whoever runs it can see which pages you open. Use HTTPS sites. This is not a VPN and does not encrypt the rest of the computer's traffic.
- The boot program is signed only if you turn signing on and enrol your certificate. Otherwise, with Secure Boot on, turn it off or enrol your own key to start it. Not tested on real hardware.

## [0.5.0] - 2026-12-21

### Added
- A real file manager in the full operating system: folders inside folders, a home folder for every account, a Shared folder, new file or folder, copy, cut and paste, rename, search, properties, a Recycle Bin with restore, a text viewer and editor, and a hex viewer for other files. Administrators can also browse the whole drive.
- Permissions: every file and folder has an owner, what the owner may do, and what everyone else may do (no access, read only, or read and change). Owners and administrators change them in Properties, and can apply the change to everything inside a folder. Private home folders are the default.
- Install on this computer (Settings): copies the finished operating system onto a disk of the computer and makes it the first start-up choice, so the computer starts it by itself with the USB stick removed. Administrators only, with a typed ERASE and the account password. The disk you are running from is never offered.
- Drawn app pictures on the desktop (folder, gear, bag, terminal, information, notepad, calculator, chart).
- Command check: apps and menu entries can only use commands that exist, and the command picker lists every real command.

### Changed
- Updated getrandom to 0.4.
- The ISO now carries the full file tree (with long names) and a hybrid disk header, so Rufus works in both ISO mode (files are extracted) and DD mode (the image is written as is).
- The text editor holds up to 8000 characters.

### Fixed
- The built-in "Tools" menu used a command that does not exist (`info`); it now uses `sysinfo`.
- An ISO written to a USB stick did not start under Rufus.

### Security
- Installing to a disk needs an administrator, a typed ERASE and the password again, and only lists other writable disks.
- Permissions are access control inside the OSKit operating system, not encryption: anyone who can take the disk out can read it elsewhere.
- The password hash file is hidden from the file manager.

## [0.4.0] - 2026-12-21

### Added
- A full operating system option on the Desktop step. The finished stick installs itself on first start (time zone, computer name, administrator account, network, extra apps), asks for the password at every start, and has Settings (accounts, network, look, date and time), Files, an App Store, Terminal and About. Everything is saved on the stick itself.
- My OS library: every build is kept; open it to keep editing, make a copy, or delete it.
- Wallpaper pictures (PNG or JPEG) for the desktop and the full operating system.
- Easier apps: pick a kind (page of text, runs a command, menu of commands, notepad, calculator, system monitor) and a command from a list, with a one-line description and an option to offer the app in the App Store. Up to 24 apps.
- Save the system as `.img`, `.iso` (UEFI CD/DVD), `.vhd`, `.vmdk` or `.ffu` (experimental, unsigned).
- Removing OSKit can remove the tools it installed: the Windows uninstaller asks, macOS has `Remove tools.command`, and `oskit remove-tools` and a button on the Start page work everywhere. Only programs OSKit installed itself are removed.
- `oskit install-tools`, used by the Windows setup program, which now installs QEMU and the compilers through OSKit.

### Changed
- Writing to a USB stick asks for permission automatically and shows the real reason when it fails; the drive is freed inside the administrator helper, which only accepts drives OSKit lists.
- Kernel apps can show pictures as wallpaper, and the desktop can have up to 24 apps.

### Fixed
- QEMU and compilers that were installed while OSKit was open are found without restarting (the program path is refreshed, and the usual install folders are searched).

### Security
- Password salts use the operating system's random source.
- The USB helper refuses drives that are not USB or removable.

## [0.3.0] - 2026-12-20

### Added
- Install QEMU and the compilers from OSKit: a new "Tools OSKit uses" card on the Start page shows what is installed and what is missing, and installs the rest with winget, Homebrew, apt, dnf, pacman or zypper. It shows the exact commands first and runs them only after you approve; your computer asks for the administrator password itself.
- The installers now bring the tools along: the Windows setup program has an optional step that installs QEMU, LLVM, Go, Zig and Rust with winget; the Debian and RPM packages recommend QEMU, firmware, compilers and Rust; the macOS disk image includes an "Install tools" helper that asks before it runs.
- Upload files from your computer: kernel files for the memory disk (text up to 2000 characters) and code on the Code page.
- A professional desktop for any kind of device. The Desktop step has four layouts (taskbar for laptops and desktops, floating dock, sidebar launcher, and phone / tablet with status bar, app grid and navigation bar), rounded corners, window buttons on either side, a system tray, ready-made styles and a live preview of each layout. It works for your own kernel on any computer type; for Linux and existing systems the page explains what applies.
- Kernel files can now be up to 2000 characters.

### Changed
- The OSKit language (OSL) is now the default language for your own code, because it needs no extra Rust setup.
- The Rust compiler is only offered for a UEFI target when that target is installed.

### Fixed
- The kernel command switches on the System page no longer wrap into a vertical column of letters; they are laid out in a tidy grid.
- Building a UEFI program in Rust without the UEFI target installed ("can't find crate for `core`") now shows a clear hint with the install command instead of a raw compiler error.
- Windows installer disks stopped at the "Press any key to boot from CD or DVD" message in the test machine: OSKit now presses a key for you at start-up.

### Security
- Password salts use the operating system's random source, on Windows as well as Linux and macOS.
- The boot password check refuses damaged settings explicitly instead of using empty defaults.

## [0.2.0] - 2026-12-18

### Added
- Choose the kind of existing operating system: Linux, Windows, macOS, Android / mobile or another one. OSKit gives plain advice for each (where to get the installer, Windows 11 security-chip workaround, macOS only on Apple hardware, phones need their maker's tools), suggests memory, processors and disk size, and sets up the test machine so each installer finds its disk and network card (SATA/NVMe and Intel network card for Windows and similar systems) and the mouse works. The size of the virtual disk is now a setting. OSKit does not download or include any of these systems.
- Desktop for your own kernel: icons, a taskbar with a clock, windows, and your own apps that open a window with your text. Terminal, System info and About are always included. It is controlled with the keyboard and needs the firmware (not standalone mode). New "Desktop kernel" starting point.
- Security page for the system you build:
  - password asked before the system or desktop can be used (own kernel at start-up, Linux at the screen and the serial port), with a limit on wrong tries and a waiting time;
  - optional password for every boot menu entry except the default;
  - Linux hardening: hardened kernel parameters, hardened system settings (kernel addresses, debugging, SysRq, BPF, network), removal of wget, dd, mount and fdisk after start-up, and an option to turn off the serial-port shell;
  - a security check that lists what is and is not protected, with plain-language warnings;
  - new "Secure Linux" starting point.
- Passwords are never stored: only a salted, repeatedly scrambled hash is kept in the recipe and the image.

- OSKit Script: write custom kernel commands as code (variables, maths, `if`, `while`, `for`, `ask()`, `run`, colours, waiting, random numbers). OSKit checks the code as you type, lets you try it in the app, and compiles it into a small program the kernel runs without any extra memory, in every mode. Plain text commands still work.
- Kernel: a blinking cursor, and copy and paste: Ctrl+C copies the line you are typing, Ctrl+X cuts it, Ctrl+V pastes, plus `copy` (last output, or `copy TEXT`) and `paste` commands.
- Your own code in any language: a new Code page. Put programs of your own (C, C++, Rust, Go, Zig, or a ready-made file from any language) into a Linux system, or start your own UEFI boot program or kernel written in C, C++, Rust, Zig or any language that makes a UEFI file. OSKit compiles with the compilers already on your computer, never downloads one, and shows compiler messages in plain view. Your program starts after the boot screen, menu and password and receives the chosen menu entry.
- The OSKit language (OSL): write a program once and OSKit turns it into C, C++, Rust, Go or Zig, then compiles it with the first compiler you have installed. It has numbers, true/false, text, functions, `if`, `while`, `for`, constants and built-in functions for text and input. Use it for programs inside a Linux system or for your own boot program (as C or C++ for UEFI). The Code page checks it as you type, shows the generated code in any of the languages (with a copy button) and has a built-in reference. New guide: `docs/LANGUAGE.md`. An automated test builds one program with every installed language and checks that the output is identical.
- A new Desktop step in the sidebar to design the graphical desktop of your own OS: wallpaper colour or gradient, accent, text, taskbar and window colours, taskbar at the top or bottom, clock, text on the taskbar, key hints, icon size, switches for Terminal / System info / About, and up to 12 apps of your own that show text or run a kernel command, with a live preview. Linux and existing-OS recipes get a clear explanation and a shortcut to an own-kernel desktop.
- A much more capable own kernel: command history (Up and Down), Tab completion, variables (`set X=5`, `$X`, `unset`), aliases, a memory disk (`ls`, `cat`, `write`, `append`, `rm`, `hexdump`, `source`) with files you can ship in the recipe, output redirection (`>` and `>>`), `lspci` (Intel/AMD), `uptime`, `date`, and arrow-key support in standalone mode. It works without any heap memory, so it also runs in standalone mode.
- Imported recipes that contain program code must be read and approved before OSKit builds them (`oskit build recipe out --trust-code` for the command line).

### Fixed
- A custom command name with a space or other unusual character no longer produces a confusing error: names are cleaned as you type and the message names the command.
- A harmless QEMU warning such as "Ignoring request for interrupt vector 0" is no longer reported as "The virtual machine stopped" when the machine was simply closed or shut down.

### Changed
- New modern look: switches instead of checkboxes, grouped sidebar with sections, rounded cards with soft shadows, and chips for status.
- The desktop settings moved from the System page to the new Desktop step. The sidebar now has 12 steps.
- The Boot menu, System and Security pages know about the new settings; the recipe format gained `security`, `os_family`, desktop and virtual disk fields (older recipes still open).

### Security
- New recipe fields are validated: the password salt and hash must be hex of the right length, tries and waiting time have limits, desktop app names and texts are limited.
- Compilers run only when you build, only with fixed options (recipe text cannot add compiler flags), with a time limit, and never for recipe code you have not approved. Go builds run with downloads switched off.
- `SECURITY.md` documents what the password does and does not protect (it is not disk encryption), the settings that run before the password is asked, and that a shared recipe can carry its author's password hash.

## [0.1.0] - 2026-12-18

### Fixed
- The test machine no longer stops with "combined size of system firmware exceeds 8388608 bytes" on Windows and macOS. The matching firmware variable file (`OVMF_VARS`, `AAVMF_VARS`, `edk2-i386-vars` and `edk2-arm-vars`) is now found for every QEMU layout instead of creating a blank 64 MB one. If none is found, OSKit now says so in plain words.
- The memory control now offers exact steps, so 4096 MB (4 GB) can be picked. The old slider gave odd values such as 4098 MB.

### Added
- Boot menu: a menu after the boot screen with up to 9 entries, a default entry and a countdown. Each entry adds kernel parameters (Linux) or commands (own kernel). New "Boot menu" page with suggested entries.
- Boot screen designer: title size, a fade between two background colours and a footer line.
- Own kernel: text size, your own commands that print text, and the `sysinfo` and `cpu` commands.
- Linux settings: command prompt, time zone, environment variables, extra files placed inside the system, message detail, crash restart time, ACPI switch, memory limit and screen size.
- Test machine: network card on or off, an extra persistent disk, hardware acceleration on or off.
- Build options: boot partition size and disk name.
- Advanced page with a recipe text editor (view, edit, apply with checks).

### Changed
- The interface has a new dark design: numbered steps in the sidebar, grouped settings in cards, clearer buttons and notices.
- Memory is chosen from steps (256 MB to 16 GB) with an exact field and +/- 256 MB buttons.

### Security
- New recipe fields (extra files, environment, custom commands, menu entries) are validated and size-limited, and `SECURITY.md` explains that a shared recipe is content and code from its author.

## [0.0.4] - 2026-12-18

### Added
- App icon: shown in the window title bar and taskbar, on `oskit.exe` in Windows, on the macOS app (`OSKit.app`), and in the menu entries of the Linux packages and the AppImage.
- Windows setup program (`OSKit-<version>-windows-x64-setup.exe`, built with Inno Setup) next to the `.msi` and the `.zip`. It adds a Start menu entry, an optional desktop shortcut and an uninstaller.

### Fixed
- The Windows build no longer fails when Inno Setup is already installed on the runner (Chocolatey exits with an error in that case); it is only installed when missing. Looking for the Inno Setup program also no longer stops the Windows build when one of the two usual folders does not exist.

### Changed
- Releases now publish themselves. A push to the default branch creates the GitHub release for the version in `app/Cargo.toml` (and its tag) and attaches every download. The separate "release published", tag-push and "Run workflow" publishing paths are removed; to release, bump the version, update this file and push.
- Publishing is limited to the default branch. Pull requests, other branches and the weekly build never publish.

### Security
- Fewer ways to publish: only a push to the default branch can create a release, so a tag or a hand-made release can no longer start a publish run. `SECURITY.md` describes the new release process.

## [0.0.3] - 2026-12-17

### Fixed
- Releases now get their downloads. The release job runs on every build and writes the reason into the run summary when it does not publish (for example on pull request runs).
- Publishing works from a push to the repository's default branch, from a pushed `v*` tag, from a published release (using that release's own tag), and from "Run workflow". The workflow no longer depends on the branch being called `main`.
- A release created by hand on GitHub with no files now gets the installers and archives attached.
- No more duplicate releases: publishing reuses an existing release for the version (whether its tag is `v0.0.3` or `0.0.3`), and only one publish job runs at a time.

### Security
- Release publishing never runs for pull requests or the weekly test build, and in the build workflow only the publish job has write access.
- `SECURITY.md` now explains how releases are built and how to check them.

## [0.0.2] - 2026-12-17

### Changed
- Build servers now use `ubuntu-latest` (GitHub is moving it from Ubuntu 24.04 to 26.04 LTS) instead of a fixed version; the Linux ARM64 build uses `ubuntu-26.04-arm` because GitHub has no "latest" label for ARM64.
- The bundled Linux parts (kernel, drivers, BusyBox) come from the build server's Ubuntu release. The package source for the base files follows that release automatically.
- The `.deb` package depends on `pkexec` (the old `policykit-1` name still works as an alternative).

### Security
- Documented how the bundled Linux parts are kept current, and added them to the scope of the security policy (`SECURITY.md`).
- Systems built with earlier versions keep their old Linux parts; rebuild them to receive newer Ubuntu fixes.

## [0.0.1] - 2026-12-17

### Added
- Seven-step wizard for non-developers: start, basics, boot screen designer, system and kernel settings, virtual-machine testing, USB export, share recipes.
- OSKit kernel and boot program written in Rust for Intel/AMD and ARM64, with a command line (`help`, `about`, `calc`, `time`, `mem`, `color`, ...).
- Optional standalone kernel mode with its own keyboard (PS/2) and serial drivers (Intel/AMD only, experimental).
- Linux-based systems (BusyBox, networking, start-up script, kernel parameter editor) for both CPU types.
- Use any existing ISO: test it in the virtual machine or copy it to USB.
- Boot screen designer with live preview: title, subtitle, colors, logo, progress style, duration.
- Virtual-machine testing with QEMU: serial log (copy and save), snapshots, restart fresh.
- USB export: lists only USB/removable drives, requires typing `ERASE`, verifies by reading the stick back; also saves a plain `.img` file.
- Shareable `.oskit` recipe files. Imported recipes cannot point to files on your computer, and unknown settings are rejected.
- Support for Windows, macOS (Apple Silicon and Intel) and Linux (x64 and ARM64).
- GitHub workflow that builds and tests everything, packages downloads for all five targets (installers: `.msi` for Windows, `.dmg` for macOS, `.deb`, `.rpm` and AppImage for Linux; plus `.zip` / `.tar.gz` archives), and publishes a release when a `v*` tag is pushed.
- Security policy with private vulnerability reporting, contributing guide, code of conduct, support guide, issue forms, pull request template, Dependabot and CODEOWNERS.
- Dependabot now checks daily and groups minor and patch updates; they merge automatically once the build passes. Major updates wait for review.
- The build workflow also runs when a release is published, and every Monday, so new Linux kernels and Rust releases are tested without a push.

### Changed
- Renamed the project from OSForge to OSKit (recipe files are now `.oskit`).
- Updated dependencies: `toml` 1.2, `base64` 0.23, `sha2` 0.11.

### Known limitations
- USB drive listing and writing are untested on Windows and macOS.
- The boot program is unsigned, so Secure Boot must be turned off on the target computer.
- The macOS app is not code-signed or notarised.
- Apple Silicon Macs cannot boot custom USB systems.
- The cross-platform build workflow has not yet run on GitHub.
