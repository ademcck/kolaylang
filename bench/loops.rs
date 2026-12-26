fn main() {
    let (mut longest, mut best) = (0i64, 0i64);
    for start in 1..1_000_000i64 {
        let mut n = start;
        let mut steps = 0i64;
        while n != 1 {
            if n % 2 == 0 { n = n / 2 } else { n = 3 * n + 1 }
            steps += 1;
        }
        if steps > longest { longest = steps; best = start; }
    }
    println!("{best} {longest}");
}
