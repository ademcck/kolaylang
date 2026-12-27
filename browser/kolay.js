// Runs Kolay programs in a worker of a web page. Start it with new Worker("kolay.js"), kolay.wasm lies beside it.
//
// It takes {code} and answers with these, the last one is always `done`:
//   {out: "text"}        what the program prints
//   {err: "text"}        what went wrong while it ran
//   {problems: [...]}    what is wrong in the code, the same list as `kolay check --json`
//   {done: {why, ms}}    why: finished, failed, problems, memory or output
// It says {ready: true} once Kolay is loaded. A program that never ends is stopped by ending the worker.
"use strict";
const OUTPUT = 64 * 1024;
const file = fetch(new URL("kolay.wasm", self.location)).then(async r => {
  if (!r.ok) throw new Error(`kolay.wasm: ${r.status}`);
  return r.headers.get("Content-Type") === "application/wasm" ? WebAssembly.compileStreaming(r) : WebAssembly.compile(await r.arrayBuffer());
});
file.then(() => postMessage({ ready: true }), () => postMessage({ lost: true }));

/** Ends the program from the inside, no matter how deep it is. */
class End extends Error { constructor(why) { super(why); this.why = why; } }

/** Text on its way to the page. The first pieces go at once, later ones are gathered so that the page keeps up. */
function sender() {
  let left = OUTPUT, sent = 0, last = 0, waiting = { kind: "", text: "" };
  const readers = { out: new TextDecoder(), err: new TextDecoder() };
  const flush = () => { if (waiting.text) postMessage({ [waiting.kind]: waiting.text }); waiting.text = ""; last = performance.now(); };
  const write = (kind, bytes) => {
    const part = bytes.subarray(0, Math.max(left, 0));
    left -= bytes.length;
    if (kind !== waiting.kind) { flush(); waiting.kind = kind; }
    waiting.text += readers[kind].decode(part, { stream: true });
    if (left < 0) { flush(); throw new End("output"); }
    if (sent++ < 100 || performance.now() - last > 30) flush();
  };
  return { write, flush };
}

/** The few things a program gets from outside: a clock, random numbers, a place to write. Everything else answers "not possible". */
function system(input, memory, send) {
  const view = () => new DataView(memory().buffer), bytes = (at, n) => new Uint8Array(memory().buffer, at, n);
  const BAD = 8, NO = 52, NAMES = ["NO_COLOR=1\0"].map(t => new TextEncoder().encode(t));
  let read = 0;
  const known = {
    fd_read(fd, list, count, out) {
      if (fd !== 0) return BAD;
      let n = 0;
      for (let i = 0; i < count; i++) {
        const at = view().getUint32(list + i * 8, true), part = input.subarray(read, read + view().getUint32(list + i * 8 + 4, true));
        bytes(at, part.length).set(part);
        read += part.length; n += part.length;
      }
      view().setUint32(out, n, true);
      return 0;
    },
    fd_write(fd, list, count, out) {
      if (fd !== 1 && fd !== 2) return BAD;
      let n = 0;
      for (let i = 0; i < count; i++) {
        const size = view().getUint32(list + i * 8 + 4, true);
        send(fd === 1 ? "out" : "err", bytes(view().getUint32(list + i * 8, true), size).slice());
        n += size;
      }
      view().setUint32(out, n, true);
      return 0;
    },
    // The first three are a screen, so that every line is shown at once.
    fd_fdstat_get(fd, out) { if (fd > 2) return BAD; bytes(out, 24).fill(0); view().setUint8(out, 2); view().setBigUint64(out + 8, fd ? 64n : 2n, true); return 0; },
    fd_prestat_get: () => BAD,
    fd_prestat_dir_name: () => BAD,
    fd_close: () => 0,
    environ_sizes_get(count, size) { view().setUint32(count, NAMES.length, true); view().setUint32(size, NAMES.reduce((n, t) => n + t.length, 0), true); return 0; },
    environ_get(list, at) { for (const [i, t] of NAMES.entries()) { view().setUint32(list + i * 4, at, true); bytes(at, t.length).set(t); at += t.length; } return 0; },
    args_sizes_get(count, size) { view().setUint32(count, 0, true); view().setUint32(size, 0, true); return 0; },
    args_get: () => 0,
    clock_time_get(id, _, out) { view().setBigUint64(out, BigInt(Math.round((id === 0 ? performance.timeOrigin : 0) * 1e6 + performance.now() * 1e6)), true); return 0; },
    clock_res_get(_, out) { view().setBigUint64(out, 100000n, true); return 0; },
    random_get(at, n) { for (let i = 0; i < n; i += 65536) crypto.getRandomValues(bytes(at + i, Math.min(65536, n - i))); return 0; },
    // Only sleeping is asked for here. A worker may keep its thread busy.
    poll_oneoff(list, out, count, done) {
      const v = view(), now = id => (id === 0 ? performance.timeOrigin : 0) + performance.now();
      if (count !== 1 || v.getUint8(list + 8) !== 0) return NO;
      const id = v.getUint32(list + 16, true), given = Number(v.getBigUint64(list + 24, true)) / 1e6, until = v.getUint16(list + 40, true) & 1 ? given : now(id) + given;
      while (now(id) < until);
      bytes(out, 32).fill(0);
      v.setBigUint64(out, v.getBigUint64(list, true), true);
      v.setUint32(done, 1, true);
      return 0;
    },
    sched_yield: () => 0,
    proc_exit(code) { throw new End(code === 0 ? "finished" : "failed"); },
  };
  return new Proxy(known, { get: (all, name) => all[name] ?? (() => NO) });
}

