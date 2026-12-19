//! OSKit Script: a tiny language for custom commands.
//!
//! The builder compiles the text into compact bytecode; the OSKit kernel runs the
//! bytecode without needing a heap, so it works in every mode. `simulate` runs the
//! same bytecode on the host so scripts can be tried (and tested) before building.
//!
//! ```text
//! let total = 0
//! for i in 1..6 { total += i }
//! print "Sum of 1 to 5 is", total
//! if arg(1) > 3 { run "sysinfo" } else { print "small" }
//! ```
use std::collections::HashMap;

pub const MAX_BYTECODE: usize = 4000;
pub const MAX_STEPS: u32 = 2_000_000;
const MAX_VARS: usize = 32;

pub mod op {
    pub const HALT: u8 = 0;
    pub const PUSH: u8 = 1;
    pub const LOAD: u8 = 2;
    pub const STORE: u8 = 3;
    pub const ADD: u8 = 4;
    pub const SUB: u8 = 5;
    pub const MUL: u8 = 6;
    pub const DIV: u8 = 7;
    pub const MOD: u8 = 8;
    pub const NEG: u8 = 9;
    pub const EQ: u8 = 10;
    pub const NE: u8 = 11;
    pub const LT: u8 = 12;
    pub const LE: u8 = 13;
    pub const GT: u8 = 14;
    pub const GE: u8 = 15;
    pub const AND: u8 = 16;
    pub const OR: u8 = 17;
    pub const NOT: u8 = 18;
    pub const JMP: u8 = 19;
    pub const JZ: u8 = 20;
    pub const PRINTS: u8 = 21;
    pub const PRINTN: u8 = 22;
    pub const SPACE: u8 = 23;
    pub const NEWLINE: u8 = 24;
    pub const RUN: u8 = 25;
    pub const COLOR: u8 = 26;
    pub const CLEAR: u8 = 27;
    pub const WAIT: u8 = 28;
    pub const ASK: u8 = 29;
    pub const ARG: u8 = 30;
    pub const MEM: u8 = 31;
    pub const NOW: u8 = 32;
    pub const RAND: u8 = 33;
    pub const PRINTARGS: u8 = 34;
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(i64),
    Str(String),
    Ident(String),
    Sym(&'static str),
    Eol,
}

fn lex(src: &str) -> Result<Vec<(Tok, usize)>, String> {
    const SYMS: [&str; 24] = ["==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "..", "+", "-", "*", "/", "%", "<", ">", "=", "(", ")", "{", "}", ",", "!", ";"];
    let mut out = Vec::new();
    for (n, line) in src.replace("\r\n", "\n").replace('\r', "\n").lines().enumerate() {
        let line_no = n + 1;
        let c: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < c.len() {
            let ch = c[i];
            if ch.is_whitespace() {
                i += 1;
            } else if ch == '#' || (ch == '/' && c.get(i + 1) == Some(&'/')) {
                break;
            } else if ch.is_ascii_digit() {
                let start = i;
                while i < c.len() && c[i].is_ascii_digit() {
                    i += 1;
                }
                let t: String = c[start..i].iter().collect();
                out.push((Tok::Num(t.parse().map_err(|_| format!("Line {line_no}: the number {t} is too big."))?), line_no));
            } else if ch == '"' {
                i += 1;
                let mut s = String::new();
                loop {
                    match c.get(i) {
                        None => return Err(format!("Line {line_no}: a text in quotes is missing its closing \".")),
                        Some('"') => {
                            i += 1;
                            break;
                        }
                        Some('\\') => {
                            match c.get(i + 1) {
                                Some('n') => s.push('\n'),
                                Some('"') => s.push('"'),
                                Some('\\') => s.push('\\'),
                                _ => return Err(format!("Line {line_no}: after \\ use n, \" or \\.")),
                            }
                            i += 2;
                        }
                        Some(&x) => {
                            s.push(x);
                            i += 1;
                        }
                    }
                }
                if !s.chars().all(|x| x == '\n' || (' '..='~').contains(&x)) {
                    return Err(format!("Line {line_no}: texts may only use plain keyboard characters."));
                }
                out.push((Tok::Str(s), line_no));
            } else if ch.is_ascii_alphabetic() || ch == '_' {
                let start = i;
                while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                    i += 1;
                }
                out.push((Tok::Ident(c[start..i].iter().collect()), line_no));
            } else {
                let rest: String = c[i..c.len().min(i + 2)].iter().collect();
                match SYMS.iter().find(|s| rest.starts_with(**s)) {
                    Some(s) => {
                        i += s.len();
                        out.push((if *s == ";" { Tok::Eol } else { Tok::Sym(s) }, line_no));
                    }
                    None => return Err(format!("Line {line_no}: the character {ch} is not understood.")),
                }
            }
        }
        out.push((Tok::Eol, line_no));
    }
    Ok(out)
}

struct Compiler {
    toks: Vec<(Tok, usize)>,
    pos: usize,
    code: Vec<u8>,
    strings: Vec<String>,
    vars: HashMap<String, u8>,
    /// (break patches, continue target) for each open loop.
    loops: Vec<(Vec<usize>, usize)>,
    depth: usize,
}

type Res<T> = Result<T, String>;

impl Compiler {
    fn line(&self) -> usize {
        self.toks.get(self.pos).or(self.toks.last()).map_or(1, |t| t.1)
    }
    fn err<T>(&self, msg: &str) -> Res<T> {
        Err(format!("Line {}: {msg}", self.line()))
    }
    fn peek(&self) -> &Tok {
        self.toks.get(self.pos).map_or(&Tok::Eol, |t| &t.0)
    }
    fn next(&mut self) -> Tok {
        let t = self.peek().clone();
        self.pos += 1;
        t
    }
    fn sym(&mut self, s: &str) -> bool {
        if matches!(self.peek(), Tok::Sym(x) if *x == s) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, s: &str) -> Res<()> {
        if self.sym(s) { Ok(()) } else { self.err(&format!("expected {s}.")) }
    }
    fn skip_eols(&mut self) {
        while self.peek() == &Tok::Eol && self.pos < self.toks.len() {
            self.pos += 1;
        }
    }
    fn emit(&mut self, b: u8) {
        self.code.push(b);
    }
    fn jump(&mut self, op: u8) -> usize {
        self.emit(op);
        self.emit(0);
        self.emit(0);
        self.code.len() - 2
    }
    fn patch(&mut self, at: usize, to: usize) {
        self.code[at] = to as u8;
        self.code[at + 1] = (to >> 8) as u8;
    }
    fn jump_to(&mut self, op: u8, to: usize) {
        self.emit(op);
        self.emit(to as u8);
        self.emit((to >> 8) as u8);
    }
    fn string(&mut self, s: &str) -> Res<u8> {
        if let Some(i) = self.strings.iter().position(|x| x == s) {
            return Ok(i as u8);
        }
        if self.strings.len() >= 64 || s.len() > 200 {
            return self.err("too many or too long texts (up to 64 texts of 200 characters).");
        }
        self.strings.push(s.to_string());
        Ok((self.strings.len() - 1) as u8)
    }
    fn var(&mut self, name: &str, create: bool) -> Res<u8> {
        if let Some(v) = self.vars.get(name) {
            return Ok(*v);
        }
        if !create {
            return self.err(&format!("{name} has no value yet. Start with: let {name} = 0"));
        }
        if self.vars.len() >= MAX_VARS {
            return self.err("too many variables (up to 32).");
        }
        let id = self.vars.len() as u8;
        self.vars.insert(name.to_string(), id);
        Ok(id)
    }

