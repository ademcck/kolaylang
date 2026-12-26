use std::collections::HashMap;
fn main() {
    let mut counts: HashMap<String, i64> = HashMap::new();
    let mut seed = 42i64;
    for _ in 0..2_000_000 {
        seed = (seed * 1103515245 + 12345) % 2147483648;
        let word = format!("word{}", seed / 65536 % 5000);
        if counts.contains_key(&word) { *counts.get_mut(&word).unwrap() += 1 } else { counts.insert(word, 1); }
    }
    println!("{} {}", counts.len(), counts["word7"]);
}
