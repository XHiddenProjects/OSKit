//! The command line of the OSKit kernel. It never allocates, so it works
//! both with and without the firmware.
use crate::{config::Config, console::Console};
use core::fmt::Write;
use uefi::runtime::{self, ResetType};
use uefi::Status;

pub struct Machine {
    pub usable_mib: u64,
}

/// The processor's name, read with the CPUID instruction.
#[cfg(target_arch = "x86_64")]
#[allow(unused_unsafe)]
fn cpu_name(buf: &mut [u8; 48]) -> &str {
    use core::arch::x86_64::__cpuid;
    // SAFETY: CPUID exists on every 64-bit Intel/AMD processor.
    unsafe {
        if __cpuid(0x8000_0000).eax < 0x8000_0004 {
            return "unknown";
        }
        for (i, leaf) in (0x8000_0002u32..=0x8000_0004).enumerate() {
            let r = __cpuid(leaf);
            for (j, reg) in [r.eax, r.ebx, r.ecx, r.edx].into_iter().enumerate() {
                buf[i * 16 + j * 4..i * 16 + j * 4 + 4].copy_from_slice(&reg.to_le_bytes());
            }
        }
    }
    core::str::from_utf8(buf).unwrap_or("unknown").trim_matches(|c: char| c == '\0' || c == ' ')
}

#[cfg(not(target_arch = "x86_64"))]
fn cpu_name(_: &mut [u8; 48]) -> &str {
    "ARM64 processor"
}

const HELP: &[(&str, &str)] = &[
    ("help", "list commands"),
    ("copy", "copy last output, or: copy TEXT"),
    ("paste", "show the clipboard (Ctrl+V pastes while typing)"),
    ("about", "about this system"),
    ("clear", "clear the screen"),
    ("echo", "print text"),
    ("calc", "calculator, e.g. calc 6 * 7"),
    ("time", "show date and time"),
    ("mem", "show memory"),
    ("color", "text colour, e.g. color 00ff00"),
    ("sysinfo", "summary of this system"),
    ("cpu", "name of the processor"),
    ("set", "set NAME=value (use $NAME later); alone lists them"),
    ("unset", "remove a variable or alias"),
    ("alias", "alias NAME=command; alone lists them"),
    ("history", "lines you typed (Up/Down keys recall them)"),
    ("ls", "list files in memory"),
    ("cat", "show a file: cat NAME"),
    ("write", "write TEXT to a file: write NAME text (\\n = new line)"),
    ("append", "add TEXT to a file"),
    ("rm", "delete a file"),
    ("hexdump", "show a file as hex: hexdump NAME"),
    ("source", "run the lines of a file as commands"),
    ("lspci", "list PCI devices (Intel/AMD)"),
    ("uptime", "time since the kernel started"),
    ("date", "show date and time"),
    ("reboot", "restart the computer"),
    ("shutdown", "turn the computer off"),
];

fn enabled(cfg: &Config, name: &str) -> bool {
    matches!(name, "help" | "reboot" | "shutdown" | "copy" | "paste" | "set" | "unset" | "alias" | "history" | "source")
        || cfg.get("commands").is_none_or(|l| l.split(',').any(|c| c == name))
}

fn calc(args: &str) -> Option<i64> {
    let mut parts = args.split_whitespace();
    let a: i64 = parts.next()?.parse().ok()?;
    let op = parts.next()?;
    let b: i64 = parts.next()?.parse().ok()?;
    match op {
        "+" => a.checked_add(b),
        "-" => a.checked_sub(b),
        "*" | "x" => a.checked_mul(b),
        "/" => a.checked_div(b),
        "%" => a.checked_rem(b),
        _ => None,
    }
}

fn void<T>(_: T) {}

fn secs(t: &uefi::runtime::Time) -> u32 {
    t.hour() as u32 * 3600 + t.minute() as u32 * 60 + t.second() as u32
}

