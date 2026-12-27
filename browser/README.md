# Kolay in a web page

The compiler and the runtime as one WebAssembly file. A program is compiled in the browser of the visitor and runs there, in a worker. It gets a clock, random numbers and a place to write text, and nothing else.

```sh
rustup target add wasm32-wasip1
cargo build --release --locked      # in this folder
python3 test.py                     # the test programs of the compiler, needs Node
```

A page needs `kolay.js` and `target/wasm32-wasip1/release/kolay-browser.wasm`, saved beside it as `kolay.wasm`. The first lines of `kolay.js` tell how to use them. What a page passes on also needs the licenses in `THIRD-PARTY.txt`.

Libraries that need the internet, other programs or a database are refused with an explanation. Tasks run one after another, each to its end when it is started.
