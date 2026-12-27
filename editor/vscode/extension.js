// The VS Code extension. `kolay lsp` does the real work, this starts it and connects the buttons.
const vscode = require("vscode");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { LanguageClient } = require("vscode-languageclient/node");

let client;

const NAME = process.platform === "win32" ? "kolay.exe" : "kolay";
const isFile = f => { try { return fs.statSync(f).isFile(); } catch { return false; } };

/** The `kolay` that terminals use, so that both always give the same answers. */
function installed() {
    // VS Code may still have the PATH from before Kolay was installed, so the folder of the installer is looked at too.
    const home = process.platform === "win32"
        ? process.env.LOCALAPPDATA && path.join(process.env.LOCALAPPDATA, "Programs", "Kolay")
        : path.join(os.homedir(), ".kolay", "bin");
    // A folder without a full path would depend on where VS Code was started.
    const dirs = [...(process.env.PATH ?? "").split(path.delimiter).map(d => d.replace(/^"|"$/g, "")), home].filter(d => d && path.isAbsolute(d));
    return dirs.map(d => path.join(d, NAME)).find(isFile);
}

/** The one in the settings, the installed one or the one inside the extension. Nothing if there is none. */
function program(context) {
    const own = vscode.workspace.getConfiguration("kolay").get("path");
    if (own) return own;
    const found = installed();
    if (found) return found;
    const exe = context.asAbsolutePath(path.join("bin", NAME));
    if (!isFile(exe)) return;
    // The permission to run can get lost while the package is unpacked.
    if (process.platform !== "win32") fs.chmodSync(exe, 0o755);
    return exe;
}

/** Only on systems for which there is no package with `kolay` inside */
async function missing() {
    const pick = await vscode.window.showWarningMessage("Kolay is not installed. Install it to see errors and to run programs.", "Install", "Try again");
    if (pick === "Install") {
        await vscode.env.openExternal(vscode.Uri.parse("https://kolaylang.com/download"));
        if (await vscode.window.showInformationMessage("Press this when Kolay is installed.", "Try again")) vscode.commands.executeCommand("kolay.restart");
    } else if (pick) vscode.commands.executeCommand("kolay.restart");
}

async function start(context) {
    const command = program(context);
    if (!command) { missing(); return; }
    client = new LanguageClient("kolay", "Kolay", { command, args: ["lsp"] }, {
        documentSelector: [{ language: "kolay", scheme: "file" }, { language: "kolay", scheme: "untitled" }],
    });
    try { await client.start(); }
    catch (e) { vscode.window.showErrorMessage(`kolay could not be started (${command}): ${e.message}`); }
}

/** Saves the open file and runs the command in the terminal below, in the folder of the file. */
async function run(context, name, args) {
    const doc = vscode.window.activeTextEditor?.document;
    if (!doc || doc.languageId !== "kolay") return;
    if (!vscode.workspace.isTrusted) return vscode.window.showWarningMessage("Trust this folder first to run programs.");
    if (doc.isUntitled) return vscode.window.showWarningMessage("Save the file first.");
    const command = program(context);
    if (!command) return missing();
    if (!await doc.save()) return;
    const file = doc.uri.fsPath;
    const task = new vscode.Task({ type: "kolay", name }, vscode.TaskScope.Workspace, name, "kolay",
        new vscode.ProcessExecution(command, args(path.basename(file)), { cwd: path.dirname(file) }));
    task.presentationOptions = { reveal: vscode.TaskRevealKind.Always, clear: true, echo: false, panel: vscode.TaskPanelKind.Shared };
    await vscode.tasks.executeTask(task);
}

exports.activate = async context => {
    const add = (id, f) => context.subscriptions.push(vscode.commands.registerCommand(id, f));
    add("kolay.run", () => run(context, "Run", f => ["run", f]));
    add("kolay.test", () => run(context, "Tests", f => ["test", f]));
    add("kolay.build", () => run(context, "Build", f => ["build", f]));
    add("kolay.restart", async () => { await client?.dispose().catch(() => {}); client = undefined; await start(context); });
    context.subscriptions.push(vscode.workspace.onDidChangeConfiguration(e => { if (e.affectsConfiguration("kolay.path")) vscode.commands.executeCommand("kolay.restart"); }));
    await start(context);
};

exports.deactivate = () => client?.dispose();