    fn program(&mut self) -> Res<()> {
        self.skip_eols();
        while self.pos < self.toks.len() {
            self.statement()?;
            self.skip_eols();
        }
        Ok(())
    }

    fn block(&mut self) -> Res<()> {
        self.expect("{")?;
        self.depth += 1;
        if self.depth > 8 {
            return self.err("blocks are nested too deeply (up to 8).");
        }
        self.skip_eols();
        while !matches!(self.peek(), Tok::Sym("}")) {
            if self.pos >= self.toks.len() {
                return self.err("a { is missing its closing }.");
            }
            self.statement()?;
            self.skip_eols();
        }
        self.pos += 1;
        self.depth -= 1;
        Ok(())
    }

    fn end_of_statement(&mut self) -> Res<()> {
        match self.peek() {
            Tok::Eol | Tok::Sym("}") => Ok(()),
            _ => self.err("only one statement fits on a line (or separate them with ;)."),
        }
    }

    fn statement(&mut self) -> Res<()> {
        let Tok::Ident(word) = self.next() else {
            self.pos -= 1;
            return self.err("a statement should start with a word such as print, let, if, while or for.");
        };
        match word.as_str() {
            "let" => {
                let Tok::Ident(name) = self.next() else { return self.err("write a name after let, for example: let total = 0") };
                self.expect("=")?;
                self.expr()?;
                let v = self.var(&name, true)?;
                self.emit(op::STORE);
                self.emit(v);
            }
            "print" | "write" => {
                if !matches!(self.peek(), Tok::Eol | Tok::Sym("}")) {
                    loop {
                        match self.peek().clone() {
                            Tok::Str(s) => {
                                self.pos += 1;
                                let i = self.string(&s)?;
                                self.emit(op::PRINTS);
                                self.emit(i);
                            }
                            Tok::Ident(id) if id == "args" => {
                                self.pos += 1;
                                self.emit(op::PRINTARGS);
                            }
                            _ => {
                                self.expr()?;
                                self.emit(op::PRINTN);
                            }
                        }
                        if self.sym(",") {
                            self.emit(op::SPACE);
                        } else {
                            break;
                        }
                    }
                }
                if word == "print" {
                    self.emit(op::NEWLINE);
                }
            }
            "if" => {
                self.expr()?;
                let else_at = self.jump(op::JZ);
                self.block()?;
                let mut end_patches = Vec::new();
                let mut pending = else_at;
                loop {
                    // `else` may sit on the next line.
                    let save = self.pos;
                    self.skip_eols();
                    if matches!(self.peek(), Tok::Ident(w) if w == "else") {
                        self.pos += 1;
                        end_patches.push(self.jump(op::JMP));
                        let here = self.code.len();
                        self.patch(pending, here);
                        if matches!(self.peek(), Tok::Ident(w) if w == "if") {
                            self.pos += 1;
                            self.expr()?;
                            pending = self.jump(op::JZ);
                            self.block()?;
                            continue;
                        }
                        self.block()?;
                        pending = usize::MAX;
                    } else {
                        self.pos = save;
                    }
                    break;
                }
                let end = self.code.len();
                if pending != usize::MAX {
                    self.patch(pending, end);
                }
                for p in end_patches {
                    self.patch(p, end);
                }
            }
            "while" => {
                let top = self.code.len();
                self.expr()?;
                let out = self.jump(op::JZ);
                self.loops.push((Vec::new(), top));
                self.block()?;
                self.jump_to(op::JMP, top);
                let end = self.code.len();
                self.patch(out, end);
                for p in self.loops.pop().map(|l| l.0).unwrap_or_default() {
                    self.patch(p, end);
                }
            }
            "for" => {
                let Tok::Ident(name) = self.next() else { return self.err("write a name after for, for example: for i in 1..10") };
                if !matches!(self.next(), Tok::Ident(w) if w == "in") {
                    self.pos -= 1;
                    return self.err("write in after the name, for example: for i in 1..10");
                }
                let v = self.var(&name, true)?;
                self.expr()?;
                self.emit(op::STORE);
                self.emit(v);
                self.expect("..")?;
                // The end value lives in a hidden variable.
                let hidden = self.var(&format!(" end{}", self.vars.len()), true)?;
                self.expr()?;
                self.emit(op::STORE);
                self.emit(hidden);
                let top = self.code.len();
                self.emit(op::LOAD);
                self.emit(v);
                self.emit(op::LOAD);
                self.emit(hidden);
                self.emit(op::LT);
                let out = self.jump(op::JZ);
                // `continue` must still add 1, so it jumps to a stub placed after the body.
                self.loops.push((Vec::new(), usize::MAX));
                let loop_index = self.loops.len() - 1;
                let body_start = self.code.len();
                self.block()?;
                let step = self.code.len();
                for at in self.cont_patches(body_start, step) {
                    self.patch(at, step);
                }
                self.emit(op::LOAD);
                self.emit(v);
                self.emit(op::PUSH);
                self.code.extend_from_slice(&1i32.to_le_bytes());
                self.emit(op::ADD);
                self.emit(op::STORE);
                self.emit(v);
                self.jump_to(op::JMP, top);
                let end = self.code.len();
                self.patch(out, end);
                let (breaks, _) = self.loops.remove(loop_index);
                for p in breaks {
                    self.patch(p, end);
                }
            }
            "break" => {
                if self.loops.is_empty() {
                    return self.err("break only works inside while or for.");
                }
                let at = self.jump(op::JMP);
                if let Some(l) = self.loops.last_mut() {
                    l.0.push(at);
                }
            }
            "continue" => {
                let Some(target) = self.loops.last().map(|l| l.1) else { return self.err("continue only works inside while or for.") };
                if target == usize::MAX {
                    // Inside `for`: jump to the increment (patched later through a marker).
                    let at = self.jump(op::JMP);
                    self.code[at - 1] = op::JMP;
                    self.code[at] = 0xff;
                    self.code[at + 1] = 0xff;
                } else {
                    self.jump_to(op::JMP, target);
                }
            }
            "stop" => self.emit(op::HALT),
            "clear" => self.emit(op::CLEAR),
            "wait" => {
                self.expr()?;
                self.emit(op::WAIT);
            }
            "run" | "color" => {
                let Tok::Str(s) = self.next() else {
                    self.pos -= 1;
                    return self.err(&format!("{word} needs a text in quotes, for example: {word} \"{}\"", if word == "run" { "sysinfo" } else { "00ff00" }));
                };
                if word == "color" && !(s.len() == 6 && s.chars().all(|c| c.is_ascii_hexdigit())) {
                    return self.err("a colour looks like 00ff00 (six digits 0-9 and a-f).");
                }
                let i = self.string(&s)?;
                self.emit(if word == "run" { op::RUN } else { op::COLOR });
                self.emit(i);
            }
            name => {
                // name = expr, name += expr, name -= expr
                let v = self.var(name, false)?;
                if self.sym("=") {
                    self.expr()?;
                } else if self.sym("+=") || matches!(self.peek(), Tok::Sym("-=")) {
                    let minus = !matches!(self.toks[self.pos - 1].0, Tok::Sym("+="));
                    if minus {
                        self.pos += 1;
                    }
                    self.emit(op::LOAD);
                    self.emit(v);
                    self.expr()?;
                    self.emit(if minus { op::SUB } else { op::ADD });
                } else {
                    return self.err(&format!("{name} should be followed by =, += or -=."));
                }
                self.emit(op::STORE);
                self.emit(v);
            }
        }
        self.end_of_statement()
    }