struct Start(core::cell::Cell<Option<u32>>);
// SAFETY: single processor, no interrupts.
unsafe impl Sync for Start {}
impl Start {
    fn get(&self) -> Option<u32> {
        self.0.get()
    }
}
static START: Start = Start(core::cell::Cell::new(None));

/// Turns `\\n` into a real line break. Returns the length.
fn unescape(text: &str, out: &mut [u8]) -> usize {
    let (mut n, b) = (0, text.as_bytes());
    let mut i = 0;
    while i < b.len() && n < out.len() {
        if b[i] == b'\\' && b.get(i + 1) == Some(&b'n') {
            out[n] = b'\n';
            i += 2;
        } else {
            out[n] = b[i];
            i += 1;
        }
        n += 1;
    }
    n
}

fn set_cmd(out: &mut Console, args: &str) -> core::fmt::Result {
    let st = crate::state::get();
    if args.trim().is_empty() {
        for v in st.vars.iter() {
            let _ = writeln!(out, "  {}={}", v.name(), v.value());
        }
        return Ok(());
    }
    match args.trim().split_once('=') {
        Some((k, v)) if st.vars.set(k.trim(), v.trim()) => Ok(()),
        _ => writeln!(out, "Usage: set NAME=value   (letters, digits and _; up to 16 variables)"),
    }
}

fn alias_cmd(out: &mut Console, args: &str) -> core::fmt::Result {
    let st = crate::state::get();
    if args.trim().is_empty() {
        for v in st.aliases.iter() {
            let _ = writeln!(out, "  {}={}", v.name(), v.value());
        }
        return Ok(());
    }
    match args.trim().split_once('=') {
        Some((k, v)) if st.aliases.set(k.trim(), v.trim()) => Ok(()),
        _ => writeln!(out, "Usage: alias NAME=command   (up to 8 aliases)"),
    }
}

fn class_name(c: u8) -> &'static str {
    match c {
        0 => "unclassified",
        1 => "storage",
        2 => "network",
        3 => "display",
        4 => "multimedia",
        5 => "memory",
        6 => "bridge",
        7 => "communication",
        8 => "system",
        9 => "input",
        12 => "serial bus",
        _ => "other",
    }
}

fn lspci(out: &mut Console) -> core::fmt::Result {
    if !crate::hw::HAS_PCI {
        return writeln!(out, "PCI listing is only available on Intel/AMD computers.");
    }
    let mut n = 0;
    for bus in 0..=255u8 {
        for dev in 0..32u8 {
            let id = crate::hw::pci_read(bus, dev, 0, 0);
            if id & 0xffff == 0xffff {
                continue;
            }
            let multi = crate::hw::pci_read(bus, dev, 0, 0x0c) >> 16 & 0x80 != 0;
            for func in 0..if multi { 8 } else { 1 } {
                let id = crate::hw::pci_read(bus, dev, func, 0);
                if id & 0xffff == 0xffff {
                    continue;
                }
                let class = crate::hw::pci_read(bus, dev, func, 8) >> 16;
                n += 1;
                let _ = writeln!(out, "  {bus:02x}:{dev:02x}.{func} {:04x}:{:04x}  {} ({:04x})", id & 0xffff, id >> 16, class_name((class >> 8) as u8), class);
            }
        }
    }
    writeln!(out, "{n} device(s).")
}

/// Replaces `$NAME` with the variable's value and a leading alias with its command.
fn expand(line: &str, buf: &mut [u8; 256]) -> usize {
    let st = crate::state::get();
    let mut n = 0;
    let mut put = |b: &[u8], n: &mut usize| {
        for &c in b {
            if *n < buf.len() {
                buf[*n] = c;
                *n += 1;
            }
        }
    };
    let trimmed = line.trim_start();
    let (first, rest) = trimmed.split_once(' ').unwrap_or((trimmed, ""));
    let mut body = trimmed;
    let mut tail = "";
    if let Some(a) = st.aliases.get(first) {
        put(a.as_bytes(), &mut n);
        body = rest;
        tail = " ";
    }
    put(tail.as_bytes(), &mut n);
    let b = body.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'$' {
            let end = (i + 1..b.len()).find(|&j| !(b[j].is_ascii_alphanumeric() || b[j] == b'_')).unwrap_or(b.len());
            let name = core::str::from_utf8(&b[i + 1..end]).unwrap_or("");
            if let Some(v) = st.vars.get(name) {
                put(v.as_bytes(), &mut n);
                i = end;
                continue;
            }
        }
        put(&b[i..=i], &mut n);
        i += 1;
    }
    n
}

