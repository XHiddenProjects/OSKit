# Security Policy

## Reporting a vulnerability

Please **do not** open a public issue for a security problem.

Report it privately with GitHub's **"Report a vulnerability"** button on the
repository's **Security** tab, or go straight to
[the private report form](https://github.com/XHiddenProjects/OSKit/security/advisories/new).
Reports are visible only to the maintainers (XHiddenProjects) until a fix is released. Include:

* what you found and which part of OSKit it affects,
* steps or a recipe file that reproduces it,
* your operating system and OSKit version.

You can expect an acknowledgement within 7 days and a status update within 30 days.
We will credit you in the release notes unless you prefer to stay anonymous.

## Supported versions

Only the latest release receives security fixes while OSKit is on 0.x (currently **0.5.0**). Older versions should be updated.

## What counts as a security issue

OSKit writes to disks and runs files that may come from other people, so these areas matter most:

| Area | Examples of problems we want to hear about |
|---|---|
| **USB writing** (`core/src/usb.rs`) | Offering or writing to a drive that is not a removable/USB drive, such as a system disk; skipping the confirmation; writing the wrong device. |
| **Shared recipes** (`core/src/recipe.rs`) | A recipe that reads or writes files outside OSKit's folders, runs something on the host, or overrides settings it should not (a recipe's ISO path is deliberately ignored on import). |
| **Passwords and hardening** (`core/src/security.rs`, the login script in `core/src/image_builder.rs`, `boot/src/security.rs`) | A way to get past the password prompt, to learn the password from a recipe or an image, to lock someone out through a shared recipe, or a hardening option that does not do what the Security page says. |
| **Your own code** (`core/src/toolchain.rs`, `core/src/script.rs`) | A recipe that makes OSKit run a compiler with options it should not, read files it should not, or build code you did not approve; or an OSKit Script that crashes or hangs the kernel. |
| **Image building** (`core/src/image_builder.rs`) | Text in a recipe (title, welcome message, ...) that can change boot settings, escape the image, or corrupt it. |
| **Privilege handling** | Weaknesses in how OSKit asks for administrator rights (`pkexec`, `osascript`, PowerShell). |
| **Tool installer** (`core/src/tools.rs`) | A way to make OSKit install or run something the person did not see and approve, to run a command other than the listed package-manager commands, or to capture the administrator password. |
| **Bundled Linux parts** (`base/`) | The Linux kernel, drivers and BusyBox inside the systems OSKit builds come from **Ubuntu** packages (the release of the build server). A known flaw in one of them that affects OSKit systems, or an out-of-date copy in a release, is worth reporting. |
| **Release downloads** | A published build that does not match the source in this repository. |

## How the bundled Linux parts are kept current

* Each release is built from the **latest Ubuntu** kernel, drivers and BusyBox available at build time. The build server uses GitHub's `ubuntu-latest`, so the Ubuntu release follows GitHub's own upgrades (currently moving from 24.04 to 26.04 LTS).
* The build also runs every Monday and when a release is published, so a broken or changed package is noticed quickly.
* Dependabot checks Rust dependencies and GitHub Actions daily; minor and patch updates merge once the build passes.
* To get newer Linux parts, install the newest OSKit release. Systems you already built keep the parts they were made with: rebuild them to pick up fixes.

## How releases are made

* Every download on the Releases page is built by the GitHub Actions workflow in this repository (`.github/workflows/build.yml`) from the source at the tagged commit. Nothing is uploaded by hand.
* Publishing is automatic and runs only for a push to the repository's default branch. Pull requests, other branches, tags, hand-made releases and the weekly test build never publish.
* In the build workflow only the publish job has write access; the build jobs are read-only. One publish runs at a time. (The separate Dependabot auto-merge workflow also has write access, but only acts on Dependabot pull requests, and never on major updates.)
* To check a download: it should be attached to the release by `github-actions`, and its version should match the tag. You can also build the same version yourself from the source (see `CONTRIBUTING.md`).
* The downloads are **not code-signed** yet, so Windows SmartScreen (for the `.msi` and setup `.exe`) and macOS Gatekeeper will warn. Only download from this repository's Releases page.

