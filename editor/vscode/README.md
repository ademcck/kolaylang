# Kolay for VS Code

- Colors
- Shows errors while you type and applies ready fixes with `Ctrl+.`
- Shows the type and description of a name when you hover over it
- `F12` goes to the definition, `Shift+F12` lists where it is used
- Suggests what can be written after a dot
- Tidies up spaces and indentation when you save
- The triangle at the top right or `Ctrl+F5` runs the program, and the menu next to it has tests and building

The `kolay` program is inside the extension, there is nothing else to install. To use one you built yourself, write its path in the `kolay.path` setting.

## Building the extension

Needs Node.js. In this folder:

```
npm install
sh package.sh ../../target/release/kolay linux-x64
```

This writes `editor/kolay-linux-x64.vsix`. On Windows use `kolay.exe` and `win32-x64`, then double-click `editor\install.cmd`.
