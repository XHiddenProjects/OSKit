# Changelog

All notable changes to OSKit are listed here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses [Semantic Versioning](https://semver.org/).

## [0.0.2] - 2026-12-17

### Changed
- Build servers now use `ubuntu-latest` (GitHub is moving it from Ubuntu 24.04 to 26.04 LTS) instead of a fixed version; the Linux ARM64 build uses `ubuntu-26.04-arm` because GitHub has no "latest" label for ARM64.
- The bundled Linux parts (kernel, drivers, BusyBox) come from the build server's Ubuntu release. The package source for the base files follows that release automatically.
- The `.deb` package depends on `pkexec` (the old `policykit-1` name still works as an alternative).

### Fixed
- The release job now also runs on pushes to `main`: when the version in `app/Cargo.toml` has no release yet, it creates the tag and the GitHub release (with that version's changelog notes) and attaches all downloads. Before, it only ran for pushed tags. The job now always runs and writes the reason into the run summary when it does not publish (for example, pull request runs). The workflow no longer depends on the branch being called `main`: it builds on every push and publishes from whichever branch is the repository's default.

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

[0.0.2]: https://github.com/XHiddenProjects/OSKit/compare/v0.0.1...v0.0.2
[0.0.1]: https://github.com/XHiddenProjects/OSKit/releases/tag/v0.0.1