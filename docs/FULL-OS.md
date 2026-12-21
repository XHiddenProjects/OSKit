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

* Keyboard only (Tab or arrows, Enter, Esc). No mouse yet.
* The network step configures the firmware's own network stack (DHCP or a fixed address). The system has no web browser or other internet apps.
* One keyboard layout (US).
* Not available in standalone mode (it needs the firmware to read and write the drive).