    /// Positions of `continue` jumps (marked 0xffff) inside a for-body.
    fn cont_patches(&self, from: usize, to: usize) -> Vec<usize> {
        let mut found = Vec::new();
        let mut i = from;
        while i < to {
            let o = self.code[i];
            let len = match o {
                op::PUSH => 5,
                op::LOAD | op::STORE | op::PRINTS | op::RUN | op::COLOR | op::ARG => 2,
                op::JMP | op::JZ => 3,
                _ => 1,
            };
            if o == op::JMP && self.code[i + 1] == 0xff && self.code[i + 2] == 0xff {
                found.push(i + 1);
            }
            i += len;
        }
        found
    }

    fn expr(&mut self) -> Res<()> {
        self.binary(0)
    }

    fn binary(&mut self, level: usize) -> Res<()> {
        const LEVELS: [&[(&str, u8)]; 5] = [
            &[("||", op::OR)],
            &[("&&", op::AND)],
            &[("==", op::EQ), ("!=", op::NE), ("<=", op::LE), (">=", op::GE), ("<", op::LT), (">", op::GT)],
            &[("+", op::ADD), ("-", op::SUB)],
            &[("*", op::MUL), ("/", op::DIV), ("%", op::MOD)],
        ];
        if level == LEVELS.len() {
            return self.unary();
        }
        self.binary(level + 1)?;
        loop {
            let Tok::Sym(s) = self.peek().clone() else { break };
            let Some(&(_, o)) = LEVELS[level].iter().find(|(x, _)| *x == s) else { break };
            self.pos += 1;
            self.binary(level + 1)?;
            self.emit(o);
        }
        Ok(())
    }

