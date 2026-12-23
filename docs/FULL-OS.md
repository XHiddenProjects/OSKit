# Full operating system

Turn on **Desktop > Full operating system** (or start from the *Full operating system* template) and the finished
USB stick or disk image installs itself the first time it starts.

## What people see

1. **Setup**: welcome, time zone and clock, computer name, an administrator account (password at least the length you chose), network, extra apps, then an install bar that writes everything to the stick.
2. **Sign in** at every start. Wrong passwords are slowed down after three tries.
3. **Desktop** with your apps. `Esc` opens the power menu: sign out, restart, shut down.

Built in: **Files** (view, edit, create, delete), **Settings** (accounts, network, wallpaper and accent colour, date and time, computer name, about, reset), **App Store** (install and remove apps), **Terminal**, **About**. Store apps: Notes, Calculator, System Monitor, and every app you mark *Install from the App Store*.

## Where things are saved

On the boot drive, in `\oskit\data`: `system.txt` (settings), `users.txt` (accounts), `apps.txt` (installed apps) and `files\` (people's files). Passwords are stored only as salted, iterated SHA-256 hashes. This is **not disk encryption**: anyone holding the stick can read the files.

A CD/DVD (`.iso`) cannot be written to, so the full system cannot save accounts or files from it. Use a USB stick or `.img`/`.vhd`/`.vmdk`.

## Files and permissions

Files has folders inside folders. Each account has `Users\<name>` (private by default) and everyone shares `Shared`. Buttons: Open, New (file or folder), Copy, Cut, Paste, Rename, Delete (goes to the Recycle Bin), Info (size, owner, permissions), More (search, home, Shared, Recycle Bin, and for administrators the whole drive).

Each item has an owner, what the owner may do and what everyone else may do: no access, read only, or read and change. Owners and administrators change this in Info. Administrators can always open everything. Permissions are kept in `\oskit\data\perms.txt` and are enforced by OSKit's own file manager. The drive is FAT, which has no permissions of its own, so this is **not encryption**.

## Install on this computer

Settings > Install on this computer (administrators only) copies the system onto another disk and makes it the first start-up choice. You type ERASE and your password first. Afterwards the computer starts your OS without the USB stick. Tested in a virtual machine (the second virtual disk booted alone); not tested on real hardware, and some firmware ignores or resets saved boot entries - then pick the disk in the boot menu once.

## Using the ISO with Rufus

The ISO holds the full file tree and a hybrid disk header. In Rufus choose ISO mode (files are extracted to a FAT32 stick, GPT + UEFI) or DD mode (the image is written as is). Disable Secure Boot in the firmware: OSKit's boot program is not signed.

## Your own apps (no code)

On the Desktop page each app has a kind:

| Kind | What it does |
| --- | --- |
| Page of text | Shows text. |
| Runs a command | Runs one kernel command (pick it from the list). |
| Menu of commands | A list of entries, each running a command. |
| Notepad | Text people type is kept as a file. |
| Calculator, System monitor | Ready made. |

## Limits

* Keyboard, mouse and touch work. Pointers are read from USB devices (and any the firmware provides); tested with QEMU's USB tablet only, so real hardware may differ.
* It is a UEFI system with cooperative background services, not a preemptive multitasking kernel. Apps run one at a time. Drivers are `.efi` drivers loaded from `\oskit\drivers`; there are no drivers for printers, graphics cards or Wi-Fi. It is not a replacement for Windows or Linux.
* The network step configures the firmware's own network stack (DHCP or a fixed address), wired only. There is no Wi-Fi or VPN support.
* Network and Servers: adapters, Wi-Fi scan (signal only: joining a Wi-Fi network is not supported), connection test, and a Shared-folder web server. Only available when you choose the Server use at setup or install it from the Store.
* Preemptive multitasking is not implemented: services run between key presses.
* Battery: if the firmware reports a battery, an outline icon appears. Firmware cannot read the charge or charging state, so no percentage is shown.
* Browser: text-only. HTTP works directly; HTTPS depends on the firmware's TLS support, so for HTTPS sites (such as https://google.com) run `docs/relay/oskit-relay.py` on another computer and set it in Browser > Settings. The relay also hides your address, but its operator can see the pages you open.
* Secure Boot: the boot program is not signed. Turn Secure Boot off or enrol your own key.
* Windows, Linux and macOS programs cannot run here; `.efi` programs and scripts can.
* One keyboard layout (US).
* Not available in standalone mode (it needs the firmware to read and write the drive).
