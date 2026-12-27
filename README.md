<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/logo-dark.svg">
  <img alt="" src="docs/images/logo.svg" width="96">
</picture>

# Kolay

**A programming language that is short to write, fast to run and hard to break.**

*Kolay* means "easy" in Turkish.

[Learn Kolay](docs/guide.md) · [Libraries](docs/library.md) · [Language reference](docs/language.md) · [Examples](examples) · [For AI tools](docs/llm.md)

</div>

```rust
struct Student { name: str, grades: List<int> = [] }

let students = [Student(name: "Ada", grades: [90, 85, 100]), Student(name: "Bob", grades: [40, 55])]

for s in students {
    let average = s.grades.average()
    let result = if average >= 60.0 { "passed" } else { "failed" }
    print("{s.name} {result} with {average.round(1)}")
}
// -> Ada passed with 91.7
// -> Bob failed with 47.5
```

- **Short, but never by force.** Write it in one line or step by step, both are correct.
- **Safe.** No null, no forgotten errors, no data races. This is checked before the program runs.
- **Fast.** Compiles to machine code. No garbage collector and no virtual machine.
- **Batteries included.** Web requests, html, databases, a real browser, encryption, dates and [much more](docs/library.md), without installing anything.
- **Careful with strangers.** A package cannot touch your files or the internet unless you allow it.
- **Clear.** Error messages say what to do, for people and, with `--json`, for editors and AI tools.

> Kolay is young. The language can still change, so do not build something important on it yet.

## Speed

The same eight programs in five languages:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/speed-dark.svg">
  <img alt="Time to finish of eight programs in Kolay, Rust, Go, JavaScript and Python. The numbers are in the table below." src="docs/images/speed-light.svg">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/memory-dark.svg">
  <img alt="Most memory used by four programs in Kolay, Rust, Go, JavaScript and Python" src="docs/images/memory-light.svg">
</picture>

<details>
<summary>The numbers and how they were measured</summary>

| | Kolay | Rust | Go | JavaScript | Python |
|---|---:|---:|---:|---:|---:|
| Function calls | **138 ms** | 101 ms | 161 ms | 317 ms | 3.25 s |
| Loops and math | **263 ms** | 147 ms | 224 ms | 1.25 s | 7.02 s |
| Lists | **29 ms** | 19 ms | 37 ms | 222 ms | 623 ms |
| Decimal math | **43 ms** | 58 ms | 30 ms | 72 ms | 910 ms |
| Text and Map | **123 ms** | 142 ms | 190 ms | 166 ms | 639 ms |
| Sorting | **48 ms** | 60 ms | 220 ms | 614 ms | 1.02 s |
| All cores | **80 ms** | 78 ms | 102 ms | 132 ms | 2.51 s |
| Startup | **2.9 ms** | 1.2 ms | 1.1 ms | 20 ms | 11 ms |

Best of several runs, December 2026, on a Linux server with 4 cores. Startup is included in every number. Versions: Kolay 0.7, Rust 1.100 (`-O`), Go 1.27, Node.js 22, Python 3.13. Kolay needs about 10 MB from the start because its runtime is inside every program.

These are small programs that measure one thing each, and a real program can behave differently. The code is in [bench](bench). Try it on your own computer with `python bench/run.py`.

</details>

## How it compares

| | Kolay | Python | Go | Rust |
|---|---|---|---|---|
| Runs as | machine code | interpreted | machine code | machine code |
| Memory is cleaned up by | ownership | garbage collector | garbage collector | ownership |
| Missing values are checked before running | yes | with extra tools | no | yes |
| Forgetting an error | does not compile | stops the program later | possible | gives a warning |
| Data races | do not compile | possible | possible | do not compile |
| Lifetimes to write | none | none | none | sometimes |
| Packages need permission for files and internet | yes | no | no | no |
| Html, SQLite and browser control built in | yes | SQLite | no | no |
| Age and number of packages | brand new | huge | large | large |

## A taste

Titles of the links on a web page:

```rust
let page = html.parse(http.get("https://example.com")?.body)
for link in page.select("a") { print(link.text()) }
```

A web server:

```rust
http.serve(8080, req => "Hello {req.query("name") or "guest"}")?
```

A database, where the value can never break the query:

```rust
struct User { name: str, age: int }

let db = sqlite.open(":memory:")?
db.run("create table users (name text, age int)")?
db.insert("users", User(name: "Ada", age: 36))?

let limit = 18
let adults: List<User> = db.query("select * from users where age >= {limit}")?
print(adults.map(u => u.name))   // -> ["Ada"]
```

All cores at once:

```rust
print((1..=4).map(n => n * 1_000).parallel_map(n => (0..n).sum()).sum())   // -> 14995000
```

The [guide](docs/guide.md) teaches the whole language step by step.

**Writing Kolay with an AI tool:** models do not know this language yet. Give them [docs/llm.md](docs/llm.md), one file with the whole language, the usual mistakes and all functions.

## Install

