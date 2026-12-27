# Taking part

Reports, ideas and code are welcome.

## Something does not work

Open an issue with the shortest program that shows it, what you expected, what happened, and the output of `kolay --version`. If the compiler says "this is a bug in the compiler", it always is one, please report it.

If the mistake lets a program or a package do something it must not be able to do, such as reaching files without permission, do not write about it in public. Use "Report a vulnerability" in the Security tab.

## An idea

Open an issue first and show the code you would like to write. Before something is added, these are asked:

1. Can a library do it? Libraries come before new syntax.
2. Is there already a way? A second way to write the same thing needs a good reason.
3. Does it keep the promises? Errors are not hidden, and there are no memory errors and no data races outside `unsafe`.
4. Does a beginner still understand the program?

## Changing the code

You need [Rust](https://rustup.rs) and Python. The table in the [README](README.md#developing) shows where things are.

```sh
cargo build
python tests/run.py target/debug/kolay
```

`python tests/install.py target/debug/kolay` tries installing, updating and removing in a folder of its own. On Windows it runs only on GitHub.

The tests run all programs in `tests`, and the examples in the README and in the guide. The start of `tests/run.py` explains each folder. After you changed a message or the libraries, `ACCEPT=1 python tests/run.py target/debug/kolay` writes the new answers down. Look at the diff before you commit it.

- Every change of behavior comes with a test: a program in `tests/pass`, or in `tests/errors` if the compiler should refuse it.
- What people see is described in `docs`. `docs/library.md` is written by the tests from the `///` lines in `src/std`.
- An error message says what is wrong and what to do, in simple words.
- After a change of the packages in `Cargo.toml`, run `python licenses.py`.
- Everything in this repository is written in English.

What you contribute is under both licenses of the project, unless you say otherwise.

## Making a release

Change the version in `Cargo.toml` and `editor/vscode/package.json`, write the changes at the top of `CHANGELOG.md`, and push a tag such as `v0.8.0`. The files to download, also the installer, are built, tested and added on their own.

When the release is there, start the `publish` workflow with the same tag. It puts the VS Code extension into the Marketplace.

## The VS Code extension

It needs Node.js 22. In `editor/vscode`:

```
npm install
sh package.sh ../../target/release/kolay linux-x64
```

This writes `editor/kolay-linux-x64.vsix`. On Windows use `kolay.exe` and `win32-x64`, then double-click `editor\install.cmd`. Without arguments `package.sh` writes `kolay-any.vsix`, which has no `kolay` inside and uses the installed one.
