//! The command line of the OSKit kernel. It never allocates, so it works
//! both with and without the firmware.
use crate::{config::Config, console::Console};
use core::fmt::Write;
use uefi::runtime::{self, ResetType};
use uefi::Status;

pub struct Machine {
    pub usable_mib: u64,
}

const HELP: &[(&str, &str)] = &[
    ("help", "list commands"),
    ("about", "about this system"),
    ("clear", "clear the screen"),
    ("echo", "print text"),
    ("calc", "calculator, e.g. calc 6 * 7"),
    ("time", "show date and time"),
    ("mem", "show memory"),
    ("color", "text colour, e.g. color 00ff00"),
    ("reboot", "restart the computer"),
    ("shutdown", "turn the computer off"),
];

fn enabled(cfg: &Config, name: &str) -> bool {
    matches!(name, "help" | "reboot" | "shutdown")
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

fn execute(out: &mut Console, cfg: &Config, m: &Machine, line: &str) {
    let (cmd, args) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
    if cmd.is_empty() {
        return;
    }
    if !enabled(cfg, cmd) {
        let _ = writeln!(out, "Unknown command: {cmd}. Type help.");
        return;
    }
    let _ = match cmd {
        "help" => HELP
            .iter()
            .filter(|(n, _)| enabled(cfg, n))
            .try_for_each(|(n, d)| writeln!(out, "  {n:<10}{d}")),
        "about" => writeln!(
            out,
            "{} - built with OSKit. Kernel {} ({}), {} mode.",
            cfg.str("title", "My OS"),
            env!("CARGO_PKG_VERSION"),
            if cfg!(target_arch = "x86_64") { "x86_64" } else { "ARM64" },
            if out.standalone { "standalone" } else { "compatible" },
        ),
        "clear" => {
            out.clear();
            Ok(())
        }
        "echo" => writeln!(out, "{args}"),
        "calc" => match calc(args) {
            Some(v) => writeln!(out, "{v}"),
            None => writeln!(out, "Usage: calc <number> <+ - * / %> <number>"),
        },
        "time" => match runtime::get_time() {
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

pub fn run(out: &mut Console, cfg: &Config, m: &Machine) -> ! {
    let _ = writeln!(out, "{}\n", cfg.str("welcome", "Welcome! Type help."));
    for line in cfg.str("autorun", "").split(';') {
        execute(out, cfg, m, line);
    }
    let prompt = cfg.str("prompt", "> ");
    let mut buf = [0u8; 128];
    loop {
        let _ = out.write_str(prompt);
        let mut len = 0;
        loop {
            match out.read_key() {
                '\n' => break,
                '\x08' if len > 0 => {
                    len -= 1;
                    out.put('\x08');
                }
                c if (' '..='~').contains(&c) && len < buf.len() => {
                    buf[len] = c as u8;
                    len += 1;
                    out.put(c);
                }
                _ => {}
            }
        }
        out.put('\n');
        execute(out, cfg, m, core::str::from_utf8(&buf[..len]).unwrap_or(""));
    }
}
