fn main() {
    let mut items: Vec<i64> = vec![];
    let mut seed = 42i64;
    for _ in 0..2_000_000 { seed = (seed * 1103515245 + 12345) % 2147483648; items.push(seed); }
    items.sort();
    println!("{} {}", items[0], items[1_000_000]);
}