    fn unary(&mut self) -> Res<()> {
        if self.sym("-") {
            self.unary()?;
            self.emit(op::NEG);
        } else if self.sym("!") {
            self.unary()?;
            self.emit(op::NOT);
        } else {
            self.primary()?;
        }
        Ok(())
    }

    fn primary(&mut self) -> Res<()> {
        match self.next() {
            Tok::Num(n) => {
                if n > i32::MAX as i64 {
                    return self.err("numbers can be at most 2147483647 (use arithmetic for bigger ones).");
                }
                self.emit(op::PUSH);
                self.code.extend_from_slice(&(n as i32).to_le_bytes());
            }
            Tok::Sym("(") => {
                self.expr()?;
                self.expect(")")?;
            }
            Tok::Str(_) => {
                self.pos -= 1;
                return self.err("a text can only be used with print, write, run, color and ask(...).");
            }
            Tok::Ident(w) if matches!(w.as_str(), "true" | "false") => {
                self.emit(op::PUSH);
                self.code.extend_from_slice(&i32::from(w == "true").to_le_bytes());
            }
            Tok::Ident(w) if matches!(self.peek(), Tok::Sym("(")) && ["arg", "ask", "mem", "now", "rand"].contains(&w.as_str()) => {
                self.pos += 1;
                match w.as_str() {
                    "arg" => {
                        let Tok::Num(n) = self.next() else { self.pos -= 1; return self.err("arg(n) needs a number from 0 to 9. arg(0) is how many were typed.") };
                        if n > 9 {
                            return self.err("arg(n) needs a number from 0 to 9.");
                        }
                        self.emit(op::ARG);
                        self.emit(n as u8);
                    }
                    "ask" => {
                        let Tok::Str(s) = self.next() else { self.pos -= 1; return self.err("ask(\"question\") needs the question in quotes.") };
                        let i = self.string(&s)?;
                        self.emit(op::ASK);
                        self.emit(i);
                    }
                    "rand" => {
                        self.expr()?;
                        self.emit(op::RAND);
                    }
                    "mem" => self.emit(op::MEM),
                    _ => self.emit(op::NOW),
                }
                self.expect(")")?;
            }
            Tok::Ident(w) => {
                let v = self.var(&w, false)?;
                self.emit(op::LOAD);
                self.emit(v);
            }
            _ => {
                self.pos -= 1;
                return self.err("a value was expected here (a number, a name or something in brackets).");
            }
        }
        Ok(())
    }
}

/// Turns script text into bytecode, or explains in plain words what is wrong.
pub fn compile(source: &str) -> Result<Vec<u8>, String> {
    if source.len() > 20_000 {
        return Err("The code is too long (at most 20000 characters).".into());
    }
    let toks = lex(source)?;
    let mut c = Compiler { toks, pos: 0, code: Vec::new(), strings: Vec::new(), vars: HashMap::new(), loops: Vec::new(), depth: 0 };
    c.program()?;
    c.emit(op::HALT);
    let mut out = vec![c.strings.len() as u8];
    for s in &c.strings {
        out.push(s.len() as u8);
        out.extend_from_slice(s.as_bytes());
    }
    out.extend_from_slice(&c.code);
    if out.len() > MAX_BYTECODE {
        return Err(format!("The code is too big once compiled ({} of {} bytes). Make it shorter.", out.len(), MAX_BYTECODE));
    }
    Ok(out)
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Runs bytecode on the host. `answers` are the numbers `ask(...)` receives.
/// Mirrors the kernel's interpreter (`boot/src/script.rs`).
pub fn simulate(bytes: &[u8], args: &[&str], answers: &[i64]) -> Result<String, String> {
    let n = *bytes.first().ok_or("Empty program.")? as usize;
    let mut strings = Vec::new();
    let mut p = 1;
    for _ in 0..n {
        let len = bytes[p] as usize;
        strings.push(String::from_utf8_lossy(&bytes[p + 1..p + 1 + len]).into_owned());
        p += 1 + len;
    }
    let code = &bytes[p..];
    let (mut pc, mut out, mut stack, mut vars) = (0usize, String::new(), Vec::<i64>::new(), [0i64; MAX_VARS]);
    let (mut steps, mut asked, mut seed) = (0u32, 0usize, 0x2545_f491_u64);
    let u16at = |pc: usize| code[pc] as usize | (code[pc + 1] as usize) << 8;
    macro_rules! pop {
        () => {
            stack.pop().ok_or("The program ran out of values.")?
        };
    }
    loop {
        steps += 1;
        if steps > MAX_STEPS {
            return Err("The program ran for too long and was stopped.".into());
        }
        let o = *code.get(pc).ok_or("The program ran past its end.")?;
        pc += 1;
        match o {
            op::HALT => return Ok(out),
            op::PUSH => {
                stack.push(i32::from_le_bytes([code[pc], code[pc + 1], code[pc + 2], code[pc + 3]]) as i64);
                pc += 4;
            }
            op::LOAD => {
                stack.push(vars[code[pc] as usize % MAX_VARS]);
                pc += 1;
            }
            op::STORE => {
                let v = pop!();
                vars[code[pc] as usize % MAX_VARS] = v;
                pc += 1;
            }
            op::ADD | op::SUB | op::MUL | op::DIV | op::MOD | op::EQ | op::NE | op::LT | op::LE | op::GT | op::GE | op::AND | op::OR => {
                let (b, a) = (pop!(), pop!());
                stack.push(match o {
                    op::ADD => a.wrapping_add(b),
                    op::SUB => a.wrapping_sub(b),
                    op::MUL => a.wrapping_mul(b),
                    op::DIV | op::MOD if b == 0 => return Err("Division by zero.".into()),
                    op::DIV => a.wrapping_div(b),
                    op::MOD => a.wrapping_rem(b),
                    op::EQ => i64::from(a == b),
                    op::NE => i64::from(a != b),
                    op::LT => i64::from(a < b),
                    op::LE => i64::from(a <= b),
                    op::GT => i64::from(a > b),
                    op::GE => i64::from(a >= b),
                    op::AND => i64::from(a != 0 && b != 0),
                    _ => i64::from(a != 0 || b != 0),
                });
            }
            op::NEG => {
                let a = pop!();
                stack.push(a.wrapping_neg());
            }
            op::NOT => {
                let a = pop!();
                stack.push(i64::from(a == 0));
            }
            op::JMP => pc = u16at(pc),
            op::JZ => {
                let c = pop!();
                pc = if c == 0 { u16at(pc) } else { pc + 2 };
            }
            op::PRINTS => {
                out.push_str(&strings[code[pc] as usize]);
                pc += 1;
            }
            op::PRINTN => {
                let v = pop!();
                out.push_str(&v.to_string());
            }
            op::SPACE => out.push(' '),
            op::NEWLINE => out.push('\n'),
            op::RUN => {
                out.push_str(&format!("[runs: {}]\n", strings[code[pc] as usize]));
                pc += 1;
            }
            op::COLOR => pc += 1,
            op::CLEAR => out.push_str("[clear]\n"),
            op::WAIT => {
                pop!();
            }
            op::ASK => {
                out.push_str(&strings[code[pc] as usize]);
                stack.push(answers.get(asked).copied().unwrap_or(0));
                asked += 1;
                pc += 1;
            }
            op::ARG => {
                let i = code[pc] as usize;
                pc += 1;
                stack.push(if i == 0 { args.len() as i64 } else { args.get(i - 1).and_then(|a| a.parse().ok()).unwrap_or(0) });
            }
            op::MEM => stack.push(1024),
            op::NOW => stack.push(12 * 3600),
            op::RAND => {
                let n = pop!();
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                stack.push(if n <= 0 { 0 } else { (seed % n as u64) as i64 });
            }
            op::PRINTARGS => out.push_str(&args.join(" ")),
            _ => return Err("The program is damaged.".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &str) -> String {
        simulate(&compile(src).unwrap(), &["4", "x"], &[7]).unwrap()
    }

    #[test]
    fn arithmetic_loops_and_conditions() {
        assert_eq!(run("print 6 * 7"), "42\n");
        assert_eq!(run("let t = 0\nfor i in 1..6 { t += i }\nprint \"sum\", t"), "sum 15\n");
        assert_eq!(run("let n = 3\nwhile n > 0 { write n\n n -= 1 }\nprint"), "321\n");
        assert_eq!(run("if arg(1) > 3 { print \"big\" } else { print \"small\" }"), "big\n");
        assert_eq!(run("let x = 5\nif x == 1 { print 1 } else if x == 5 { print 5 } else { print 9 }"), "5\n");
        assert_eq!(run("let x = 9\nif x == 1 { print 1 }\nelse { print 9 }"), "9\n");
        assert_eq!(run("print arg(0), args"), "2 4 x\n");
        assert_eq!(run("let a = ask(\"n? \")\nprint a * 2"), "n? 14\n");
    }

    #[test]
    fn break_and_continue() {
        assert_eq!(run("for i in 0..10 {\n if i == 3 { break }\n write i\n}\nprint"), "012\n");
        assert_eq!(run("for i in 0..5 {\n if i % 2 == 0 { continue }\n write i\n}\nprint"), "13\n");
        assert_eq!(run("let i = 0\nwhile true {\n i += 1\n if i < 3 { continue }\n write i\n if i >= 5 { break }\n}\nprint"), "345\n");
    }

    #[test]
    fn errors_are_plain_and_have_line_numbers() {
        for (src, line) in [("print \"open", "Line 1"), ("let a = 1\nprint b", "Line 2"), ("if 1 { print 1", "closing }"), ("run sysinfo", "text in quotes"), ("color \"zz\"", "colour"), ("x = 1", "no value yet"), ("let a = \"hi\"", "text can only")] {
            let e = compile(src).unwrap_err();
            assert!(e.contains(line), "{src:?} -> {e}");
        }
    }

    #[test]
    fn runaway_and_division_are_stopped() {
        assert!(simulate(&compile("while true { }").unwrap(), &[], &[]).unwrap_err().contains("too long"));
        assert!(simulate(&compile("print 1 / 0").unwrap(), &[], &[]).unwrap_err().contains("zero"));
    }

    #[test]
    fn size_limit() {
        let big = "print \"a\"\n".repeat(2000);
        assert!(compile(&big).is_err());
    }
}
