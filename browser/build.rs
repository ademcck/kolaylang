//! Reads the types of the runtime functions from their source, because WebAssembly checks them at every call.
use std::fmt::Write;

const FILES: &[&str] = &["../src/runtime.rs", "../src/libs/cli.rs", "../src/libs/data.rs", "src/tasks.rs"];

fn num(t: &str) -> &'static str {
    match t.trim() {
        "i64" | "u64" => "Num::I64",
        "f64" => "Num::F64",
        "usize" => "Num::I32",
        // An address, or the number of a function in the table
        t if t.starts_with('*') || t.starts_with("extern") => "Num::I32",
        t => panic!("a runtime function uses {t}, which is not known here"),
    }
}

fn main() {
    let mut out = String::from("/// What a runtime function takes and gives\npub fn shape(name: &str) -> (&'static [Num], Option<Num>) {\n    match name {\n");
    for f in FILES {
        println!("cargo::rerun-if-changed={f}");
        let text = std::fs::read_to_string(f).unwrap();
        for part in text.split("pub extern \"C\" fn rt_").skip(1) {
            let (name, rest) = part.split_once('(').unwrap();
            let (mut depth, mut args, mut from, mut end) = (0, vec![], 0, 0);
            for (i, c) in rest.char_indices() {
                match c {
                    ')' if depth == 0 => { args.push(&rest[from..i]); end = i + 1; break; }
                    ',' if depth == 0 => { args.push(&rest[from..i]); from = i + 1; }
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
            }
            let args: Vec<&str> = args.iter().filter(|a| !a.trim().is_empty()).map(|a| num(a.split_once(':').unwrap().1)).collect();
            let ret = rest[end..].split('{').next().unwrap().trim().strip_prefix("->").map_or("None".to_string(), |t| format!("Some({})", num(t)));
            writeln!(out, "        \"rt_{name}\" => (&[{}], {ret}),", args.join(", ")).unwrap();
        }
    }
    out += "        _ => panic!(\"{name} has no type\"),\n    }\n}\n";
    std::fs::write(std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("shapes.rs"), out).unwrap();
}
