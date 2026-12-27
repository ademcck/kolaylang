# Changes

## 0.12.0

**Language**

- An item found in a list or a map can be looked at without copying it, also when it has lists inside: `if let u = users.find(u => u.id == 7) { ... }`, `users.first()?.name`, `match m.get(key) { ... }`. Before, `first`, `last`, `find` and `get` did not compile for such items. `.clone()` after them gives a copy.
- A file with only a `fn main()` that nothing calls is an error now, with the way to write it. Before, it ran and did nothing.
- `--help` shows the `///` lines above the type that is given to `cli.parse`.

**Corrections**

- The compiler now stops programs that used a value after it was cleaned up in these cases: a list is moved while `if let` or `match` looks into one of its items, and a call that is given an item of a list together with the list itself (`f(users[0], users)` where the second is `take`, or where an `if` or `match` among the arguments changes or moves the list).
- Methods work directly on `int(b)` when `b` is a `byte`: `int(b).bit_xor(1)`.

## 0.11.0

**Libraries**

- `sql.Query`, for packages that talk to a database. A function that takes one gets the text of a query and its values apart, as `sqlite` always did, so a value can never change the meaning of a query. A text made elsewhere does not compile there.
- `json.schema(User)` describes the form of a type as a json schema, with its `///` lines. In a function with `<T>`, `json.schema(T)` works too.
- `encrypt` on a connection of `net` starts the encryption later, for protocols that begin with a few plain words (STARTTLS).
- `sql` is now the name of a library, so a file of your own named `sql.kly` has to be renamed.

## 0.10.0

**Installing**

- An installer for Windows, `kolay-windows-x64-setup.exe`. It needs no administrator, puts `kolay` on the PATH and can be removed in the settings of Windows.
- One command installs Kolay in a terminal: `irm https://kolaylang.com/install.ps1 | iex` on Windows, `curl -fsSL https://kolaylang.com/install.sh | sh` on Linux and macOS.
- `kolay upgrade` gets the newest version of Kolay, `kolay uninstall` removes it.
- `kolay setup` now changes the PATH on Linux and macOS too, and puts its folder before other places with a `kolay`. `kolay setup --remove` undoes it.

**Packages**

- `kolay list` shows the packages of a project, what they may do and where they are.
- `kolay install` downloads packages again whose files were changed or deleted.
- Large packages have more time to arrive on a slow connection.

**VS Code**

- The extension uses the installed `kolay`, and the one inside it only if there is none. So the editor and the terminal agree.
- `kolay-vscode-any.vsix` is for systems that have no ready file. It has no `kolay` inside, and tells where to get it if it is not installed.

## 0.9.0

**Language**

- A block after `or`: `let n = text.to_int() or { ... }`. Its last line is the value, or it leaves with `continue`, `return` and the like.
- `{}` in text stays as it is, so `"{}"` is empty json.
- `or stop("...")` works for every type.

**Libraries**

- **Changed:** `address()` of a connection now has the port too, `127.0.0.1:50312`, so that it tells two connections from one computer apart. It is still known after the other side has left. `host()` gives the address alone.

**Tools**

- Packages have short names: `kolay add kanat`. A name stands for a GitHub repository in the list of kolaylang.com, and only versions that were approved there can be added.
- `kolay add owner/repo` still takes any repository, but it warns that nobody has checked it.
- A version that turns out to be harmful can be blocked. It is not downloaded any more, and `kolay add`, `update` and `install` warn the projects that have it.
- `kolay inspect owner/repo` shows the versions of a package and what they ask for.
- `kolay run file.kly -- args` is the same as `kolay run file.kly args`.
- Clearer errors for `mut` before a field and for comparing a result with `none`.
- The guide for language models explains what models got wrong in a first trial.

## 0.8.0

**Language**

- Types can contain themselves, such as trees and nested comments.
- A trait can be used as a type: `List<Shape>` holds different shapes.
- `Set`, and Map keys of `bool`, `byte`, tuples, structs and enums.
- Branches of `if` and `match` with several lines give the value of their last line.
- `?` and `fail` work in the short functions given to `map`, `filter` and the like.
- `if let x = a && x > 5 && let y = b`, `if let mut`, and the same with `while`.
- `list[1..3]`, `(0..10).step(2)`, `(0..10).reversed()`.
- A program that stops shows which functions led there.

**Libraries**

- Encrypted servers: `certificate:` for `http.serve`, `ws.serve` and `net.listen`.
- `trust:` for `net.connect` and `ws.connect`, for servers with a certificate of their own.
- Connections through a file on Linux and Mac: `net.listen_file`, `net.connect_file`.

**Tools**

- Ready downloads for Windows, Linux and Mac.
- `kolay licenses` shows the licenses of what Kolay is made with.
