//! The OSKit language (OSL): write a program once, get C, C++, Rust, Go or Zig.
//!
//! OSL is small on purpose. Every feature behaves the same in every target
//! language, so the programs you write run the same wherever they end up:
//! on a Linux system built by OSKit, or as the boot program of your own kernel.
//!
//! The full reference is in `docs/LANGUAGE.md` and [`REFERENCE`].
use crate::recipe::Lang;
use std::collections::HashMap;
use std::fmt::Write as _;

/// A short reference shown in the app.
pub const REFERENCE: &str = r#"OSKit language (OSL) - one program, many languages

Values       int (64 bit, wraps around), bool (true false), text (letters; no changes in place)
Program      fn main() { ... }  is where it starts
Functions    fn add(a: int, b: int) -> int { return a + b }
Variables    let x = 5      x = x + 1      x += 2   (also -= *= /= %=)
Constants    const LIMIT = 10      (a number, text or true/false)
Decisions    if a < b { ... } else if a == b { ... } else { ... }
Loops        while x < 10 { ... }     for i in 0..5 { ... }  (0,1,2,3,4)
             break    continue    return value
Operators    + - * / %   == != < <= > >=   && || !   text + text joins text
Built in     print(a, b, ...)   shows values with spaces and a new line
             write(a, b, ...)   shows values without spaces or new line
             len(t)  str(n)  int(t)  substr(t, start, count)  contains(t, part)
             at(t, i)  chr(n)  input()  arg(i)  argc()  exit(code)
Comments     // to the end of the line
Names        a variable name can be used only once in a function (no hiding).
"#;

/// A program that uses most of the language.
pub const SAMPLE: &str = r#"// OSKit language: this one file becomes C, C++, Rust, Go or Zig.
const GREETING = "Hello from OSL"

fn fib(n: int) -> int {
    if n < 2 {
        return n
    }
    return fib(n - 1) + fib(n - 2)
}

fn describe(n: int) -> text {
    if n % 2 == 0 {
        return str(n) + " is even"
    } else {
        return str(n) + " is odd"
    }
}

fn main() {
    print(GREETING + "!")
    let total = 0
    for i in 1..11 {
        total += fib(i)
    }
    print("Sum of the first ten Fibonacci numbers:", total)
    print(describe(total), contains(describe(total), "odd"))
    let word = "kernel"
    let n = 0
    while n < len(word) {
        write(chr(at(word, n) - 32))
        n += 1
    }
    print()
    print(substr(word, 1, 3), int("42") * 2, 7 / 2, -7 % 3, true && !false)
}
"#;

/// The starter shown for your own boot program.
pub const SAMPLE_BOOT: &str = r#"// Your own boot program in the OSKit language.
// OSKit starts it after the boot screen, menu and password.
fn main() {
    print("Hello from my own kernel, written in OSL!")
    print()
    write("Type your name and press Enter: ")
    let name = input()
    print("Welcome,", name + "!")
    print("Press Enter to continue to the OSKit command line.")
    input()
}
"#;

/// Where the program will run (changes the helper code around it).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flavor {
    /// A normal program with an operating system underneath.
    Hosted,
    /// A UEFI application without any library.
    Uefi,
}

/// The languages OSL can be turned into.
pub const BACKENDS: [Lang; 5] = [Lang::C, Lang::Cpp, Lang::Rust, Lang::Go, Lang::Zig];

// ---------------------------------------------------------------- syntax

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ty {
    Int,
    Bool,
    Text,
    Void,
}

impl Ty {
    fn name(self) -> &'static str {
        match self {
            Ty::Int => "int",
            Ty::Bool => "bool",
            Ty::Text => "text",
            Ty::Void => "nothing",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Clone, Debug)]
enum Kind {
    Int(i64),
    Bool(bool),
    Text(String),
    Var(String),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

#[derive(Clone, Debug)]
struct Expr {
    kind: Kind,
    ty: Ty,
    line: usize,
}

#[derive(Clone, Debug)]
enum Stmt {
    Let(String, Expr),
    Assign(String, Expr),
    If(Vec<(Expr, Vec<Stmt>)>, Option<Vec<Stmt>>),
    While(Expr, Vec<Stmt>),
    For(String, Expr, Expr, Vec<Stmt>),
    Break,
    Continue,
    Return(Option<Expr>),
    Call(Expr),
}

#[derive(Clone, Debug)]
struct Func {
    name: String,
    params: Vec<(String, Ty)>,
    ret: Ty,
    body: Vec<Stmt>,
    line: usize,
}

/// A program that was read and checked.
#[derive(Clone, Debug)]
pub struct Program {
    funcs: Vec<Func>,
}

// ---------------------------------------------------------------- lexer

#[derive(Clone, PartialEq, Debug)]
enum Tok {
    Int(i64),
    Text(String),
    Ident(String),
    Sym(&'static str),
    End,
}

fn lex(src: &str) -> Result<Vec<(Tok, usize)>, String> {
    const SYMS: [&str; 30] = [
        "..", "->", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=", "/=", "%=", "+", "-", "*", "/", "%", "<", ">", "=", "!", "(", ")", "{", "}", ",", ":", ";", ".",
    ];
    let c: Vec<char> = src.chars().collect();
    let (mut i, mut line, mut out) = (0, 1, Vec::new());
    while i < c.len() {
        let ch = c[i];
        if ch == '\n' {
            line += 1;
            i += 1;
        } else if ch.is_whitespace() {
            i += 1;
        } else if ch == '/' && c.get(i + 1) == Some(&'/') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
        } else if ch.is_ascii_digit() {
            let s = i;
            while i < c.len() && c[i].is_ascii_digit() {
                i += 1;
            }
            let t: String = c[s..i].iter().collect();
            let v = t.parse::<i64>().map_err(|_| format!("Line {line}: the number {t} is too big (at most 9223372036854775807)."))?;
            out.push((Tok::Int(v), line));
        } else if ch.is_ascii_alphabetic() || ch == '_' {
            let s = i;
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            out.push((Tok::Ident(c[s..i].iter().collect()), line));
        } else if ch == '"' {
            i += 1;
            let mut t = String::new();
            loop {
                match c.get(i) {
                    None | Some('\n') => return Err(format!("Line {line}: a text starts with \" but never ends.")),
                    Some('"') => {
                        i += 1;
                        break;
                    }
                    Some('\\') => {
                        t.push(match c.get(i + 1) {
                            Some('n') => '\n',
                            Some('t') => '\t',
                            Some('r') => '\r',
                            Some('\\') => '\\',
                            Some('"') => '"',
                            Some('0') => '\0',
                            _ => return Err(format!("Line {line}: use \\n, \\t, \\r, \\0, \\\\ or \\\" after a backslash in a text.")),
                        });
                        i += 2;
                    }
                    Some(&x) if x.is_ascii() => {
                        t.push(x);
                        i += 1;
                    }
                    Some(_) => return Err(format!("Line {line}: texts can only contain English letters, numbers and symbols (no accents or emoji yet).")),
                }
            }
            out.push((Tok::Text(t), line));
        } else {
            let rest: String = c[i..(i + 2).min(c.len())].iter().collect();
            let sym = SYMS.iter().find(|s| rest.starts_with(**s)).ok_or_else(|| format!("Line {line}: the character {ch:?} is not part of the language."))?;
            i += sym.len();
            out.push((Tok::Sym(sym), line));
        }
    }
    out.push((Tok::End, line));
    Ok(out)
}

// ---------------------------------------------------------------- parser

struct Parser {
    t: Vec<(Tok, usize)>,
    p: usize,
    counter: usize,
}

fn describe(t: &Tok) -> String {
    match t {
        Tok::Int(v) => format!("the number {v}"),
        Tok::Text(_) => "a text".into(),
        Tok::Ident(s) => format!("\"{s}\""),
        Tok::Sym(s) => format!("\"{s}\""),
        Tok::End => "the end of the program".into(),
    }
}

const KEYWORDS: [&str; 21] = ["loop", "repeat", "unless", "until", "fn", "let", "const", "if", "else", "while", "for", "in", "break", "continue", "return", "true", "false", "int", "bool", "text", "main_"];

impl Parser {
    fn peek(&self) -> &Tok {
        &self.t[self.p].0
    }
    fn line(&self) -> usize {
        self.t[self.p].1
    }
    fn next(&mut self) -> Tok {
        let t = self.t[self.p].0.clone();
        if self.p + 1 < self.t.len() {
            self.p += 1;
        }
        t
    }
    fn is(&self, s: &str) -> bool {
        matches!(self.peek(), Tok::Sym(x) if *x == s)
    }
    fn is_kw(&self, s: &str) -> bool {
        matches!(self.peek(), Tok::Ident(x) if x == s)
    }
    fn eat(&mut self, s: &str) -> bool {
        let yes = self.is(s) || self.is_kw(s);
        if yes {
            self.next();
        }
        yes
    }
    fn expect(&mut self, s: &str) -> Result<(), String> {
        if self.eat(s) {
            Ok(())
        } else {
            Err(format!("Line {}: expected \"{s}\" but found {}.", self.line(), describe(self.peek())))
        }
    }
    fn ident(&mut self, what: &str) -> Result<String, String> {
        match self.peek().clone() {
            Tok::Ident(s) if !KEYWORDS.contains(&s.as_str()) => {
                self.next();
                Ok(s)
            }
            t => Err(format!("Line {}: expected {what} but found {}.", self.line(), describe(&t))),
        }
    }
    fn ty(&mut self) -> Result<Ty, String> {
        let line = self.line();
        match self.next() {
            Tok::Ident(s) if s == "int" => Ok(Ty::Int),
            Tok::Ident(s) if s == "bool" => Ok(Ty::Bool),
            Tok::Ident(s) if s == "text" => Ok(Ty::Text),
            t => Err(format!("Line {line}: expected int, bool or text but found {}.", describe(&t))),
        }
    }

