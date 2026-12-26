// The VS Code extension. `kolay lsp` does the real work, this starts it and connects the buttons.
const vscode = require("vscode");
const fs = require("fs");
const path = require("path");
const { LanguageClient } = require("vscode-languageclient/node");

let client;

function program(context) {
    const own = vscode.workspace.getConfiguration("kolay").get("path");
    if (own) return own;
    const exe = context.asAbsolutePath(path.join("bin", process.platform === "win32" ? "kolay.exe" : "kolay"));
    // The permission to run can get lost while the package is unpacked.
    if (process.platform !== "win32" && fs.existsSync(exe)) fs.chmodSync(exe, 0o755);
    return exe;
}

async function start(context) {
    const command = program(context);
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
    if (!await doc.save()) return;
    const file = doc.uri.fsPath;
    const task = new vscode.Task({ type: "kolay", name }, vscode.TaskScope.Workspace, name, "kolay",
        new vscode.ProcessExecution(program(context), args(path.basename(file)), { cwd: path.dirname(file) }));
    task.presentationOptions = { reveal: vscode.TaskRevealKind.Always, clear: true, echo: false, panel: vscode.TaskPanelKind.Shared };
    await vscode.tasks.executeTask(task);
}

exports.activate = async context => {
    const add = (id, f) => context.subscriptions.push(vscode.commands.registerCommand(id, f));
    add("kolay.run", () => run(context, "Run", f => ["run", f]));
    add("kolay.test", () => run(context, "Tests", f => ["test", f]));
    add("kolay.build", () => run(context, "Build", f => ["build", f]));
    add("kolay.restart", async () => { await client?.dispose(); await start(context); });
    context.subscriptions.push(vscode.workspace.onDidChangeConfiguration(e => { if (e.affectsConfiguration("kolay.path")) vscode.commands.executeCommand("kolay.restart"); }));
    await start(context);
};

exports.deactivate = () => client?.dispose();
