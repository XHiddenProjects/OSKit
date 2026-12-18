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

Only the latest release receives security fixes while OSKit is on 0.x (currently **0.1.0**). Older versions should be updated.

## What counts as a security issue

OSKit writes to disks and runs files that may come from other people, so these areas matter most:

| Area | Examples of problems we want to hear about |
|---|---|
| **USB writing** (`core/src/usb.rs`) | Offering or writing to a drive that is not a removable/USB drive, such as a system disk; skipping the confirmation; writing the wrong device. |
| **Shared recipes** (`core/src/recipe.rs`) | A recipe that reads or writes files outside OSKit's folders, runs something on the host, or overrides settings it should not (a recipe's ISO path is deliberately ignored on import). |
| **Image building** (`core/src/image_builder.rs`) | Text in a recipe (title, welcome message, ...) that can change boot settings, escape the image, or corrupt it. |
| **Privilege handling** | Weaknesses in how OSKit asks for administrator rights (`pkexec`, `osascript`, PowerShell). |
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
* The Linux systems OSKit builds have a root shell and no password. They are meant for testing and personal use, not for servers.
* The macOS app is not code-signed or notarised yet.

## Staying safe as a user

* Download OSKit only from this repository's Releases page.
* Check the drive name and size shown before you type ERASE.
* Test in the virtual machine before writing to a USB stick.
