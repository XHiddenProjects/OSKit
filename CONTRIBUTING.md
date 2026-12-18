# Contributing to OSKit

Thank you for helping! You do not need to be a programmer: bug reports, ideas, templates and
documentation fixes are just as valuable.

## Ways to help

* **Report a bug** or **suggest a feature** with the issue forms.
* **Share a recipe** idea or a new template (`Recipe::templates()` in `core/src/recipe.rs`).
* **Test on real hardware** (Windows, macOS, Linux; Intel/AMD and ARM64) and tell us what happened.
  This is the most useful help right now: USB writing on Windows and macOS is untested.
* **Improve the docs** in `README.md`.

## Project layout

| Folder | What it is |
|---|---|
| `boot/` | `no_std` Rust UEFI boot program and the OSKit kernel (own Cargo workspace, built for `*-unknown-uefi`) |
| `core/` | Recipes, disk-image builder, QEMU control, USB writer |
| `app/` | The window (egui) |
| `scripts/` | Builds the boot program and Linux base files |
| `assets/` | Built boot program (`bootx64.efi`, `bootaa64.efi`) |
| `base/` | Linux kernel, BusyBox and drivers (generated, not committed) |

## Setting up

```sh
rustup component add rust-src
RUSTC_BOOTSTRAP=1 BOOT_CARGO_FLAGS="-Zbuild-std=core,alloc,compiler_builtins -Zbuild-std-features=compiler-builtins-mem" sh scripts/build-boot.sh
sh scripts/make-all-base-packs.sh      # Debian/Ubuntu with sudo
cargo run -p oskit --release
```

You also need QEMU (`qemu-system-x86_64`, `qemu-system-aarch64`, `qemu-img`) and UEFI firmware (OVMF / AAVMF) to test.

## Before you open a pull request

```sh
cargo fmt --all
cargo test -p oskit-core
cargo build --release --example boottest -p oskit-core
./target/release/examples/boottest x86_64 kernel     # also: standalone, linux (and aarch64: slow)
```

* If you changed `boot/`, rebuild the boot program and run the boot tests above.
* Keep user-facing messages in plain language: assume the reader is not a developer.
* **Anything that writes to disks needs extra care.** Keep the checks that only offer USB/removable drives and the typed `ERASE` confirmation. Add a test.
* Treat recipes as untrusted input.
* Keep pull requests focused; describe what you tested and on which system.

## Releasing

Releases are automatic. Bump the version in `core/`, `app/` and `boot/` `Cargo.toml`, add a section for it to `CHANGELOG.md`, and push to the default branch. The workflow builds everything and creates the GitHub release (with that changelog section as its notes). Pull requests only test the build.

## Dependencies

Dependabot opens update pull requests daily. Minor and patch updates merge by themselves when the build passes; major updates need a human review (check the changelog of the crate, run the boot tests).

## Commit and review

Small commits with clear messages are easiest to review. A maintainer will review your pull request; please be patient and kind
(see the [Code of Conduct](CODE_OF_CONDUCT.md)).

## Security

Do not report vulnerabilities in public issues. See [SECURITY.md](SECURITY.md).

## License

By contributing you agree your work is released under the [MIT License](LICENSE).