/// Aliases, variables and `> file` / `>> file`, then the command itself.
pub fn run_line(out: &mut Console, cfg: &Config, m: &Machine, line: &str) {
    let mut buf = [0u8; 256];
    let n = expand(line, &mut buf);
    let line = core::str::from_utf8(&buf[..n]).unwrap_or("");
    let first = line.trim().split(' ').next().unwrap_or("");
    // `set` and `alias` keep their text as typed.
    if let Some((cmd, file)) = line.rsplit_once(" >> ").map(|(c, f)| (c, (f, true))).or_else(|| line.rsplit_once(" > ").map(|(c, f)| (c, (f, false)))) {
        if !matches!(first, "set" | "alias" | "write" | "append") {
            out.begin_capture();
            out.mute(true);
            execute(out, cfg, m, cmd);
            out.mute(false);
            out.end_capture();
            let mut data = [0u8; crate::state::FILE_MAX];
            let len = out.captured().len().min(data.len());
            data[..len].copy_from_slice(&out.captured()[..len]);
            let (name, append) = (file.0.trim(), file.1);
            if crate::state::get().write(name, &data[..len], append) {
                let _ = writeln!(out, "Saved {name}.");
            } else {
                let _ = writeln!(out, "Could not save \"{name}\" (letters, digits . _ -, up to 16 files).");
            }
            return;
        }
    }
    execute(out, cfg, m, line);
}