    fn program(&mut self) -> Result<(Vec<Func>, Vec<(String, Expr)>), String> {
        let (mut funcs, mut consts) = (Vec::new(), Vec::new());
        while *self.peek() != Tok::End {
            let line = self.line();
            if self.eat("const") {
                let name = self.ident("a constant name")?;
                self.expect("=")?;
                let e = self.expr()?;
                self.eat(";");
                consts.push((name, e));
            } else if self.eat("fn") {
                let name = self.ident("a function name")?;
                self.expect("(")?;
                let mut params = Vec::new();
                while !self.is(")") {
                    let p = self.ident("a parameter name")?;
                    self.expect(":")?;
                    params.push((p, self.ty()?));
                    if !self.eat(",") {
                        break;
                    }
                }
                self.expect(")")?;
                let ret = if self.eat("->") { self.ty()? } else { Ty::Void };
                let body = self.block()?;
                funcs.push(Func { name, params, ret, body, line });
            } else {
                return Err(format!("Line {line}: expected \"fn\" or \"const\" but found {}. Code belongs inside a function.", describe(self.peek())));
            }
        }
        Ok((funcs, consts))
    }

    fn block(&mut self) -> Result<Vec<Stmt>, String> {
        self.expect("{")?;
        let mut v = Vec::new();
        while !self.is("}") {
            if *self.peek() == Tok::End {
                return Err(format!("Line {}: a \"{{\" is never closed with \"}}\".", self.line()));
            }
            v.push(self.stmt()?);
            while self.eat(";") {}
        }
        self.expect("}")?;
        Ok(v)
    }

    fn stmt(&mut self) -> Result<Stmt, String> {
        let line = self.line();
        if self.eat("let") {
            let name = self.ident("a variable name")?;
            self.expect("=")?;
            return Ok(Stmt::Let(name, self.expr()?));
        }
        if self.eat("if") {
            let mut arms = vec![(self.expr()?, self.block()?)];
            let mut els = None;
            while self.eat("else") {
                if self.eat("if") {
                    arms.push((self.expr()?, self.block()?));
                } else {
                    els = Some(self.block()?);
                    break;
                }
            }
            return Ok(Stmt::If(arms, els));
        }
        if self.eat("while") {
            return Ok(Stmt::While(self.expr()?, self.block()?));
        }
        // Friendly forms that become the basic statements, so every target language gets them.
        let truth = |b: bool| Expr { kind: Kind::Bool(b), ty: Ty::Bool, line };
        let not = |e: Expr| Expr { kind: Kind::Not(Box::new(e)), ty: Ty::Void, line };
        if self.eat("loop") {
            return Ok(Stmt::While(truth(true), self.block()?));
        }
        if self.eat("until") {
            let c = self.expr()?;
            return Ok(Stmt::While(not(c), self.block()?));
        }
        if self.eat("unless") {
            let c = self.expr()?;
            return Ok(Stmt::If(vec![(not(c), self.block()?)], None));
        }
        if self.eat("repeat") {
            self.counter += 1;
            let v = format!("repeat_{}", self.counter);
            let n = self.expr()?;
            let zero = Expr { kind: Kind::Int(0), ty: Ty::Int, line };
            return Ok(Stmt::For(v, zero, n, self.block()?));
        }
        if self.eat("for") {
            let v = self.ident("a loop variable name")?;
            self.expect("in")?;
            let a = self.expr()?;
            self.expect("..")?;
            let b = self.expr()?;
            return Ok(Stmt::For(v, a, b, self.block()?));
        }
        if self.eat("break") {
            return Ok(Stmt::Break);
        }
        if self.eat("continue") {
            return Ok(Stmt::Continue);
        }
        if self.eat("return") {
            // A value must start on the same line as "return".
            if self.is("}") || self.is(";") || self.line() != self.t[self.p - 1].1 {
                return Ok(Stmt::Return(None));
            }
            return Ok(Stmt::Return(Some(self.expr()?)));
        }
        let name = self.ident("a statement (let, if, unless, while, until, loop, repeat, for, return or a function call)")?;
        if self.is("(") {
            self.p -= 1;
            let e = self.expr()?;
            return Ok(Stmt::Call(e));
        }
        let op = match self.peek() {
            Tok::Sym("=") => None,
            Tok::Sym("+=") => Some(Op::Add),
            Tok::Sym("-=") => Some(Op::Sub),
            Tok::Sym("*=") => Some(Op::Mul),
            Tok::Sym("/=") => Some(Op::Div),
            Tok::Sym("%=") => Some(Op::Mod),
            t => return Err(format!("Line {line}: after \"{name}\" expected \"=\" or \"(\" but found {}.", describe(t))),
        };
        self.next();
        let rhs = self.expr()?;
        let value = match op {
            None => rhs,
            Some(op) => Expr { kind: Kind::Bin(op, Box::new(Expr { kind: Kind::Var(name.clone()), ty: Ty::Void, line }), Box::new(rhs)), ty: Ty::Void, line },
        };
        Ok(Stmt::Assign(name, value))
    }

    fn expr(&mut self) -> Result<Expr, String> {
        self.binary(0)
    }

    fn binary(&mut self, level: usize) -> Result<Expr, String> {
        const LEVELS: [&[(&str, Op)]; 6] = [
            &[("||", Op::Or)],
            &[("&&", Op::And)],
            &[("==", Op::Eq), ("!=", Op::Ne)],
            &[("<=", Op::Le), (">=", Op::Ge), ("<", Op::Lt), (">", Op::Gt)],
            &[("+", Op::Add), ("-", Op::Sub)],
            &[("*", Op::Mul), ("/", Op::Div), ("%", Op::Mod)],
        ];
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut left = self.binary(level + 1)?;
        'again: loop {
            for (s, op) in LEVELS[level] {
                if self.is(s) {
                    let line = self.line();
                    self.next();
                    let right = self.binary(level + 1)?;
                    left = Expr { kind: Kind::Bin(*op, Box::new(left), Box::new(right)), ty: Ty::Void, line };
                    continue 'again;
                }
            }
            return Ok(left);
        }
    }