async function run(code) {
  const compiler = await file, start = performance.now(), send = sender();
  let kolay, why = "finished", ended = "";
  const memory = () => kolay.memory, text = (at, n) => new TextDecoder().decode(new Uint8Array(kolay.memory.buffer, at, n));
  const FULL = /^memory allocation of/m;
  const write = (kind, b) => {
    if (kind === "err") { ended += new TextDecoder().decode(b); if (FULL.test(ended)) return; }
    send.write(kind, b);
  };
  const wasi = system(new TextEncoder().encode(code), memory, write);
  const page = {
    problems(at, n) { postMessage({ problems: JSON.parse(text(at, n)) }); throw new End("problems"); },
    room: n => kolay.__indirect_function_table.grow(n),
    start(at, n, stack) {
      const module = new WebAssembly.Module(new Uint8Array(kolay.memory.buffer, at, n).slice()), table = kolay.__indirect_function_table;
      const runtime = Object.fromEntries(WebAssembly.Module.imports(module).filter(i => i.module === "runtime").map(i => [i.name, table.get(+i.name)]));
      new WebAssembly.Instance(module, { runtime, kolay: { memory: kolay.memory, table } }).exports.main(BigInt(stack));
    },
  };
  try {
    const imports = {};
    for (const i of WebAssembly.Module.imports(compiler)) (imports[i.module] ??= {})[i.name] = i.module === "kolay" ? page[i.name] : wasi[i.name];
    kolay = (await WebAssembly.instantiate(compiler, imports)).exports;
    kolay._start();
  } catch (e) {
    if (e instanceof End) why = e.why;
    else if (FULL.test(ended)) why = "memory";
    else {
      why = "failed";
      const deep = e instanceof RangeError || /stack|recursion/i.test(e.message);
      if (deep) write("err", new TextEncoder().encode("program stopped: functions are nested too deeply\n"));
      else if (!ended) write("err", new TextEncoder().encode(`Kolay itself stopped, this is not a mistake in your program: ${e.message}\n`));
    }
  }
  send.flush();
  postMessage({ done: { why, ms: performance.now() - start } });
}

self.onmessage = e => run(e.data.code).catch(() => postMessage({ lost: true }));