pub fn execute(out: &mut Console, cfg: &Config, m: &Machine, line: &str) {
    let (cmd, args) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
    if cmd.is_empty() {
        return;
    }
    if START.get().is_none() {
        if let Ok(t) = runtime::get_time() {
            START.0.set(Some(secs(&t)));
        }
    }
    if let Some(code) = cfg.script(cmd) {
        crate::script::run(out, cfg, m, code, args.trim());
        return;
    }
    if let Some(text) = cfg.custom(cmd) {
        for l in text.split("\\n") {
            let _ = writeln!(out, "{l}");
        }
        return;
    }
    if !enabled(cfg, cmd) {
        let _ = writeln!(out, "Unknown command: {cmd}. Type help.");
        return;
    }
    let _ = match cmd {
        "copy" => {
            if args.trim().is_empty() {
                out.copy_last_output();
                writeln!(out, "Copied the last output ({} characters).", out.clipboard().len())
            } else {
                out.copy(args.trim().as_bytes());
                writeln!(out, "Copied.")
            }
        }
        "paste" => {
            let mut clip = [0u8; crate::console::CLIP];
            let n = out.clipboard().len();
            clip[..n].copy_from_slice(out.clipboard());
            writeln!(out, "{}", core::str::from_utf8(&clip[..n]).unwrap_or(""))
        }
        "help" => {
            let r = HELP.iter().filter(|(n, _)| enabled(cfg, n)).try_for_each(|(n, d)| writeln!(out, "  {n:<10}{d}"));
            for n in cfg.customs() {
                let _ = writeln!(out, "  {n:<10}(custom)");
            }
            r
        }
        "sysinfo" => {
            let mut b = [0u8; 48];
            let (w, h) = out.screen.as_ref().map_or((0, 0), |s| (s.w, s.h));
            writeln!(
                out,
                "System:   {}\nKernel:   OSKit {} ({})\nProcessor: {}\nMemory:   {} MiB\nScreen:   {w}x{h}\nMode:     {}",
                cfg.str("title", "My OS"),
                env!("CARGO_PKG_VERSION"),
                if cfg!(target_arch = "x86_64") { "x86_64" } else { "ARM64" },
                cpu_name(&mut b),
                m.usable_mib,
                if out.standalone { "standalone" } else { "compatible" },
            )
        }
        "cpu" => {
            let mut b = [0u8; 48];
            writeln!(out, "{}", cpu_name(&mut b))
        }
        "about" => writeln!(
            out,
            "{} - built with OSKit. Kernel {} ({}), {} mode.",
            cfg.str("title", "My OS"),
            env!("CARGO_PKG_VERSION"),
            if cfg!(target_arch = "x86_64") { "x86_64" } else { "ARM64" },
            if out.standalone { "standalone" } else { "compatible" },
        ),
        "set" => set_cmd(out, args),
        "alias" => alias_cmd(out, args),
        "unset" => {
            let st = crate::state::get();
            let a = args.trim();
            if st.vars.remove(a) || st.aliases.remove(a) {
                Ok(())
            } else {
                writeln!(out, "No variable or alias named \"{a}\".")
            }
        }
        "history" => {
            let h = &crate::state::get().history;
            for back in (1..=h.len()).rev() {
                let _ = writeln!(out, "  {}", h.get(back).unwrap_or(""));
            }
            Ok(())
        }
        "ls" => {
            let st = crate::state::get();
            let mut n = 0;
            for f in st.files() {
                n += 1;
                let _ = writeln!(out, "  {:<16}{:>5} bytes", f.name(), f.data().len());
            }
            writeln!(out, "{n} file(s). Files live in memory and are gone after a restart.")
        }
        "cat" => match crate::state::get().file(args.trim()) {
            Some(f) => {
                let _ = out.write_str(core::str::from_utf8(f.data()).unwrap_or(""));
                if !f.data().ends_with(b"\n") {
                    out.put('\n');
                }
                Ok(())
            }
            None => writeln!(out, "No file named \"{}\". Type ls.", args.trim()),
        },
        "write" | "append" => {
            let (name, text) = args.trim().split_once(' ').unwrap_or((args.trim(), ""));
            let mut buf = [0u8; crate::state::FILE_MAX];
            let n = unescape(text, &mut buf);
            if crate::state::get().write(name, &buf[..n], cmd == "append") {
                writeln!(out, "Saved {name}.")
            } else {
                writeln!(out, "Usage: {cmd} NAME text   (name: letters, digits . _ -, up to 16; at most 16 files)")
            }
        }
        "rm" => {
            if crate::state::get().remove(args.trim()) {
                writeln!(out, "Deleted.")
            } else {
                writeln!(out, "No file named \"{}\".", args.trim())
            }
        }
        "hexdump" => match crate::state::get().file(args.trim()) {
            Some(f) => {
                for (i, row) in f.data().chunks(16).enumerate() {
                    let _ = write!(out, "{:04x}  ", i * 16);
                    for j in 0..16 {
                        match row.get(j) {
                            Some(b) => {
                                let _ = write!(out, "{b:02x} ");
                            }
                            None => {
                                let _ = out.write_str("   ");
                            }
                        }
                    }
                    for &b in row {
                        out.put(if (b' '..=b'~').contains(&b) { b as char } else { '.' });
                    }
                    out.put('\n');
                }
                Ok(())
            }
            None => writeln!(out, "No file named \"{}\".", args.trim()),
        },
        "source" => {
            let st = crate::state::get();
            if st.depth >= 4 {
                return void(writeln!(out, "Too many nested source commands."));
            }
            let mut buf = [0u8; crate::state::FILE_MAX];
            let Some(f) = st.file(args.trim()) else {
                return void(writeln!(out, "No file named \"{}\".", args.trim()));
            };
            let n = f.data().len();
            buf[..n].copy_from_slice(f.data());
            st.depth += 1;
            for l in core::str::from_utf8(&buf[..n]).unwrap_or("").lines() {
                run_line(out, cfg, m, l);
            }
            crate::state::get().depth -= 1;
            Ok(())
        }
        "lspci" => lspci(out),
        "uptime" => match (runtime::get_time(), START.get()) {
            (Ok(t), Some(s)) => {
                let now = secs(&t);
                let d = (now + 86_400 - s) % 86_400;
                writeln!(out, "up {}h {:02}m {:02}s", d / 3600, d / 60 % 60, d % 60)
            }
            _ => writeln!(out, "This computer has no clock."),
        },
        "clear" => {
            out.clear();
            Ok(())
        }
        "echo" => writeln!(out, "{args}"),
        "calc" => match calc(args) {
            Some(v) => writeln!(out, "{v}"),
            None => writeln!(out, "Usage: calc <number> <+ - * / %> <number>"),
        },
        "time" | "date" => match runtime::get_time() {
            Ok(t) => writeln!(
                out,
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                t.year(), t.month(), t.day(), t.hour(), t.minute(), t.second()
            ),
            Err(_) => writeln!(out, "This computer has no clock."),
        },
        "mem" => writeln!(out, "{} MiB of usable memory", m.usable_mib),
        "color" => match (args.len(), u32::from_str_radix(args, 16)) {
            (6, Ok(c)) => {
                if let Some(s) = out.screen.as_mut() {
                    s.fg = c;
                }
                Ok(())
            }
            _ => writeln!(out, "Usage: color RRGGBB"),
        },
        "reboot" => {
            runtime::reset(ResetType::COLD, Status::SUCCESS, None);
            Ok(())
        }
        "shutdown" => {
            runtime::reset(ResetType::SHUTDOWN, Status::SUCCESS, None);
            Ok(())
        }
        _ => writeln!(out, "Unknown command: {cmd}. Type help."),
    };
}

