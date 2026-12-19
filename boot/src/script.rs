//! Runs OSKit Script bytecode (hex text in the config) without a heap.
//! Keep in step with `core/src/script.rs`, which defines the format.
use crate::{config::Config, console::Console, security, shell::{self, Machine}};
use core::fmt::Write;
use uefi::runtime;

const MAX_STEPS: u32 = 2_000_000;
static mut DEPTH: u8 = 0;

fn nib(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => 0,
    }
}

struct Prog(&'static [u8]);

impl Prog {
    fn b(&self, i: usize) -> u8 {
        if i * 2 + 1 < self.0.len() { nib(self.0[i * 2]) << 4 | nib(self.0[i * 2 + 1]) } else { 0 }
    }
    fn u16(&self, i: usize) -> usize {
        self.b(i) as usize | (self.b(i + 1) as usize) << 8
    }
}

fn seconds_today() -> i64 {
    runtime::get_time().map_or(0, |t| i64::from(t.hour()) * 3600 + i64::from(t.minute()) * 60 + i64::from(t.second()))
}

pub fn run(out: &mut Console, cfg: &Config, m: &Machine, code: &'static str, args: &str) {
    // SAFETY: single-threaded; the counter only limits scripts that run each other.
    let depth = unsafe { DEPTH };
    if depth >= 4 {
        let _ = writeln!(out, "Script error: scripts run each other too deeply.");
        return;
    }
    unsafe { DEPTH = depth + 1 };
    if let Err(e) = execute(out, cfg, m, Prog(code.as_bytes()), args) {
        let _ = writeln!(out, "\nScript error: {e}");
    }
    unsafe { DEPTH = depth };
}

fn execute(out: &mut Console, cfg: &Config, m: &Machine, p: Prog, args: &str) -> Result<(), &'static str> {
    let n = p.b(0) as usize;
    let mut off = [0usize; 64];
    let mut pos = 1;
    for slot in off.iter_mut().take(n.min(64)) {
        *slot = pos;
        pos += 1 + p.b(pos) as usize;
    }
    let code = pos;
    let text = |i: usize, buf: &mut [u8; 200]| -> usize {
        let at = off[i.min(63)];
        let len = (p.b(at) as usize).min(200);
        for k in 0..len {
            buf[k] = p.b(at + 1 + k);
        }
        len
    };
    let (mut pc, mut sp, mut steps, mut asked) = (0usize, 0usize, 0u32, 0u32);
    let mut stack = [0i64; 32];
    let mut vars = [0i64; 32];
    let mut seed = (seconds_today() as u64).wrapping_mul(2_654_435_761).wrapping_add(0x2545_f491) | 1;
    macro_rules! push {
        ($v:expr) => {{
            if sp >= stack.len() {
                return Err("the program needs too many values at once.");
            }
            stack[sp] = $v;
            sp += 1;
        }};
    }
    macro_rules! pop {
        () => {{
            if sp == 0 {
                return Err("the program ran out of values.");
            }
            sp -= 1;
            stack[sp]
        }};
    }
    loop {
        steps += 1;
        if steps > MAX_STEPS {
            return Err("it ran for too long and was stopped.");
        }
        if steps % 4096 == 0 && out.poll_key() == Some('\x03') {
            return Err("stopped with Ctrl+C.");
        }
        let o = p.b(code + pc);
        pc += 1;
        let at = code + pc;
        match o {
            0 => return Ok(()),
            1 => {
                let v = i32::from_le_bytes([p.b(at), p.b(at + 1), p.b(at + 2), p.b(at + 3)]);
                push!(i64::from(v));
                pc += 4;
            }
            2 => {
                push!(vars[p.b(at) as usize % 32]);
                pc += 1;
            }
            3 => {
                vars[p.b(at) as usize % 32] = pop!();
                pc += 1;
            }
            4..=8 | 10..=17 => {
                let (b, a) = (pop!(), pop!());
                push!(match o {
                    4 => a.wrapping_add(b),
                    5 => a.wrapping_sub(b),
                    6 => a.wrapping_mul(b),
                    7 | 8 if b == 0 => return Err("division by zero."),
                    7 => a.wrapping_div(b),
                    8 => a.wrapping_rem(b),
                    10 => i64::from(a == b),
                    11 => i64::from(a != b),
                    12 => i64::from(a < b),
                    13 => i64::from(a <= b),
                    14 => i64::from(a > b),
                    15 => i64::from(a >= b),
                    16 => i64::from(a != 0 && b != 0),
                    _ => i64::from(a != 0 || b != 0),
                });
            }
            9 => {
                let a = pop!();
                push!(a.wrapping_neg());
            }
            18 => {
                let a = pop!();
                push!(i64::from(a == 0));
            }
            19 => pc = p.u16(at),
            20 => {
                let c = pop!();
                pc = if c == 0 { p.u16(at) } else { pc + 2 };
            }
            21 => {
                let mut buf = [0u8; 200];
                let len = text(p.b(at) as usize, &mut buf);
                out.write_str(core::str::from_utf8(&buf[..len]).unwrap_or("?")).map_err(|_| "output failed.")?;
                pc += 1;
            }
            22 => {
                let v = pop!();
                let _ = write!(out, "{v}");
            }
            23 => out.put(' '),
            24 => out.put('\n'),
            25 => {
                let mut buf = [0u8; 200];
                let len = text(p.b(at) as usize, &mut buf);
                pc += 1;
                shell::execute(out, cfg, m, core::str::from_utf8(&buf[..len]).unwrap_or(""));
            }
            26 => {
                let mut buf = [0u8; 200];
                let len = text(p.b(at) as usize, &mut buf);
                pc += 1;
                if let (Some(s), Ok(c)) = (out.screen.as_mut(), u32::from_str_radix(core::str::from_utf8(&buf[..len]).unwrap_or(""), 16)) {
                    s.fg = c;
                }
            }
            27 => out.clear(),
            28 => {
                let s = pop!();
                security::wait(s.clamp(0, 3600) as u64);
            }
            29 => {
                let mut buf = [0u8; 200];
                let len = text(p.b(at) as usize, &mut buf);
                pc += 1;
                let _ = out.write_str(core::str::from_utf8(&buf[..len]).unwrap_or(""));
                let mut line = [0u8; 128];
                let n = shell::read_line(out, None, "", &mut line);
                out.put('\n');
                asked += 1;
                push!(core::str::from_utf8(&line[..n]).ok().and_then(|t| t.trim().parse::<i64>().ok()).unwrap_or(0));
            }
            30 => {
                let i = p.b(at) as usize;
                pc += 1;
                push!(if i == 0 { args.split_whitespace().count() as i64 } else { args.split_whitespace().nth(i - 1).and_then(|a| a.parse().ok()).unwrap_or(0) });
            }
            31 => push!(m.usable_mib as i64),
            32 => push!(seconds_today()),
            33 => {
                let n = pop!();
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                push!(if n <= 0 { 0 } else { (seed % n as u64) as i64 });
            }
            34 => {
                let _ = out.write_str(args);
            }
            _ => return Err("the program is damaged."),
        }
        let _ = asked;
    }
}
