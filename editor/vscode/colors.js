// Tries the color rules: node colors.js file.kly
const fs = require("fs"), onig = require("vscode-oniguruma"), tm = require("vscode-textmate");
(async () => {
    await onig.loadWASM(fs.readFileSync(require.resolve("vscode-oniguruma/release/onig.wasm")).buffer);
    const reg = new tm.Registry({ onigLib: { createOnigScanner: p => new onig.OnigScanner(p), createOnigString: s => new onig.OnigString(s) }, loadGrammar: async () => tm.parseRawGrammar(fs.readFileSync(`${__dirname}/syntaxes/kolay.tmLanguage.json`, "utf8"), "kolay.json") });
    const g = await reg.loadGrammar("source.kolay");
    let state = tm.INITIAL;
    for (const line of fs.readFileSync(process.argv[2], "utf8").split("\n")) {
        const r = g.tokenizeLine(line, state); state = r.ruleStack;
        console.log(line); for (const t of r.tokens) { const s = line.slice(t.startIndex, t.endIndex).trim(); if (s) console.log("   ", s, "→", t.scopes.slice(1).join(" ") || "-"); }
    }
})();