/// `extra` is the chosen boot menu entry's commands.
pub fn run(out: &mut Console, cfg: &Config, m: &Machine, extra: &str) -> ! {
    loop {
        session(out, cfg, m, extra, false);
    }
}

/// The command line. Returns when the user types `exit` and `can_exit` is set.
pub fn session(out: &mut Console, cfg: &Config, m: &Machine, extra: &str, can_exit: bool) {
    crate::state::get().load(cfg);
    let _ = writeln!(out, "{}\n", cfg.str("welcome", "Welcome! Type help."));
    if can_exit {
        let _ = writeln!(out, "Type exit to go back to the desktop.\n");
    }
    for line in cfg.str("autorun", "").split(';').chain(extra.split(';')) {
        run_line(out, cfg, m, line);
    }
    let prompt = cfg.str("prompt", "> ");
    let mut buf = [0u8; crate::state::LINE];
    loop {
        let _ = out.write_str(prompt);
        let len = read_line(out, Some(cfg), prompt, &mut buf);
        out.put('\n');
        let line = core::str::from_utf8(&buf[..len]).unwrap_or("");
        crate::state::get().history.push(line);
        if can_exit && line.trim() == "exit" {
            return;
        }
        let word = line.trim().split(' ').next().unwrap_or("");
        let keep = matches!(word, "copy" | "paste");
        if !keep {
            out.begin_capture();
        }
        run_line(out, cfg, m, line);
        out.end_capture();
    }
}

/// Every command name that can be typed.
fn names<'a>(cfg: &'a Config, f: &mut dyn FnMut(&'a str)) {
    for (n, _) in HELP.iter().filter(|(n, _)| enabled(cfg, n)) {
        f(n);
    }
    for n in cfg.customs() {
        f(n);
    }
}

