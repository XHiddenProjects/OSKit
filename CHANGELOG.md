# Changelog

All notable changes to OSKit are listed here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses [Semantic Versioning](https://semver.org/).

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