    fn unary(&mut self) -> Result<Expr, String> {
        let line = self.line();
        if self.eat("-") {
            return Ok(Expr { kind: Kind::Neg(Box::new(self.unary()?)), ty: Ty::Void, line });
        }
        if self.eat("!") {
            return Ok(Expr { kind: Kind::Not(Box::new(self.unary()?)), ty: Ty::Void, line });
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Expr, String> {
        let line = self.line();
        let kind = match self.next() {
            Tok::Int(v) => Kind::Int(v),
            Tok::Text(s) => Kind::Text(s),
            Tok::Ident(s) if s == "true" => Kind::Bool(true),
            Tok::Ident(s) if s == "false" => Kind::Bool(false),
            Tok::Ident(s) if !KEYWORDS.contains(&s.as_str()) || ["int", "text", "bool"].contains(&s.as_str()) && self.is("(") => {
                if self.eat("(") {
                    let mut args = Vec::new();
                    while !self.is(")") {
                        args.push(self.expr()?);
                        if !self.eat(",") {
                            break;
                        }
                    }
                    self.expect(")")?;
                    Kind::Call(s, args)
                } else {
                    Kind::Var(s)
                }
            }
            Tok::Sym("(") => {
                let e = self.expr()?;
                self.expect(")")?;
                return Ok(e);
            }
            t => return Err(format!("Line {line}: expected a value but found {}.", describe(&t))),
        };
        Ok(Expr { kind, ty: Ty::Void, line })
    }
}

// ---------------------------------------------------------------- checker

struct Builtin {
    name: &'static str,
    params: &'static [Ty],
    ret: Ty,
}

const BUILTINS: &[Builtin] = &[
    Builtin { name: "len", params: &[Ty::Text], ret: Ty::Int },
    Builtin { name: "int", params: &[Ty::Text], ret: Ty::Int },
    Builtin { name: "substr", params: &[Ty::Text, Ty::Int, Ty::Int], ret: Ty::Text },
    Builtin { name: "contains", params: &[Ty::Text, Ty::Text], ret: Ty::Bool },
    Builtin { name: "at", params: &[Ty::Text, Ty::Int], ret: Ty::Int },
    Builtin { name: "chr", params: &[Ty::Int], ret: Ty::Text },
    Builtin { name: "input", params: &[], ret: Ty::Text },
    Builtin { name: "arg", params: &[Ty::Int], ret: Ty::Text },
    Builtin { name: "argc", params: &[], ret: Ty::Int },
    Builtin { name: "exit", params: &[Ty::Int], ret: Ty::Void },
];

struct Checker {
    sigs: HashMap<String, (Vec<Ty>, Ty)>,
    consts: HashMap<String, Expr>,
    scopes: Vec<HashMap<String, (Ty, bool)>>,
    loops: usize,
    ret: Ty,
}

impl Checker {
    fn lookup(&self, n: &str) -> Option<(Ty, bool)> {
        self.scopes.iter().rev().find_map(|s| s.get(n).copied())
    }

    fn declare(&mut self, name: &str, ty: Ty, mutable: bool, line: usize) -> Result<(), String> {
        if self.lookup(name).is_some() || self.consts.contains_key(name) {
            return Err(format!("Line {line}: the name \"{name}\" is already used here. Every variable name can be used only once in a function."));
        }
        self.scopes.last_mut().map(|s| s.insert(name.to_string(), (ty, mutable)));
        Ok(())
    }

    fn expr(&mut self, e: &mut Expr) -> Result<Ty, String> {
        let line = e.line;
        let ty = match &mut e.kind {
            Kind::Int(_) => Ty::Int,
            Kind::Bool(_) => Ty::Bool,
            Kind::Text(_) => Ty::Text,
            Kind::Var(n) => {
                if let Some((t, _)) = self.lookup(n) {
                    t
                } else if let Some(c) = self.consts.get(n.as_str()) {
                    let c = c.clone();
                    *e = c;
                    return Ok(e.ty);
                } else {
                    return Err(format!("Line {line}: there is no variable called \"{n}\". Create it first with let."));
                }
            }
            Kind::Neg(x) => {
                if self.expr(x)? != Ty::Int {
                    return Err(format!("Line {line}: only numbers can have a minus sign in front."));
                }
                Ty::Int
            }
            Kind::Not(x) => {
                if self.expr(x)? != Ty::Bool {
                    return Err(format!("Line {line}: \"!\" needs true or false, not {}.", x.ty.name()));
                }
                Ty::Bool
            }
            Kind::Bin(op, a, b) => {
                let (ta, tb) = (self.expr(a)?, self.expr(b)?);
                let same = ta == tb;
                match op {
                    Op::Add if same && matches!(ta, Ty::Int | Ty::Text) => ta,
                    Op::Add if ta == Ty::Text || tb == Ty::Text => {
                        return Err(format!("Line {line}: text can only be joined with text. Use str(number) to turn a number into text."));
                    }
                    Op::Sub | Op::Mul | Op::Div | Op::Mod | Op::Add if same && ta == Ty::Int => Ty::Int,
                    Op::Lt | Op::Le | Op::Gt | Op::Ge if same && ta == Ty::Int => Ty::Bool,
                    Op::Eq | Op::Ne if same && ta != Ty::Void => Ty::Bool,
                    Op::And | Op::Or if same && ta == Ty::Bool => Ty::Bool,
                    _ => return Err(format!("Line {line}: this operator does not work with {} and {}.", ta.name(), tb.name())),
                }
            }
            Kind::Call(name, args) => {
                let types: Vec<Ty> = args.iter_mut().map(|a| self.expr(a)).collect::<Result<_, _>>()?;
                if let Some((params, ret)) = self.sigs.get(name.as_str()) {
                    if params != &types {
                        return Err(format!("Line {line}: {name} needs ({}) but got ({}).", names(params), names(&types)));
                    }
                    *ret
                } else if name == "str" {
                    match types.as_slice() {
                        [Ty::Int | Ty::Bool] => Ty::Text,
                        _ => return Err(format!("Line {line}: str needs one number or true/false.")),
                    }
                } else if name == "print" || name == "write" {
                    if types.contains(&Ty::Void) {
                        return Err(format!("Line {line}: {name} cannot show a function that returns nothing."));
                    }
                    Ty::Void
                } else if let Some(b) = BUILTINS.iter().find(|b| b.name == name) {
                    if b.params != types.as_slice() {
                        return Err(format!("Line {line}: {name} needs ({}) but got ({}).", names(b.params), names(&types)));
                    }
                    b.ret
                } else {
                    return Err(format!("Line {line}: there is no function called \"{name}\"."));
                }
            }
        };
        e.ty = ty;
        Ok(ty)
    }

    fn block(&mut self, body: &mut [Stmt]) -> Result<(), String> {
        self.scopes.push(HashMap::new());
        let r = self.stmts(body);
        self.scopes.pop();
        r
    }

    fn stmts(&mut self, body: &mut [Stmt]) -> Result<(), String> {
        let n = body.len();
        for (i, s) in body.iter_mut().enumerate() {
            self.stmt(s)?;
            if i + 1 < n && matches!(s, Stmt::Return(_) | Stmt::Break | Stmt::Continue) {
                return Err("This code can never run because return, break or continue comes before it. Remove it.".into());
            }
        }
        Ok(())
    }

    fn stmt(&mut self, s: &mut Stmt) -> Result<(), String> {
        match s {
            Stmt::Let(n, e) => {
                let t = self.expr(e)?;
                if t == Ty::Void {
                    return Err(format!("Line {}: \"{n}\" cannot hold a function that returns nothing.", e.line));
                }
                self.declare(n, t, true, e.line)?;
            }
            Stmt::Assign(n, e) => {
                let t = self.expr(e)?;
                match self.lookup(n) {
                    None => return Err(format!("Line {}: there is no variable called \"{n}\". Create it first with let.", e.line)),
                    Some((_, false)) => return Err(format!("Line {}: \"{n}\" is a loop counter and cannot be changed inside the loop.", e.line)),
                    Some((vt, _)) if vt != t => return Err(format!("Line {}: \"{n}\" holds {} but the new value is {}.", e.line, vt.name(), t.name())),
                    _ => {}
                }
            }
            Stmt::If(arms, els) => {
                for (c, b) in arms {
                    if self.expr(c)? != Ty::Bool {
                        return Err(format!("Line {}: an if needs a true/false condition, not {}.", c.line, c.ty.name()));
                    }
                    self.block(b)?;
                }
                if let Some(b) = els {
                    self.block(b)?;
                }
            }
            Stmt::While(c, b) => {
                if self.expr(c)? != Ty::Bool {
                    return Err(format!("Line {}: a while needs a true/false condition, not {}.", c.line, c.ty.name()));
                }
                self.loops += 1;
                let r = self.block(b);
                self.loops -= 1;
                r?;
            }
            Stmt::For(v, a, b, body) => {
                if self.expr(a)? != Ty::Int || self.expr(b)? != Ty::Int {
                    return Err(format!("Line {}: for needs two numbers, like for i in 0..10.", a.line));
                }
                self.scopes.push(HashMap::new());
                self.declare(v, Ty::Int, false, a.line)?;
                self.loops += 1;
                let r = self.block(body);
                self.loops -= 1;
                self.scopes.pop();
                r?;
            }
            Stmt::Break | Stmt::Continue => {
                if self.loops == 0 {
                    return Err("break and continue only work inside a loop.".into());
                }
            }
            Stmt::Return(e) => {
                let t = match e {
                    Some(e) => self.expr(e)?,
                    None => Ty::Void,
                };
                if t != self.ret {
                    return Err(format!("A function that gives back {} cannot return {}.", self.ret.name(), t.name()));
                }
            }
            Stmt::Call(e) => {
                if !matches!(e.kind, Kind::Call(..)) {
                    return Err(format!("Line {}: a statement must be a function call.", e.line));
                }
                self.expr(e)?;
            }
        }
        Ok(())
    }
}

fn names(t: &[Ty]) -> String {
    t.iter().map(|t| t.name()).collect::<Vec<_>>().join(", ")
}

fn always_returns(b: &[Stmt]) -> bool {
    match b.last() {
        Some(Stmt::Return(_)) => true,
        Some(Stmt::If(arms, Some(els))) => arms.iter().all(|(_, b)| always_returns(b)) && always_returns(els),
        _ => false,
    }
}

/// Reads and checks a program. The errors are written for people, with line numbers.
pub fn parse(src: &str) -> Result<Program, String> {
    if src.len() > 200_000 {
        return Err("The program is too long.".into());
    }
    let tokens = lex(src)?;
    let (mut funcs, consts) = Parser { t: tokens, p: 0, counter: 0 }.program()?;
    let mut ck = Checker { sigs: HashMap::new(), consts: HashMap::new(), scopes: vec![HashMap::new()], loops: 0, ret: Ty::Void };
    for f in &funcs {
        if ck.sigs.insert(f.name.clone(), (f.params.iter().map(|p| p.1).collect(), f.ret)).is_some() {
            return Err(format!("Line {}: two functions are called \"{}\".", f.line, f.name));
        }
        if BUILTINS.iter().any(|b| b.name == f.name) || ["print", "write", "str"].contains(&f.name.as_str()) {
            return Err(format!("Line {}: \"{}\" is a built-in function. Choose another name.", f.line, f.name));
        }
    }
    for (name, mut e) in consts {
        let t = ck.expr(&mut e)?;
        if !matches!(e.kind, Kind::Int(_) | Kind::Bool(_) | Kind::Text(_) | Kind::Neg(_)) || t == Ty::Void {
            return Err(format!("Line {}: a const must be a plain number, text or true/false.", e.line));
        }
        if let Kind::Neg(inner) = &e.kind {
            if !matches!(inner.kind, Kind::Int(_)) {
                return Err(format!("Line {}: a const must be a plain number, text or true/false.", e.line));
            }
        }
        if ck.consts.insert(name.clone(), e).is_some() {
            return Err(format!("The constant \"{name}\" is defined twice."));
        }
    }
    match ck.sigs.get("main") {
        Some((p, Ty::Void)) if p.is_empty() => {}
        Some(_) => return Err("fn main() must have no parameters and give back nothing.".into()),
        None => return Err("The program needs a starting point: fn main() { ... }".into()),
    }
    for f in &mut funcs {
        ck.ret = f.ret;
        ck.scopes = vec![HashMap::new()];
        for (n, t) in &f.params {
            ck.declare(n, *t, true, f.line)?;
        }
        ck.block(&mut f.body).map_err(|e| if e.starts_with("Line") { e } else { format!("In function \"{}\" (line {}): {e}", f.name, f.line) })?;
        if f.ret != Ty::Void && !always_returns(&f.body) {
            return Err(format!("Line {}: the function \"{}\" must end with return (or an if/else where every part returns).", f.line, f.name));
        }
    }
    Ok(Program { funcs })
}

// ---------------------------------------------------------------- generator

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    C,
    Cpp,
    Rust,
    Go,
    Zig,
}

struct Gen {
    style: Style,
    flavor: Flavor,
    out: String,
    ind: usize,
    n: usize,
}

fn c_lit(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || (b" !#$%&'()*+,-./:;<=>@[]^_`{|}~".contains(&b)) {
            o.push(b as char);
        } else {
            let _ = write!(o, "\\{b:03o}");
        }
    }
    o
}

