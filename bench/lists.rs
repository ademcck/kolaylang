fn main() {
    let size = 5_000_000i64;
    let mut prime: Vec<bool> = vec![];
    for i in 0..=size { prime.push(i > 1); }
    let mut i = 2;
    while i * i <= size {
        if prime[i as usize] {
            let mut k = i * i;
            while k <= size { prime[k as usize] = false; k += i; }
        }
        i += 1;
    }
    println!("{}", prime.iter().filter(|p| **p).count());
}
