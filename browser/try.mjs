// Runs a file with kolay.js and kolay.wasm in Node, for the tests: node try.mjs kolay.wasm main.kly
import { readFileSync, writeSync } from "node:fs";
const [wasm, main] = process.argv.slice(2);
globalThis.self = { location: "file:///" };
globalThis.fetch = async () => ({ ok: true, headers: new Headers(), arrayBuffer: async () => readFileSync(wasm) });
globalThis.postMessage = m => {
  if (m.out !== undefined) writeSync(1, m.out);
  if (m.err !== undefined) writeSync(2, m.err);
  if (m.problems) writeSync(1, JSON.stringify(m.problems));
  if (m.done) { if (process.env.WHY) writeSync(2, `${m.done.why} ${Math.round(m.done.ms)} ms\n`); process.exit(m.done.why === "finished" ? 0 : 1); }
  if (m.lost) { writeSync(2, "kolay.wasm was not loaded\n"); process.exit(3); }
};
new Function(readFileSync(new URL("kolay.js", import.meta.url), "utf8"))();
self.onmessage({ data: { code: readFileSync(main, "utf8") } });
