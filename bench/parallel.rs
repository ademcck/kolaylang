use std::sync::atomic::{AtomicI64, Ordering::Relaxed};
fn count_primes(from: i64) -> i64 {
    let mut count = 0;
    for n in from..from + 100_000 {
        let mut prime = n > 1;
        let mut d = 2;
        while prime && d * d <= n { if n % d == 0 { prime = false } d += 1; }
        if prime { count += 1 }
    }
    count
}
fn main() {
    let (next, total) = (AtomicI64::new(0), AtomicI64::new(0));
    std::thread::scope(|s| for _ in 0..std::thread::available_parallelism().unwrap().get() {
        s.spawn(|| loop { let i = next.fetch_add(1, Relaxed); if i >= 16 { break } total.fetch_add(count_primes(i * 100_000), Relaxed); });
    });
    println!("{}", total.into_inner());
}