**Windows:** download [kolay-windows-x64-setup.exe](https://github.com/ademcck/kolaylang/releases/latest/download/kolay-windows-x64-setup.exe) and open it, or write this in PowerShell:

```powershell
irm https://kolaylang.com/install.ps1 | iex
```

**Linux and macOS:**

```sh
curl -fsSL https://kolaylang.com/install.sh | sh
```

Then `kolay` works in every folder of a new terminal. No administrator is needed, because it is installed only for you: in `%LOCALAPPDATA%\Programs\Kolay` on Windows and in `~/.kolay/bin` elsewhere.

| | |
|---|---|
| `kolay upgrade` | gets the newest version |
| `kolay uninstall` | removes it, on Windows the settings under "Installed apps" do the same |

The installer is not signed yet, so Windows may warn about an unknown publisher when you open a downloaded file. The command in PowerShell does not bring up this warning.

**Without installing:** Kolay is a single program of about 18 MB and needs nothing else. The [releases](../../releases) have it packed for every system, together with the VS Code extension. Unpack it where you want to keep it, and `kolay setup` puts that folder on the PATH.

**From source** with [Rust](https://rustup.rs): `cargo build --release` writes `target/release/kolay` (`kolay.exe` on Windows).

## Use

```
kolay new hello                      a new project folder
kolay run                            compiles and runs the project in this folder
kolay run examples/todo.kly          runs a single file
kolay test examples/grades.kly       runs the 'test' blocks
kolay check examples/bad.kly         finds errors without running, --json for tools
kolay fmt examples/todo.kly          tidies up spacing
kolay build examples/shop.kly        makes a program file that works on its own
kolay add name                       adds an approved package by its name
kolay doc html                       explains a library, without a name it lists all
```

**Editors:** the [VS Code extension](editor/vscode) has colors, errors while typing, completion, go to definition, formatting and a run button. Other editors can use the same information through `kolay lsp`.

**Packages:** `kolay add kanat` adds a package by its name, every version of it was approved. `kolay add owner/repo` takes any GitHub repository with a `lib.kly` file at its root and warns that nobody has checked it. A package can only compute, everything else has to be allowed: `kolay add someone/weather --allow net`. Permissions limit what a package can reach, they do not prove that it is correct. See [the details](docs/language.md#package-permissions).

All projects share one folder for downloaded packages, and every version is kept there once: `%LOCALAPPDATA%\kolay\packages` on Windows, `~/.cache/kolay/packages` elsewhere. A project only holds `kolay.toml` and `kolay.lock`. `kolay list` shows what it uses and where that is.

## Limits of this version

- A trait has no type parameters of its own.
- The http server speaks HTTP/1.1 and opens only on your own computer unless `host: "0.0.0.0"` is given. Request bodies are limited to 10 MB.
- The output of other programs is kept in memory as a whole, reading it line by line is not possible yet.
- C structs, C functions with a variable number of values and passing functions to C are missing.
- `kolay build` makes programs for the system it runs on. They are about 18 MB because they carry the whole runtime.
- Packages from private repositories are not supported.

## Developing

How to take part is in [CONTRIBUTING.md](CONTRIBUTING.md), what changed in [CHANGELOG.md](CHANGELOG.md).

| Place | What it does |
|---|---|
| `src/lexer.rs`, `parser.rs`, `ast.rs` | read the text and build the syntax tree |
| `src/lower.rs` | checks types and produces the intermediate code (MIR) |
| `src/mir.rs` | defines the intermediate code |
| `src/moves.rs` | catches the use of values that were given away |
| `src/loops.rs`, `codegen.rs` | find what can be read once per loop, produce machine code with Cranelift |
| `src/image.rs`, `trace.rs` | load the machine code into memory or write it for `kolay build`, show the way to a crash |
| `src/runtime.rs`, `tasks.rs`, `json.rs`, `net.rs`, `process.rs`, `ffi.rs` | what running programs use |
| `src/std` | the standard library as programs see it, written in Kolay |
| `src/libs`, `native.rs` | the Rust code under it, and the bridge between the two |
| `src/docs.rs` | `kolay doc`, which reads the `///` lines in `src/std` |
| `src/packs.rs` | packages and permissions |
| `src/fmt.rs`, `lsp.rs`, `ide.rs`, `diag.rs`, `setup.rs` | formatter, editors, error messages, installing and updating |
| `install` | the installer for Windows and the scripts behind the one-line commands |
| `editor/vscode` | the VS Code extension |

`python bench/run.py` measures the speed, and `--charts` draws the pictures above again.

## License

Free for everyone, also for companies. You can choose between the [MIT license](LICENSE-MIT) and the [Apache License 2.0](LICENSE-APACHE). What you write in Kolay belongs to you. The licenses of the packages Kolay is made with are in [THIRD-PARTY.txt](THIRD-PARTY.txt), and `kolay licenses` shows them.

Unless you say otherwise, anything you contribute is under both licenses as well.

Developed with the help of [Claude Code](https://claude.com/claude-code).