/// Finishes the command name being typed. Returns the new length.
fn complete(out: &mut Console, cfg: &Config, prompt: &str, buf: &mut [u8; crate::state::LINE], len: usize) -> usize {
    if buf[..len].contains(&b' ') {
        return len;
    }
    let typed = core::str::from_utf8(&buf[..len]).unwrap_or("").to_owned_prefix();
    let (mut count, mut common, mut clen) = (0usize, [0u8; 24], 0usize);
    names(cfg, &mut |n| {
        if n.starts_with(typed.as_str()) {
            if count == 0 {
                clen = n.len().min(24);
                common[..clen].copy_from_slice(&n.as_bytes()[..clen]);
            } else {
                let k = (0..clen).take_while(|&i| n.as_bytes().get(i) == Some(&common[i])).count();
                clen = k;
            }
            count += 1;
        }
    });
    if count == 0 {
        return len;
    }
    let mut len = len;
    for &b in &common[len.min(clen)..clen] {
        if len < buf.len() {
            buf[len] = b;
            len += 1;
            out.put(b as char);
        }
    }
    if count == 1 && len < buf.len() {
        buf[len] = b' ';
        len += 1;
        out.put(' ');
    } else if count > 1 && clen == typed.len() {
        out.put('\n');
        names(cfg, &mut |n| {
            if n.starts_with(typed.as_str()) {
                let _ = write!(out, "{n}  ");
            }
        });
        let _ = write!(out, "\n{prompt}");
        let _ = out.write_str(core::str::from_utf8(&buf[..len]).unwrap_or(""));
    }
    len
}

/// A tiny helper so the typed word survives the buffer changing.
trait OwnedPrefix {
    fn to_owned_prefix(&self) -> Prefix;
}
struct Prefix([u8; 24], usize);
impl Prefix {
    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.0[..self.1]).unwrap_or("")
    }
    fn len(&self) -> usize {
        self.1
    }
}
impl OwnedPrefix for str {
    fn to_owned_prefix(&self) -> Prefix {
        let mut p = Prefix([0; 24], self.len().min(24));
        p.0[..p.1].copy_from_slice(&self.as_bytes()[..p.1]);
        p
    }
}

/// Reads one line. Up/Down recall history, Tab completes a command, Ctrl+C
/// copies the line, Ctrl+X cuts it, Ctrl+V pastes.
pub fn read_line(out: &mut Console, cfg: Option<&Config>, prompt: &str, buf: &mut [u8; crate::state::LINE]) -> usize {
    let mut len = 0;
    let mut back = 0usize; // 0 = the line being typed
    loop {
        match out.read_key() {
            '\n' => return len,
            '\x08' if len > 0 => {
                len -= 1;
                out.put('\x08');
            }
            '\t' if cfg.is_some() => len = complete(out, cfg.unwrap_or_else(|| unreachable!()), prompt, buf, len),
            c @ ('\x10' | '\x0e') if cfg.is_some() => {
                let target = if c == '\x10' { back + 1 } else { back.saturating_sub(1) };
                let hist = &crate::state::get().history;
                if target == 0 || hist.get(target).is_some() {
                    while len > 0 {
                        len -= 1;
                        out.put('\x08');
                    }
                    back = target;
                    if let Some(h) = hist.get(back) {
                        for &b in h.as_bytes() {
                            buf[len] = b;
                            len += 1;
                            out.put(b as char);
                        }
                    }
                }
            }
            '\x03' => out.copy(&buf[..len]),
            '\x18' => {
                out.copy(&buf[..len]);
                while len > 0 {
                    len -= 1;
                    out.put('\x08');
                }
            }
            '\x16' => {
                let mut clip = [0u8; crate::console::CLIP];
                let n = out.clipboard().len();
                clip[..n].copy_from_slice(out.clipboard());
                for &b in &clip[..n] {
                    if len < buf.len() {
                        buf[len] = b;
                        len += 1;
                        out.put(b as char);
                    }
                }
            }
            c if (' '..='~').contains(&c) && len < buf.len() => {
                buf[len] = c as u8;
                len += 1;
                out.put(c);
            }
            _ => {}
        }
    }
}