fn x_lit(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'"' => o.push_str("\\\""),
            b'\\' => o.push_str("\\\\"),
            b' '..=b'~' => o.push(b as char),
            _ => {
                let _ = write!(o, "\\x{b:02x}");
            }
        }
    }
    o
}

impl Gen {
    fn line(&mut self, s: &str) {
        for _ in 0..self.ind {
            self.out.push_str("    ");
        }
        self.out.push_str(s);
        self.out.push('\n');
    }

    fn semi(&self) -> &'static str {
        if self.style == Style::Go { "" } else { ";" }
    }

    fn ty(&self, t: Ty) -> &'static str {
        match (self.style, t) {
            (Style::C | Style::Cpp, Ty::Int) => "int64_t",
            (Style::C | Style::Cpp, Ty::Bool) => "int",
            (Style::C | Style::Cpp, Ty::Text) => "osl_text",
            (Style::C | Style::Cpp, Ty::Void) => "void",
            (Style::Rust, Ty::Int) => "i64",
            (Style::Rust, Ty::Bool) => "bool",
            (Style::Rust, Ty::Text) => "String",
            (Style::Rust, Ty::Void) => "()",
            (Style::Go, Ty::Int) => "int64",
            (Style::Go, Ty::Bool) => "bool",
            (Style::Go, Ty::Text) => "string",
            (Style::Go, Ty::Void) => "",
            (Style::Zig, Ty::Int) => "i64",
            (Style::Zig, Ty::Bool) => "bool",
            (Style::Zig, Ty::Text) => "[]const u8",
            (Style::Zig, Ty::Void) => "void",
        }
    }

    /// An argument that a helper only reads (Rust passes text by reference).
    fn by_ref(&self, e: &Expr) -> String {
        let s = self.expr(e);
        if self.style == Style::Rust && e.ty == Ty::Text { format!("&({s})") } else { s }
    }

    fn expr(&self, e: &Expr) -> String {
        let st = self.style;
        let cfam = matches!(st, Style::C | Style::Cpp);
        match &e.kind {
            Kind::Int(v) => match st {
                Style::Rust => format!("{v}i64"),
                Style::C | Style::Cpp => format!("{v}LL"),
                Style::Go => format!("osl_i({v})"),
                Style::Zig => format!("@as(i64, {v})"),
            },
            Kind::Bool(b) => match (cfam, b) {
                (true, true) => "1".into(),
                (true, false) => "0".into(),
                (false, b) => b.to_string(),
            },
            Kind::Text(s) => match st {
                Style::C | Style::Cpp => format!("osl_lit(\"{}\", {})", c_lit(s), s.len()),
                Style::Rust => format!("String::from(\"{}\")", x_lit(s)),
                _ => format!("\"{}\"", x_lit(s)),
            },
            Kind::Var(n) => {
                if st == Style::Rust && e.ty == Ty::Text {
                    format!("v_{n}.clone()")
                } else {
                    format!("v_{n}")
                }
            }
            Kind::Neg(x) => match st {
                Style::C | Style::Cpp => format!("osl_neg({})", self.expr(x)),
                Style::Rust => format!("({}).wrapping_neg()", self.expr(x)),
                Style::Go => format!("(-({}))", self.expr(x)),
                Style::Zig => format!("(0 -% ({}))", self.expr(x)),
            },
            Kind::Not(x) => format!("(!({}))", self.expr(x)),
            Kind::Bin(op, a, b) => {
                let (x, y) = (self.expr(a), self.expr(b));
                let text = a.ty == Ty::Text;
                let sym = |s: &str| format!("({x} {s} {y})");
                match op {
                    Op::Add | Op::Sub | Op::Mul => {
                        let (name, rust, zig, go) = match op {
                            Op::Add => ("add", "wrapping_add", "+%", "+"),
                            Op::Sub => ("sub", "wrapping_sub", "-%", "-"),
                            _ => ("mul", "wrapping_mul", "*%", "*"),
                        };
                        match st {
                            Style::C | Style::Cpp if text => format!("osl_cat({x}, {y})"),
                            Style::C | Style::Cpp => format!("osl_{name}({x}, {y})"),
                            Style::Rust if text => format!("({x} + &({y}))"),
                            Style::Rust => format!("({x}).{rust}({y})"),
                            Style::Go => sym(go),
                            Style::Zig if text => format!("osl_cat({x}, {y})"),
                            Style::Zig => sym(zig),
                        }
                    }
                    Op::Div => format!("osl_div({x}, {y})"),
                    Op::Mod => format!("osl_mod({x}, {y})"),
                    Op::Eq | Op::Ne if text && matches!(st, Style::C | Style::Cpp | Style::Zig) => {
                        format!("{}osl_eq({x}, {y})", if *op == Op::Ne { "!" } else { "" })
                    }
                    Op::Eq => sym("=="),
                    Op::Ne => sym("!="),
                    Op::Lt => sym("<"),
                    Op::Le => sym("<="),
                    Op::Gt => sym(">"),
                    Op::Ge => sym(">="),
                    Op::And => sym(if st == Style::Zig { "and" } else { "&&" }),
                    Op::Or => sym(if st == Style::Zig { "or" } else { "||" }),
                }
            }
            Kind::Call(name, args) => {
                let user = !(BUILTINS.iter().any(|b| b.name == name) || ["print", "write", "str"].contains(&name.as_str()));
                if user {
                    let a: Vec<String> = args.iter().map(|a| self.expr(a)).collect();
                    return format!("f_{name}({})", a.join(", "));
                }
                if name == "str" {
                    let helper = if args[0].ty == Ty::Bool { "osl_strb" } else { "osl_str" };
                    return format!("{helper}({})", self.expr(&args[0]));
                }
                // Helpers that only read their text arguments take them by reference in Rust.
                let a: Vec<String> = args.iter().map(|a| self.by_ref(a)).collect();
                format!("osl_{name}({})", a.join(", "))
            }
        }
    }

    fn cond(&self, e: &Expr) -> String {
        let c = self.expr(e);
        match self.style {
            Style::C | Style::Cpp | Style::Zig => format!("({c})"),
            _ => c,
        }
    }

    fn block(&mut self, body: &[Stmt]) {
        self.ind += 1;
        for s in body {
            self.stmt(s);
        }
        self.ind -= 1;
    }

    fn stmt(&mut self, s: &Stmt) {
        let semi = self.semi();
        let st = self.style;
        match s {
            Stmt::Let(n, e) => {
                let (t, v) = (self.ty(e.ty), self.expr(e));
                match st {
                    Style::C | Style::Cpp => self.line(&format!("{t} v_{n} = {v};")),
                    Style::Rust => self.line(&format!("let mut v_{n}: {t} = {v};")),
                    Style::Go => {
                        self.line(&format!("var v_{n} {t} = {v}"));
                        self.line(&format!("_ = v_{n}"));
                    }
                    Style::Zig => {
                        self.line(&format!("var v_{n}: {t} = {v};"));
                        self.line(&format!("_ = &v_{n};"));
                    }
                }
            }
            Stmt::Assign(n, e) => {
                let v = self.expr(e);
                self.line(&format!("v_{n} = {v}{semi}"));
            }
            Stmt::If(arms, els) => {
                for (i, (c, b)) in arms.iter().enumerate() {
                    let head = format!("{}if {} {{", if i == 0 { "" } else { "} else " }, self.cond(c));
                    if i == 0 {
                        self.line(&head);
                    } else {
                        self.ind -= 1;
                        self.ind += 1;
                        self.out.truncate(self.out.trim_end().len());
                        let ind = "    ".repeat(self.ind);
                        let _ = write!(self.out, "\n{ind}{head}\n");
                    }
                    self.block(b);
                }
                if let Some(b) = els {
                    self.out.truncate(self.out.trim_end().len());
                    let ind = "    ".repeat(self.ind);
                    let _ = write!(self.out, "\n{ind}}} else {{\n");
                    self.block(b);
                }
                self.line("}");
            }
            Stmt::While(c, b) => {
                let kw = if self.style == Style::Go { "for" } else { "while" };
                self.line(&format!("{kw} {} {{", self.cond(c)));
                self.block(b);
                self.line("}");
            }
            Stmt::For(v, a, b, body) => {
                self.n += 1;
                let (e, t) = (format!("osl_e{}", self.n), self.ty(Ty::Int));
                let (x, y) = (self.expr(a), self.expr(b));
                match st {
                    Style::C | Style::Cpp => self.line(&format!("for ({t} v_{v} = {x}, {e} = {y}; v_{v} < {e}; v_{v}++) {{")),
                    Style::Rust => self.line(&format!("for v_{v} in ({x})..({y}) {{")),
                    Style::Go => self.line(&format!("for v_{v}, {e} := int64({x}), int64({y}); v_{v} < {e}; v_{v}++ {{")),
                    Style::Zig => {
                        self.line("{");
                        self.ind += 1;
                        self.line(&format!("var v_{v}: i64 = {x};"));
                        self.line(&format!("const {e}: i64 = {y};"));
                        self.line(&format!("while (v_{v} < {e}) : (v_{v} += 1) {{"));
                    }
                }
                self.block(body);
                self.line("}");
                if st == Style::Zig {
                    self.ind -= 1;
                    self.line("}");
                }
            }
            Stmt::Break => self.line(&format!("break{semi}")),
            Stmt::Continue => self.line(&format!("continue{semi}")),
            Stmt::Return(None) => self.line(&format!("return{semi}")),
            Stmt::Return(Some(e)) => {
                let v = self.expr(e);
                self.line(&format!("return {v}{semi}"));
            }
            Stmt::Call(e) => self.call_stmt(e),
        }
    }

    fn call_stmt(&mut self, e: &Expr) {
        let semi = self.semi();
        let Kind::Call(name, args) = &e.kind else { return };
        match name.as_str() {
            "print" | "write" => {
                for (i, a) in args.iter().enumerate() {
                    if i > 0 && name == "print" {
                        self.line(&format!("osl_ps(){semi}"));
                    }
                    let helper = match a.ty {
                        Ty::Int => "osl_pi",
                        Ty::Bool => "osl_pb",
                        _ => "osl_pt",
                    };
                    let v = self.by_ref(a);
                    self.line(&format!("{helper}({v}){semi}"));
                }
                if name == "print" {
                    self.line(&format!("osl_pn(){semi}"));
                }
            }
            _ => {
                let v = self.expr(e);
                let ignore = self.style == Style::Zig && e.ty != Ty::Void;
                self.line(&format!("{}{v}{semi}", if ignore { "_ = " } else { "" }));
            }
        }
    }

    fn func(&mut self, f: &Func) {
        let st = self.style;
        let params: Vec<String> = f
            .params
            .iter()
            .map(|(n, t)| match st {
                Style::C | Style::Cpp => format!("{} v_{n}", self.ty(*t)),
                Style::Rust => format!("mut v_{n}: {}", self.ty(*t)),
                Style::Go => format!("v_{n} {}", self.ty(*t)),
                Style::Zig => format!("p_{n}: {}", self.ty(*t)),
            })
            .collect();
        let ret = self.ty(f.ret);
        let head = match st {
            Style::C | Style::Cpp => format!("static {ret} f_{}({}) {{", f.name, if params.is_empty() { "void".into() } else { params.join(", ") }),
            Style::Rust => format!("fn f_{}({}){} {{", f.name, params.join(", "), if f.ret == Ty::Void { String::new() } else { format!(" -> {ret}") }),
            Style::Go => format!("func f_{}({}) {ret} {{", f.name, params.join(", ")),
            Style::Zig => format!("fn f_{}({}) {ret} {{", f.name, params.join(", ")),
        };
        self.line(&head);
        self.ind += 1;
        if st == Style::Zig {
            for (n, t) in &f.params {
                let t = self.ty(*t);
                self.line(&format!("var v_{n}: {t} = p_{n};"));
                self.line(&format!("_ = &v_{n};"));
            }
        }
        self.ind -= 1;
        self.block(&f.body);
        self.line("}");
        self.line("");
    }
}

