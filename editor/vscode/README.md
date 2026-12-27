# Kolay for VS Code

Everything for writing [Kolay](https://kolaylang.com), a programming language that is short to write, fast to run and hard to break. *Kolay* means "easy" in Turkish.

![A Kolay program with an error message under the mouse and its output in the terminal](https://raw.githubusercontent.com/ademcck/kolaylang/main/docs/images/vscode.png)

- **Errors while you type**, with ready fixes on `Ctrl+.`
- **Suggestions** for what can be written after a dot
- **Types and descriptions** when you hover over a name
- **Go to the definition** with `F12`, and `Shift+F12` lists where a name is used
- **Run** with the triangle at the top right or `Ctrl+F5`, and the menu next to it has tests and building
- **Tidy code:** spaces and indentation are put right when you save
- **Colors**, also for Kolay code in Markdown files

## Start

Install the extension, make a file called `hello.kly`, write this and press `Ctrl+F5` (`Cmd+F5` on a Mac):

```
let names = ["Ada", "Bob"]
for name in names { print("Hello {name}") }
```

On Windows and Linux (x64), Linux (ARM64) and Macs with Apple silicon there is nothing else to install, because the `kolay` program is inside the extension. To use `kolay` in terminals too, or on another system, [install it](https://kolaylang.com/download).

An installed `kolay` is used before the one inside the extension, so the editor and your terminal always agree. To use a certain one, write its path in the `kolay.path` setting.

## Learn more

[Guide](https://github.com/ademcck/kolaylang/blob/main/docs/guide.md) · [Libraries](https://github.com/ademcck/kolaylang/blob/main/docs/library.md) · [Examples](https://github.com/ademcck/kolaylang/tree/main/examples) · [Report a problem](https://github.com/ademcck/kolaylang/issues)

Kolay is young and the language can still change. How to build this extension is in [CONTRIBUTING.md](https://github.com/ademcck/kolaylang/blob/main/CONTRIBUTING.md).
