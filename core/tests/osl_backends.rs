//! One OSL program, every available compiler: all must print exactly the same.
use oskit_core::osl::{self, Flavor, BACKENDS, SAMPLE};
use oskit_core::recipe::Lang;
use std::path::Path;
use std::process::Command;

const EDGE: &str = r#"
const BIG = 9223372036854775807
fn gcd(a: int, b: int) -> int {
    while b != 0 {
        let t = a % b
        a = b
        b = t
    }
    return a
}
fn shout(s: text) -> text {
    let r = ""
    for i in 0..len(s) {
        r = r + chr(at(s, i) - 32)
    }
    return r
}
fn main() {
    print(BIG + 1, -BIG - 2, 5 / -2, -5 / 2, -5 % 3, 5 % -3)
    print(gcd(48, 18), shout("abc"), substr("hello", -3, 99), substr("hello", 1, 2), "[" + substr("hi", 5, 1) + "]")
    print(int("  7"), int("-12abc"), int("+5"), str(true), str(-3) + "!", "a" == "a", "a" != "b", "b" == "")
    let n = 0
    for i in 0..10 {
        if i % 2 == 0 { continue }
        if i > 7 { break }
        n += i
    }
    write("n=", n, "\n")
    let ok = n == 16 && !(n < 3) || false
    print(ok, contains("kernel", "ern"), contains("kernel", ""), contains("a", "kernel"), at("A", 5), len(""))
    print(argc(), "[" + arg(1) + "]")
    print()
    let z = n - 16
    print(10 / z)
}
"#;

fn have(tool: &str) -> bool {
    Command::new(tool).arg("--version").output().is_ok_and(|o| o.status.success()) || Command::new(tool).arg("version").output().is_ok_and(|o| o.status.success())
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let o = cmd.output().map_err(|e| e.to_string())?;
    if o.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&o.stderr).into_owned()) }
}

/// Builds with one language's compiler and returns (stdout, stderr, exit code).
fn build_and_run(lang: Lang, code: &str, dir: &Path) -> Option<(String, String, i32)> {
    let bin = dir.join("prog");
    let (file, tool) = match lang {
        Lang::C => ("m.c", "gcc"),
        Lang::Cpp => ("m.cpp", "g++"),
        Lang::Rust => ("m.rs", "rustc"),
        Lang::Go => ("m.go", "go"),
        Lang::Zig => ("m.zig", "zig"),
        _ => return None,
    };
    if !have(tool) {
        eprintln!("skipping {lang:?}: {tool} is not installed");
        return None;
    }
    std::fs::write(dir.join(file), code).unwrap();
    let r = match lang {
        Lang::C | Lang::Cpp => run(Command::new(tool).current_dir(dir).args(["-Wall", "-Wno-unused-function", "-Werror", "-O1", file, "-o"]).arg(&bin)),
        Lang::Rust => run(Command::new(tool).current_dir(dir).args(["--edition", "2021", "-O", file, "-o"]).arg(&bin)),
        Lang::Go => run(Command::new(tool).current_dir(dir).env("GOFLAGS", "-mod=mod").args(["build", "-o"]).arg(&bin).arg(file)),
        Lang::Zig => run(Command::new(tool).current_dir(dir).args(["build-exe", file, &format!("-femit-bin={}", bin.display())])),
        _ => unreachable!(),
    };
    if let Err(e) = r {
        panic!("{lang:?} could not compile the generated code:\n{e}\n---\n{code}");
    }
    let o = Command::new(&bin).arg("first").current_dir(dir).output().unwrap();
    Some((String::from_utf8_lossy(&o.stdout).replace("\r\n", "\n"), String::from_utf8_lossy(&o.stderr).into_owned(), o.status.code().unwrap_or(-1)))
}

static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn check(source: &str, expect_out: &str, expect_code: i32, expect_err: &str) {
    let program = osl::parse(source).unwrap();
    let mut done = 0;
    for lang in BACKENDS {
        let code = osl::generate(&program, lang, Flavor::Hosted).unwrap();
        let dir = std::env::temp_dir().join(format!("osl-test-{}-{}-{lang:?}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        std::fs::create_dir_all(&dir).unwrap();
        if let Some((out, err, status)) = build_and_run(lang, &code, &dir) {
            assert_eq!(out, expect_out, "{lang:?} printed something different");
            assert_eq!(status, expect_code, "{lang:?} exit code");
            assert!(err.contains(expect_err), "{lang:?} stderr: {err}");
            done += 1;
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    eprintln!("{done} language(s) checked");
}

#[test]
fn the_sample_prints_the_same_everywhere() {
    check(
        SAMPLE,
        "Hello from OSL!\nSum of the first ten Fibonacci numbers: 143\n143 is odd true\nKERNEL\nern 84 3 -1 true\n",
        0,
        "",
    );
}

#[test]
fn edge_cases_behave_the_same_everywhere() {
    check(
        EDGE,
        "-9223372036854775808 9223372036854775807 -2 -2 -2 2\n6 ABC hello el []\n0 -12 5 true -3! true true false\nn=16\ntrue true true false 0 0\n1 [first]\n\n",
        1,
        "division by zero",
    );
}