/// Turns a checked program into source code of the chosen language.
pub fn generate(p: &Program, lang: Lang, flavor: Flavor) -> Result<String, String> {
    let style = match lang {
        Lang::C => Style::C,
        Lang::Cpp => Style::Cpp,
        Lang::Rust => Style::Rust,
        Lang::Go => Style::Go,
        Lang::Zig => Style::Zig,
        _ => return Err(format!("{} cannot be made from the OSKit language.", lang.label())),
    };
    if flavor == Flavor::Uefi && !matches!(style, Style::C | Style::Cpp) {
        return Err("A boot program (UEFI) can be made from OSL in C or C++. Choose one of those.".into());
    }
    let mut g = Gen { style, flavor, out: String::new(), ind: 0, n: 0 };
    g.out.push_str(prelude(style, flavor));
    if matches!(style, Style::C | Style::Cpp) {
        for f in &p.funcs {
            let params: Vec<String> = f.params.iter().map(|(n, t)| format!("{} v_{n}", g.ty(*t))).collect();
            let params = if params.is_empty() { "void".to_string() } else { params.join(", ") };
            let line = format!("static {} f_{}({});", g.ty(f.ret), f.name, params);
            g.line(&line);
        }
        g.line("");
    }
    for f in &p.funcs {
        g.func(f);
    }
    g.out.push_str(epilogue(style, flavor));
    let _ = g.flavor;
    Ok(g.out)
}

/// Reads OSL source and writes it in another language.
pub fn transpile(src: &str, lang: Lang, flavor: Flavor) -> Result<String, String> {
    generate(&parse(src)?, lang, flavor)
}

// ---------------------------------------------------------------- runtime helpers

fn prelude(style: Style, flavor: Flavor) -> &'static str {
    match (style, flavor) {
        (Style::C, Flavor::Hosted) => C_HOSTED,
        (Style::Cpp, Flavor::Hosted) => CPP_HOSTED,
        (Style::C | Style::Cpp, Flavor::Uefi) => C_UEFI,
        (Style::Rust, _) => RUST_RT,
        (Style::Go, _) => GO_RT,
        (Style::Zig, _) => ZIG_RT,
    }
}

fn epilogue(style: Style, flavor: Flavor) -> &'static str {
    match (style, flavor) {
        (Style::C | Style::Cpp, Flavor::Hosted) => "int main(int argc, char **argv) {\n#ifdef _WIN32\n    _setmode(_fileno(stdout), _O_BINARY);\n    _setmode(_fileno(stdin), _O_BINARY);\n#endif\n    osl_argc_v = argc - 1;\n    osl_argv = argv + 1;\n    f_main();\n    osl_flush();\n    return 0;\n}\n",
        (Style::C | Style::Cpp, Flavor::Uefi) => "#ifdef __cplusplus\nextern \"C\"\n#endif\nEFI_STATUS efi_main(EFI_HANDLE image, EFI_SYSTEM_TABLE *st) {\n    osl_img = image;\n    osl_st = st;\n    f_main();\n    osl_flush();\n    return 0;\n}\n",
        (Style::Rust, _) => "fn main() {\n    f_main();\n    osl_flush();\n}\n",
        (Style::Go, _) => "func main() {\n    f_main()\n    osl_out.Flush()\n}\n",
        (Style::Zig, _) => "pub fn main() void {\n    f_main();\n}\n",
    }
}

const C_HOSTED: &str = r#"/* Made by OSKit from the OSKit language. Edit the .osl source, not this file. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

typedef struct { const char *p; int64_t n; } osl_text;
static int osl_argc_v; static char **osl_argv;