## Things that are by design

* A recipe can contain **extra files**, **environment variables**, **custom commands** and **boot menu entries** (kernel parameters or commands). They are written into, or run inside, the system you build, never on your computer. Extra file paths are checked when a recipe is validated and the sizes of every field are limited, but treat all of it as code and content from its author.
* A recipe can contain a **start-up script**. It runs inside the *virtual machine or USB system you build*, not on your computer, but it is still code: only import recipes from people you trust.
* The boot program is **not signed**, so it does not start with Secure Boot turned on. This is documented, not a vulnerability.
* Security options for the systems you build (Security page): a **password**, a **password for boot menu entries**, a **hardened kernel**, **hardened settings** and **removed tools**. The password is stored only as a salted SHA-256 hash that is scrambled 1000 times. That slows guessing but is much weaker than a purpose-built password hash, so use a long password. It controls who can use the running system and is **not disk encryption**: anyone with the USB stick or image can read its files, and the hash is in the image. The start-up script runs before the password is asked. A shared recipe can carry its author's password hash: import recipes only from people you trust, and set your own password.
* Without a password, the Linux systems OSKit builds have a root shell. Turn on the Security options for anything other people can reach. They are meant for testing and personal use, not for servers.
* **Your own code.** The Code page runs compilers that are already installed on your computer (clang, gcc, zig, rustc, go). Building a recipe that contains program code compiles that code on your machine, and the programs then run with full rights inside the system you build. OSKit asks you to approve code from imported recipes, uses fixed compiler options, stops a compiler after 3 minutes and limits sizes, but compilers are not a sandbox: a source file can include files from your computer (for example with `#include`) and they would end up in the image. Read code before approving it.
* OSKit Script commands run inside the kernel's own small interpreter with limits (steps, stack, variables, size) and can be stopped with Ctrl+C. They can run other kernel commands, so treat a shared recipe's commands like any other code.
* The desktop of an own kernel is a simple keyboard-controlled screen, not a multi-user system. It does not isolate its apps.
* For an **existing OS** (Windows, Linux, Android, macOS, others) OSKit only starts the installer you provide in a virtual machine or copies it to a USB stick. It does not download, include or change that software, and its security is up to that system.
* The macOS app is not code-signed or notarised yet.

## Staying safe as a user

* Download OSKit only from this repository's Releases page.
* Check the drive name and size shown before you type ERASE.
* Test in the virtual machine before writing to a USB stick.

## The OSKit language and kernel files

* OSL code is turned into C, C++, Rust, Go or Zig by OSKit itself and compiled with the same fixed compiler options, time limit and approval rule as any other program code. Texts in the source cannot add compiler options: they are written as escaped literals.
* Kernel files, desktop apps and their commands are plain data in the recipe. An imported recipe can start a desktop app that runs a kernel command: review them like custom commands.
* The kernel's memory disk is not protected storage: anyone at the keyboard can read it and it is gone after a restart. Do not put secrets in it.
* **Installing QEMU and compilers.** The Start page can install missing tools with your computer's package manager (winget, Homebrew, apt, dnf, pacman or zypper). OSKit shows the exact commands first and runs them only after you press *Run these commands*. Administrator rights are requested by your system (pkexec, sudo or Windows' own prompt); OSKit never sees your password. The packages come from your package manager's sources and are as trustworthy as those. The Windows setup program offers the same installs as an optional, visible step; the Debian and RPM packages list them as recommended packages; the macOS disk image has an `Install tools.command` helper that asks before it runs.
* **Random salts.** Password salts come from the operating system's random source.
* **Removing tools.** `oskit remove-tools` removes only programs that OSKit recorded as installed by itself, using your package manager's own removal command. The Windows uninstaller asks first.
* **USB writing.** The administrator helper only writes to drives OSKit lists as USB or removable, whatever its command line says, and reports the real reason when it fails.
* **Full operating system.** Accounts are stored as salted, iterated hashes with a salt from the firmware's random generator. This protects the password, not the files: there is no disk encryption.

