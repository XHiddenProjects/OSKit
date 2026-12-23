# The OSKit language (OSL)

OSL is a small programming language built into OSKit. You write a program **once**
and OSKit turns it into **C, C++, Rust, Go or Zig**, then compiles it with whichever
compiler you have installed. The same program runs the same way everywhere: inside a
Linux system OSKit builds, or as the boot program of your own kernel.

* File ending: `.osl` (inside OSKit you just pick **OSKit language (OSL)** on the Code page).
* One entry point: `fn main() { ... }`.
* Made to be learned in an afternoon: three kinds of values, a handful of statements.

OSL is **not** OSKit Script. OSKit Script (System page) is the tiny language for the kernel's
*commands* (`sum 5`). OSL is for whole programs.

## A first program

```
fn main() {
    print("Hello from my own kernel!")
}
```

Press **Show it as C, C++, Rust, Go or Zig** on the Code page to see the generated code and copy it.

## Values

| Type   | Examples            | Notes |
|--------|---------------------|-------|
| `int`  | `0`, `42`, `-7`     | 64 bit. Arithmetic **wraps around** on overflow (same in every language). |
| `bool` | `true`, `false`     | |
| `text` | `"hello"`, `"a\n"`  | Plain English letters, digits and symbols (ASCII). Text never changes in place; `+` makes a new one. Escapes: `\n \t \r \0 \\ \"`. |

## Programs, functions and constants

```
const LIMIT = 10                  // a number, text or true/false

fn add(a: int, b: int) -> int {   // parameters need types; -> says what comes back
    return a + b
}

fn greet(name: text) {            // no -> means "gives back nothing"
    print("Hello,", name)
}

fn main() {
    greet("world")
    print(add(2, LIMIT))
}
```

* Functions can call each other in any order, including themselves.
* A function that gives back a value must end with `return` (or an `if / else` where every part returns).
* Code after `return`, `break` or `continue` in the same block is an error (it could never run).

## Variables

```
let x = 5        // creates x; the type comes from the value
x = x + 1
x += 2           // also -=  *=  /=  %=
```

A name can be used **only once** inside a function (parameters and loop counters count).
This keeps the program valid in languages that forbid hiding names, such as Zig.

## Decisions and loops

```
if a < b {
    print("smaller")
} else if a == b {
    print("same")
} else {
    print("bigger")
}

while x < 100 { x *= 2 }
```

Friendlier loops and conditions (they become plain loops and ifs in every target language):

```
loop { if done() { break } }     // forever, until break
until x > 100 { x *= 2 }         // while NOT
repeat 3 { print("hi") }        // exactly 3 times
unless x == 0 { print(x) }       // if NOT

for i in 0..5 {          // 0, 1, 2, 3, 4  (the end is not included)
    if i == 2 { continue }
    if i == 4 { break }
    print(i)
}
```

`for` counters cannot be changed inside the loop. Conditions must be `bool` (no "0 is false").

## Operators

| Kind        | Operators |
|-------------|-----------|
| Maths       | `+ - * / %` on `int` (division rounds toward zero, `%` keeps the sign of the left side) |
| Join text   | `text + text` (use `str(n)` to turn a number into text) |
| Compare     | `== != < <= > >=` (`<` and friends: numbers only; `==` and `!=` also for text and bool) |
| Logic       | `&& || !` (the right side is skipped when not needed) |

Dividing by zero stops the program with `division by zero` and exit code 1, in every language.

## Built-in functions

| Function | Result |
|----------|--------|
| `print(a, b, ...)` | shows the values separated by spaces, then a new line (`print()` is just a new line) |
| `write(a, b, ...)` | shows the values with no spaces and no new line |
| `len(t)` | number of characters |
| `str(n)` | a number or bool as text |
| `int(t)` | text to number: optional `-` or `+`, then digits; stops at the first other character; `0` if there are none |
| `substr(t, start, count)` | part of a text; out-of-range values are trimmed, never an error |
| `contains(t, part)` | `true` if `part` appears in `t` (an empty part always does) |
| `at(t, i)` | character code at position `i` (0 if outside) |
| `chr(n)` | one-character text from a code (0 to 127) |
| `input()` | reads a line typed by the user (without the line break) |
| `arg(i)` / `argc()` | command-line words of a Linux program (`arg(1)` is the first); in a boot program there are none |
| `exit(code)` | stops the program |

## Where it runs

| Used for | Turned into | Notes |
|----------|-------------|-------|
| A program inside your **Linux** system | C, Rust, Go, C++ or Zig (first installed compiler wins, in that order) | static program placed in `/bin` |
| Your own **boot program / kernel** | C or C++ for UEFI (needs clang and lld) | no library at all: output and keyboard go straight to the firmware console; text memory is a fixed 256 KB area; `exit` returns to OSKit |

The generated code is plain and readable. Nothing from the OSL source (names, texts) can add compiler
options: compilers run with the same fixed options as any other language, with a time limit.

## What is the same everywhere (and tested)

OSKit has an automated test that builds one program with every installed language and checks that the output,
exit code and error message are identical, including: wrap-around arithmetic, `-5 / 2`, `-5 % 3`, text clamping,
`int()` parsing, comparisons, `break` / `continue`, and division by zero. At the time of writing it ran with
C, C++, Rust and Go. The Zig output follows the same rules but has **not** been compiled in OSKit's own tests yet
(Zig was not available there); please report a problem if a Zig version rejects the generated code.

## Limits (on purpose, for now)

* No lists, structs or files; only `int`, `bool`, `text`.
* Text is ASCII only. Accents and emoji are refused with a clear message.
* Text memory is never freed (fine for programs that start, work and finish). In a boot program it is a fixed area.
* A statement that starts with `-` or `(` on a new line would be read as continuing the line before it. Put it in a variable first.
* Zig and Go output are for Linux programs; boot programs use C or C++.

## Error messages

Mistakes are explained with a line number, for example:

```
Line 4: text can only be joined with text. Use str(number) to turn a number into text.
Line 9: the name "total" is already used here. Every variable name can be used only once in a function.
Line 12: the function "fib" must end with return (or an if/else where every part returns).
```

## Using OSL outside the app

```
oskit build my.oskit out.img
```

builds a recipe that contains OSL code like any other. Imported recipes containing code still need your approval
(`--trust-code`).

## A bigger example

```
const NAMES = "ada bob eve"

fn is_vowel(c: int) -> bool {
    return c == 97 || c == 101 || c == 105 || c == 111 || c == 117
}

fn count_vowels(s: text) -> int {
    let n = 0
    for i in 0..len(s) {
        if is_vowel(at(s, i)) { n += 1 }
    }
    return n
}

fn main() {
    print("Names:", NAMES)
    print("Vowels:", count_vowels(NAMES))
    write("Your name? ")
    let me = input()
    print("Hello,", me + "!", "(" + str(len(me)) + " letters)")
}
```