static void osl_flush(void) { fflush(stdout); }
static void osl_fail(const char *m) { fflush(stdout); fputs(m, stderr); fputc('\n', stderr); exit(1); }
static osl_text osl_mk(const char *p, int64_t n) { osl_text t; t.p = p; t.n = n; return t; }
static osl_text osl_lit(const char *p, int64_t n) { return osl_mk(p, n); }
static char *osl_alloc(int64_t n) { char *p = (char *)malloc((size_t)(n > 0 ? n : 1)); if (!p) osl_fail("out of memory"); return p; }
static int64_t osl_add(int64_t a, int64_t b) { return (int64_t)((uint64_t)a + (uint64_t)b); }
static int64_t osl_sub(int64_t a, int64_t b) { return (int64_t)((uint64_t)a - (uint64_t)b); }
static int64_t osl_mul(int64_t a, int64_t b) { return (int64_t)((uint64_t)a * (uint64_t)b); }
static int64_t osl_neg(int64_t a) { return (int64_t)(0 - (uint64_t)a); }
static int64_t osl_div(int64_t a, int64_t b) { if (b == 0) osl_fail("division by zero"); if (b == -1) return osl_neg(a); return a / b; }
static int64_t osl_mod(int64_t a, int64_t b) { if (b == 0) osl_fail("division by zero"); if (b == -1) return 0; return a % b; }
static int64_t osl_len(osl_text t) { return t.n; }
static osl_text osl_cat(osl_text a, osl_text b) { char *p = osl_alloc(a.n + b.n); if (a.n) memcpy(p, a.p, (size_t)a.n); if (b.n) memcpy(p + a.n, b.p, (size_t)b.n); return osl_mk(p, a.n + b.n); }
static int osl_eq(osl_text a, osl_text b) { return a.n == b.n && (a.n == 0 || memcmp(a.p, b.p, (size_t)a.n) == 0); }
static osl_text osl_str(int64_t v) { char buf[32]; int n = snprintf(buf, sizeof buf, "%lld", (long long)v); char *p = osl_alloc(n); memcpy(p, buf, (size_t)n); return osl_mk(p, n); }
static osl_text osl_strb(int b) { return b ? osl_lit("true", 4) : osl_lit("false", 5); }
static int64_t osl_int(osl_text t) { int64_t i = 0; uint64_t v = 0; int neg = 0; if (i < t.n && (t.p[i] == '-' || t.p[i] == '+')) { neg = t.p[i] == '-'; i++; } for (; i < t.n && t.p[i] >= '0' && t.p[i] <= '9'; i++) v = v * 10 + (uint64_t)(t.p[i] - '0'); return (int64_t)(neg ? 0 - v : v); }
static osl_text osl_substr(osl_text t, int64_t s, int64_t c) { if (s < 0) s = 0; if (s > t.n) s = t.n; if (c < 0) c = 0; if (c > t.n - s) c = t.n - s; return osl_mk(t.p + s, c); }
static int osl_contains(osl_text a, osl_text b) { if (b.n == 0) return 1; for (int64_t i = 0; i + b.n <= a.n; i++) if (memcmp(a.p + i, b.p, (size_t)b.n) == 0) return 1; return 0; }
static int64_t osl_at(osl_text t, int64_t i) { return (i < 0 || i >= t.n) ? 0 : (int64_t)(unsigned char)t.p[i]; }
static osl_text osl_chr(int64_t v) { char *p = osl_alloc(1); p[0] = (char)(v & 255); return osl_mk(p, 1); }
static osl_text osl_input(void) { int64_t cap = 64, n = 0; char *p = osl_alloc(cap); int c; fflush(stdout); while ((c = getchar()) != EOF && c != '\n') { if (n == cap) { char *q = osl_alloc(cap * 2); memcpy(q, p, (size_t)n); p = q; cap *= 2; } p[n++] = (char)c; } if (n > 0 && p[n - 1] == '\r') n--; return osl_mk(p, n); }
static osl_text osl_arg(int64_t i) { if (i < 1 || i > osl_argc_v) return osl_lit("", 0); return osl_mk(osl_argv[i - 1], (int64_t)strlen(osl_argv[i - 1])); }
static int64_t osl_argc(void) { return osl_argc_v; }
static void osl_exit(int64_t c) { fflush(stdout); exit((int)c); }
static void osl_pt(osl_text t) { fwrite(t.p, 1, (size_t)t.n, stdout); }
static void osl_pi(int64_t v) { printf("%lld", (long long)v); }
static void osl_pb(int b) { fputs(b ? "true" : "false", stdout); }
static void osl_ps(void) { fputc(' ', stdout); }
static void osl_pn(void) { fputc('\n', stdout); }

"#;

const CPP_HOSTED: &str = r#"// Made by OSKit from the OSKit language. Edit the .osl source, not this file.
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <iostream>
#include <string>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif

typedef std::string osl_text;
static int osl_argc_v; static char **osl_argv;

static void osl_flush() { std::cout.flush(); }
static void osl_fail(const char *m) { std::cout.flush(); std::cerr << m << "\n"; std::exit(1); }
static osl_text osl_lit(const char *p, int64_t n) { return osl_text(p, (size_t)n); }
static int64_t osl_add(int64_t a, int64_t b) { return (int64_t)((uint64_t)a + (uint64_t)b); }
static int64_t osl_sub(int64_t a, int64_t b) { return (int64_t)((uint64_t)a - (uint64_t)b); }
static int64_t osl_mul(int64_t a, int64_t b) { return (int64_t)((uint64_t)a * (uint64_t)b); }
static int64_t osl_neg(int64_t a) { return (int64_t)(0 - (uint64_t)a); }
static int64_t osl_div(int64_t a, int64_t b) { if (b == 0) osl_fail("division by zero"); if (b == -1) return osl_neg(a); return a / b; }
static int64_t osl_mod(int64_t a, int64_t b) { if (b == 0) osl_fail("division by zero"); if (b == -1) return 0; return a % b; }
static int64_t osl_len(const osl_text &t) { return (int64_t)t.size(); }
static osl_text osl_cat(const osl_text &a, const osl_text &b) { return a + b; }
static int osl_eq(const osl_text &a, const osl_text &b) { return a == b; }
static osl_text osl_str(int64_t v) { return std::to_string((long long)v); }
static osl_text osl_strb(int b) { return b ? "true" : "false"; }
static int64_t osl_int(const osl_text &t) { size_t i = 0; uint64_t v = 0; bool neg = false; if (i < t.size() && (t[i] == '-' || t[i] == '+')) { neg = t[i] == '-'; i++; } for (; i < t.size() && t[i] >= '0' && t[i] <= '9'; i++) v = v * 10 + (uint64_t)(t[i] - '0'); return (int64_t)(neg ? 0 - v : v); }
static osl_text osl_substr(const osl_text &t, int64_t s, int64_t c) { int64_t n = (int64_t)t.size(); if (s < 0) s = 0; if (s > n) s = n; if (c < 0) c = 0; if (c > n - s) c = n - s; return t.substr((size_t)s, (size_t)c); }
static int osl_contains(const osl_text &a, const osl_text &b) { return a.find(b) != std::string::npos; }
static int64_t osl_at(const osl_text &t, int64_t i) { return (i < 0 || i >= (int64_t)t.size()) ? 0 : (int64_t)(unsigned char)t[(size_t)i]; }
static osl_text osl_chr(int64_t v) { return osl_text(1, (char)(v & 255)); }
static osl_text osl_input() { std::cout.flush(); std::string s; std::getline(std::cin, s); if (!s.empty() && s.back() == '\r') s.pop_back(); return s; }
static osl_text osl_arg(int64_t i) { if (i < 1 || i > osl_argc_v) return ""; return osl_argv[i - 1]; }
static int64_t osl_argc() { return osl_argc_v; }
static void osl_exit(int64_t c) { std::cout.flush(); std::exit((int)c); }
static void osl_pt(const osl_text &t) { std::cout << t; }
static void osl_pi(int64_t v) { std::cout << (long long)v; }
static void osl_pb(int b) { std::cout << (b ? "true" : "false"); }
static void osl_ps() { std::cout << ' '; }
static void osl_pn() { std::cout << '\n'; }

"#;

const C_UEFI: &str = r#"/* Made by OSKit from the OSKit language. Edit the .osl source, not this file.
   This is a UEFI program: it uses no library, only the firmware's console. */
typedef long long int64_t;
typedef unsigned long long uint64_t;
typedef unsigned long long UINTN, EFI_STATUS;
typedef unsigned short CHAR16, UINT16;
typedef void *EFI_HANDLE;

typedef struct { UINT16 ScanCode; CHAR16 UnicodeChar; } EFI_INPUT_KEY;
typedef struct EFI_IN { void *Reset; EFI_STATUS (*ReadKeyStroke)(struct EFI_IN *, EFI_INPUT_KEY *); } EFI_IN;
typedef struct EFI_OUT { void *Reset; EFI_STATUS (*OutputString)(struct EFI_OUT *, const CHAR16 *); } EFI_OUT;
typedef struct { char Header[24]; void *Fn[64]; } EFI_BOOT;
typedef struct {
    char Header[24];
    CHAR16 *FirmwareVendor;
    unsigned int FirmwareRevision;
    EFI_HANDLE ConsoleInHandle;
    EFI_IN *ConIn;
    EFI_HANDLE ConsoleOutHandle;
    EFI_OUT *ConOut;
    EFI_HANDLE StandardErrorHandle;
    void *StdErr;
    void *RuntimeServices;
    EFI_BOOT *BootServices;
} EFI_SYSTEM_TABLE;

typedef struct { const char *p; int64_t n; } osl_text;
static EFI_SYSTEM_TABLE *osl_st;
static EFI_HANDLE osl_img;
static char osl_heap[262144];
static UINTN osl_used;
static CHAR16 osl_buf[128];
static int osl_bn;

