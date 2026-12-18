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

Only the latest release receives security fixes while OSKit is on 0.x.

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

## Things that are by design

* A recipe can contain a **start-up script**. It runs inside the *virtual machine or USB system you build*, not on your computer, but it is still code: only import recipes from people you trust.
* The boot program is **not signed**, so it does not start with Secure Boot turned on. This is documented, not a vulnerability.
* The Linux systems OSKit builds have a root shell and no password. They are meant for testing and personal use, not for servers.
* The macOS app is not code-signed or notarised yet.

## Staying safe as a user

* Download OSKit only from this repository's Releases page.
* Check the drive name and size shown before you type ERASE.
* Test in the virtual machine before writing to a USB stick.