static void osl_flush(void) { osl_buf[osl_bn] = 0; if (osl_bn) osl_st->ConOut->OutputString(osl_st->ConOut, osl_buf); osl_bn = 0; }
static void osl_putc(char c) { if (c == '\n') { osl_buf[osl_bn++] = 13; } osl_buf[osl_bn++] = (CHAR16)(unsigned char)c; if (osl_bn >= 124) osl_flush(); }
static void osl_exit(int64_t c);
static osl_text osl_mk(const char *p, int64_t n) { osl_text t; t.p = p; t.n = n; return t; }
static osl_text osl_lit(const char *p, int64_t n) { return osl_mk(p, n); }
static void osl_fail(const char *m) { while (*m) osl_putc(*m++); osl_putc('\n'); osl_exit(1); }
static char *osl_alloc(int64_t n) { if (n < 1) n = 1; n = (n + 15) & ~15LL; if ((UINTN)n > sizeof osl_heap - osl_used) osl_fail("out of memory"); char *p = osl_heap + osl_used; osl_used += (UINTN)n; return p; }
static void osl_copy(char *d, const char *s, int64_t n) { for (int64_t i = 0; i < n; i++) d[i] = s[i]; }
static void osl_exit(int64_t c) { osl_flush(); ((EFI_STATUS (*)(EFI_HANDLE, EFI_STATUS, UINTN, void *))osl_st->BootServices->Fn[24])(osl_img, (EFI_STATUS)c, 0, 0); for (;;) { } }
static int64_t osl_add(int64_t a, int64_t b) { return (int64_t)((uint64_t)a + (uint64_t)b); }
static int64_t osl_sub(int64_t a, int64_t b) { return (int64_t)((uint64_t)a - (uint64_t)b); }
static int64_t osl_mul(int64_t a, int64_t b) { return (int64_t)((uint64_t)a * (uint64_t)b); }
static int64_t osl_neg(int64_t a) { return (int64_t)(0 - (uint64_t)a); }
static int64_t osl_div(int64_t a, int64_t b) { if (b == 0) osl_fail("division by zero"); if (b == -1) return osl_neg(a); return a / b; }
static int64_t osl_mod(int64_t a, int64_t b) { if (b == 0) osl_fail("division by zero"); if (b == -1) return 0; return a % b; }
static int64_t osl_len(osl_text t) { return t.n; }
static osl_text osl_cat(osl_text a, osl_text b) { char *p = osl_alloc(a.n + b.n); osl_copy(p, a.p, a.n); osl_copy(p + a.n, b.p, b.n); return osl_mk(p, a.n + b.n); }
static int osl_eq(osl_text a, osl_text b) { if (a.n != b.n) return 0; for (int64_t i = 0; i < a.n; i++) if (a.p[i] != b.p[i]) return 0; return 1; }
static osl_text osl_str(int64_t v) { char tmp[24]; int n = 0; uint64_t u = (uint64_t)v; int neg = v < 0; if (neg) u = 0 - u; do { tmp[n++] = (char)('0' + u % 10); u /= 10; } while (u); char *p = osl_alloc(n + 1); int k = 0; if (neg) p[k++] = '-'; while (n) p[k++] = tmp[--n]; return osl_mk(p, k); }
static osl_text osl_strb(int b) { return b ? osl_lit("true", 4) : osl_lit("false", 5); }
static int64_t osl_int(osl_text t) { int64_t i = 0; uint64_t v = 0; int neg = 0; if (i < t.n && (t.p[i] == '-' || t.p[i] == '+')) { neg = t.p[i] == '-'; i++; } for (; i < t.n && t.p[i] >= '0' && t.p[i] <= '9'; i++) v = v * 10 + (uint64_t)(t.p[i] - '0'); return (int64_t)(neg ? 0 - v : v); }
static osl_text osl_substr(osl_text t, int64_t s, int64_t c) { if (s < 0) s = 0; if (s > t.n) s = t.n; if (c < 0) c = 0; if (c > t.n - s) c = t.n - s; return osl_mk(t.p + s, c); }
static int osl_contains(osl_text a, osl_text b) { for (int64_t i = 0; i + b.n <= a.n; i++) { int64_t j = 0; while (j < b.n && a.p[i + j] == b.p[j]) j++; if (j == b.n) return 1; } return 0; }
static int64_t osl_at(osl_text t, int64_t i) { return (i < 0 || i >= t.n) ? 0 : (int64_t)(unsigned char)t.p[i]; }
static osl_text osl_chr(int64_t v) { char *p = osl_alloc(1); p[0] = (char)(v & 255); return osl_mk(p, 1); }
static osl_text osl_input(void) {
    int64_t cap = 256, n = 0; char *p = osl_alloc(cap); EFI_INPUT_KEY k;
    osl_flush();
    for (;;) {
        while (osl_st->ConIn->ReadKeyStroke(osl_st->ConIn, &k) != 0) { }
        if (k.UnicodeChar == 13 || k.UnicodeChar == 10) { osl_putc('\n'); osl_flush(); break; }
        if (k.UnicodeChar == 8) { if (n > 0) { n--; osl_putc(8); osl_putc(' '); osl_putc(8); osl_flush(); } continue; }
        if (k.UnicodeChar >= 32 && k.UnicodeChar < 127 && n < cap) { p[n++] = (char)k.UnicodeChar; osl_putc((char)k.UnicodeChar); osl_flush(); }
    }
    return osl_mk(p, n);
}
static osl_text osl_arg(int64_t i) { (void)i; return osl_lit("", 0); }
static int64_t osl_argc(void) { return 0; }
static void osl_pt(osl_text t) { for (int64_t i = 0; i < t.n; i++) osl_putc(t.p[i]); }
static void osl_pi(int64_t v) { osl_pt(osl_str(v)); }
static void osl_pb(int b) { osl_pt(osl_strb(b)); }
static void osl_ps(void) { osl_putc(' '); }
static void osl_pn(void) { osl_putc('\n'); osl_flush(); }

"#;

const RUST_RT: &str = r#"// Made by OSKit from the OSKit language. Edit the .osl source, not this file.
#![allow(unused, non_snake_case, unused_parens, unused_mut, dead_code)]
use std::io::{BufRead, Write};

fn osl_flush() { let _ = std::io::stdout().flush(); }
fn osl_fail(m: &str) -> ! { osl_flush(); eprintln!("{m}"); std::process::exit(1) }
fn osl_div(a: i64, b: i64) -> i64 { if b == 0 { osl_fail("division by zero") } a.wrapping_div(b) }
fn osl_mod(a: i64, b: i64) -> i64 { if b == 0 { osl_fail("division by zero") } a.wrapping_rem(b) }
fn osl_len(t: &str) -> i64 { t.len() as i64 }
fn osl_str(v: i64) -> String { v.to_string() }
fn osl_strb(b: bool) -> String { if b { "true".into() } else { "false".into() } }
fn osl_int(t: &str) -> i64 {
    let b = t.as_bytes();
    let (mut i, mut neg, mut v) = (0usize, false, 0u64);
    if i < b.len() && (b[i] == b'-' || b[i] == b'+') { neg = b[i] == b'-'; i += 1; }
    while i < b.len() && b[i].is_ascii_digit() { v = v.wrapping_mul(10).wrapping_add((b[i] - b'0') as u64); i += 1; }
    (if neg { 0u64.wrapping_sub(v) } else { v }) as i64
}
fn osl_substr(t: &str, s: i64, c: i64) -> String {
    let n = t.len() as i64;
    let s = s.clamp(0, n);
    let c = c.clamp(0, n - s);
    String::from_utf8_lossy(&t.as_bytes()[s as usize..(s + c) as usize]).into_owned()
}
fn osl_contains(a: &str, b: &str) -> bool { a.contains(b) }
fn osl_at(t: &str, i: i64) -> i64 { if i < 0 || i >= t.len() as i64 { 0 } else { t.as_bytes()[i as usize] as i64 } }
fn osl_chr(v: i64) -> String { String::from_utf8_lossy(&[(v & 255) as u8]).into_owned() }
fn osl_input() -> String {
    osl_flush();
    let mut s = String::new();
    let _ = std::io::stdin().lock().read_line(&mut s);
    if s.ends_with('\n') { s.pop(); }
    if s.ends_with('\r') { s.pop(); }
    s
}
fn osl_arg(i: i64) -> String { if i < 1 { return String::new(); } std::env::args().nth(i as usize).unwrap_or_default() }
fn osl_argc() -> i64 { std::env::args().count() as i64 - 1 }
fn osl_exit(c: i64) { osl_flush(); std::process::exit(c as i32) }
fn osl_pt(t: &str) { print!("{t}"); }
fn osl_pi(v: i64) { print!("{v}"); }
fn osl_pb(b: bool) { print!("{b}"); }
fn osl_ps() { print!(" "); }
fn osl_pn() { println!(); }

"#;

const GO_RT: &str = r#"// Made by OSKit from the OSKit language. Edit the .osl source, not this file.
package main

import (
    "bufio"
    "fmt"
    "os"
    "strconv"
    "strings"
)

var osl_in = bufio.NewReader(os.Stdin)
var osl_out = bufio.NewWriter(os.Stdout)

func osl_fail(m string) { osl_out.Flush(); fmt.Fprintln(os.Stderr, m); os.Exit(1) }
func osl_div(a, b int64) int64 { if b == 0 { osl_fail("division by zero") }; if b == -1 { return -a }; return a / b }
func osl_mod(a, b int64) int64 { if b == 0 { osl_fail("division by zero") }; if b == -1 { return 0 }; return a % b }
func osl_i(v int64) int64 { return v }
func osl_len(t string) int64 { return int64(len(t)) }
func osl_str(v int64) string { return strconv.FormatInt(v, 10) }
func osl_strb(b bool) string { if b { return "true" }; return "false" }
func osl_int(t string) int64 {
    i, neg, v := 0, false, uint64(0)
    if i < len(t) && (t[i] == '-' || t[i] == '+') { neg = t[i] == '-'; i++ }
    for i < len(t) && t[i] >= '0' && t[i] <= '9' { v = v*10 + uint64(t[i]-'0'); i++ }
    if neg { return int64(0 - v) }
    return int64(v)
}
func osl_substr(t string, s, c int64) string {
    n := int64(len(t))
    if s < 0 { s = 0 }
    if s > n { s = n }
    if c < 0 { c = 0 }
    if c > n-s { c = n - s }
    return t[s : s+c]
}
func osl_contains(a, b string) bool { return strings.Contains(a, b) }
func osl_at(t string, i int64) int64 { if i < 0 || i >= int64(len(t)) { return 0 }; return int64(t[i]) }
func osl_chr(v int64) string { return string([]byte{byte(v & 255)}) }
func osl_input() string {
    osl_out.Flush()
    s, _ := osl_in.ReadString('\n')
    s = strings.TrimSuffix(s, "\n")
    return strings.TrimSuffix(s, "\r")
}
func osl_arg(i int64) string { if i < 1 || i >= int64(len(os.Args)) { return "" }; return os.Args[i] }
func osl_argc() int64 { return int64(len(os.Args) - 1) }
func osl_exit(c int64) { osl_out.Flush(); os.Exit(int(c)) }
func osl_pt(t string) { osl_out.WriteString(t) }
func osl_pi(v int64) { osl_out.WriteString(strconv.FormatInt(v, 10)) }
func osl_pb(b bool) { osl_out.WriteString(osl_strb(b)) }
func osl_ps() { osl_out.WriteString(" ") }
func osl_pn() { osl_out.WriteString("\n") }

"#;

const ZIG_RT: &str = r#"// Made by OSKit from the OSKit language. Edit the .osl source, not this file.
const std = @import("std");

var osl_arena = std.heap.ArenaAllocator.init(std.heap.page_allocator);
var osl_obuf: [4096]u8 = undefined;
var osl_on: usize = 0;

fn osl_flush() void {
    if (osl_on > 0) std.fs.File.stdout().writeAll(osl_obuf[0..osl_on]) catch {};
    osl_on = 0;
}
fn osl_fail(m: []const u8) noreturn {
    osl_flush();
    std.fs.File.stderr().writeAll(m) catch {};
    std.fs.File.stderr().writeAll("\n") catch {};
    std.process.exit(1);
}
fn osl_alloc(n: usize) []u8 {
    return osl_arena.allocator().alloc(u8, if (n == 0) 1 else n) catch osl_fail("out of memory");
}
fn osl_div(a: i64, b: i64) i64 {
    if (b == 0) osl_fail("division by zero");
    if (b == -1) return 0 -% a;
    return @divTrunc(a, b);
}
fn osl_mod(a: i64, b: i64) i64 {
    if (b == 0) osl_fail("division by zero");
    if (b == -1) return 0;
    return @rem(a, b);
}
fn osl_len(t: []const u8) i64 { return @intCast(t.len); }
fn osl_cat(a: []const u8, b: []const u8) []const u8 {
    const p = osl_alloc(a.len + b.len);
    @memcpy(p[0..a.len], a);
    @memcpy(p[a.len .. a.len + b.len], b);
    return p[0 .. a.len + b.len];
}
fn osl_eq(a: []const u8, b: []const u8) bool { return std.mem.eql(u8, a, b); }
fn osl_str(v: i64) []const u8 {
    var buf: [32]u8 = undefined;
    const s = std.fmt.bufPrint(&buf, "{d}", .{v}) catch unreachable;
    const p = osl_alloc(s.len);
    @memcpy(p[0..s.len], s);
    return p[0..s.len];
}
fn osl_strb(b: bool) []const u8 { return if (b) "true" else "false"; }
fn osl_int(t: []const u8) i64 {
    var i: usize = 0;
    var neg = false;
    var v: u64 = 0;
    if (i < t.len and (t[i] == '-' or t[i] == '+')) {
        neg = t[i] == '-';
        i += 1;
    }
    while (i < t.len and t[i] >= '0' and t[i] <= '9') : (i += 1) v = v *% 10 +% (t[i] - '0');
    return @bitCast(if (neg) 0 -% v else v);
}
fn osl_substr(t: []const u8, s0: i64, c0: i64) []const u8 {
    const n: i64 = @intCast(t.len);
    const s = @min(@max(s0, 0), n);
    const c = @min(@max(c0, 0), n - s);
    return t[@intCast(s)..@intCast(s + c)];
}
fn osl_contains(a: []const u8, b: []const u8) bool { return std.mem.indexOf(u8, a, b) != null; }
fn osl_at(t: []const u8, i: i64) i64 { return if (i < 0 or i >= @as(i64, @intCast(t.len))) 0 else t[@intCast(i)]; }
fn osl_chr(v: i64) []const u8 {
    const p = osl_alloc(1);
    p[0] = @truncate(@as(u64, @bitCast(v)));
    return p[0..1];
}
fn osl_input() []const u8 {
    osl_flush();
    var line = std.ArrayList(u8){};
    var one: [1]u8 = undefined;
    while (true) {
        const n = std.fs.File.stdin().read(&one) catch 0;
        if (n == 0 or one[0] == '\n') break;
        line.append(osl_arena.allocator(), one[0]) catch osl_fail("out of memory");
    }
    var s = line.items;
    if (s.len > 0 and s[s.len - 1] == '\r') s = s[0 .. s.len - 1];
    return s;
}
fn osl_arg(i: i64) []const u8 {
    const args = std.process.argsAlloc(osl_arena.allocator()) catch return "";
    if (i < 1 or i >= @as(i64, @intCast(args.len))) return "";
    return args[@intCast(i)];
}
fn osl_argc() i64 {
    const args = std.process.argsAlloc(osl_arena.allocator()) catch return 0;
    return @as(i64, @intCast(args.len)) - 1;
}
fn osl_exit(c: i64) void {
    osl_flush();
    std.process.exit(@truncate(@as(u64, @bitCast(c))));
}
fn osl_pt(t: []const u8) void {
    for (t) |b| {
        if (osl_on == osl_obuf.len) osl_flush();
        osl_obuf[osl_on] = b;
        osl_on += 1;
    }
    if (std.mem.indexOfScalar(u8, t, '\n') != null) osl_flush();
}
fn osl_pi(v: i64) void { osl_pt(osl_str(v)); }
fn osl_pb(b: bool) void { osl_pt(osl_strb(b)); }
fn osl_ps() void { osl_pt(" "); }
fn osl_pn() void { osl_pt("\n"); osl_flush(); }

"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sample_programs_are_valid() {
        parse(SAMPLE).unwrap();
        parse(SAMPLE_BOOT).unwrap();
    }

    #[test]
    fn friendly_loops_work_in_every_language() {
        let src = "fn main() {\n let n = 0\n repeat 3 { n += 1 }\n until n >= 6 { n += 1 }\n unless n == 0 { print(n) }\n loop { break }\n}";
        let p = parse(src).unwrap();
        for l in BACKENDS {
            generate(&p, l, Flavor::Hosted).unwrap();
        }
        if let Ok(code) = transpile(src, Lang::Rust, Flavor::Hosted) {
            let d = std::env::temp_dir().join("osl-friendly");
            let _ = std::fs::create_dir_all(&d);
            std::fs::write(d.join("a.rs"), code).unwrap();
            if std::process::Command::new("rustc").arg("-Awarnings").arg(d.join("a.rs")).arg("-o").arg(d.join("a")).status().map_or(false, |s| s.success()) {
                let o = std::process::Command::new(d.join("a")).output().unwrap();
                assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "6");
            }
        }
    }

    #[test]
    fn every_language_can_be_generated() {
        let p = parse(SAMPLE).unwrap();
        for l in BACKENDS {
            let code = generate(&p, l, Flavor::Hosted).unwrap();
            assert!(code.contains("f_main"), "{l:?}");
        }
        assert!(generate(&p, Lang::Rust, Flavor::Uefi).is_err());
        assert!(generate(&p, Lang::C, Flavor::Uefi).unwrap().contains("efi_main"));
    }

    #[test]
    fn mistakes_are_explained_with_a_line_number() {
        let e = |s: &str| parse(s).unwrap_err();
        assert!(e("fn main() { let x = 1 + \"a\" }").contains("Line 1"));
        assert!(e("fn main() { y = 2 }").contains("no variable called \"y\""));
        assert!(e("fn main() { let a = 1\nlet a = 2 }").contains("only once"));
        assert!(e("fn f() -> int { }\nfn main() {}").contains("must end with return"));
        assert!(e("fn f() {}").contains("starting point"));
        assert!(e("fn main() { if 1 { } }").contains("true/false"));
        assert!(e("fn main() { break }").contains("inside a loop"));
        assert!(e("fn main() { return\nprint(1) }").contains("never run"));
        assert!(e("fn main() { for i in 0..3 { i = 2 } }").contains("loop counter"));
        assert!(e("fn main() { print(\"é\") }").contains("English"));
        assert!(e("fn main() { nope(1) }").contains("no function called"));
    }

    #[test]
    fn the_examples_in_the_guide_are_valid() {
        // Windows may have turned the line breaks into \r\n.
        let doc = include_str!("../../docs/LANGUAGE.md").replace("\r\n", "\n");
        let mut n = 0;
        for block in doc.split("```").skip(1).step_by(2) {
            if block.starts_with("\nfn ") || block.starts_with("\nconst ") {
                // Snippets are checked inside a main() when they have none.
                let src = if block.contains("fn main") { block.to_string() } else { format!("{block}\nfn main() {{}}") };
                parse(&src).unwrap_or_else(|e| panic!("{e}\n{block}"));
                n += 1;
            }
        }
        assert!(n >= 3, "found {n} examples");
    }

    #[test]
    fn constants_are_replaced_and_checked() {
        parse("const A = 3\nconst B = -4\nconst T = \"x\"\nfn main() { print(A, B, T) }").unwrap();
        assert!(parse("const A = 1 + 2\nfn main() {}").is_err());
    }
}
