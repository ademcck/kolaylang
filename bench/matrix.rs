fn build(n: i64, seed: f64) -> Vec<Vec<f64>> { (0..n).map(|i| (0..n).map(|j| seed * (i - j) as f64 * (i + j) as f64 / n as f64).collect()).collect() }
fn main() {
    let n = 300usize;
    let (a, b) = (build(n as i64, 1.0), build(n as i64, 2.0));
    let mut c: Vec<Vec<f64>> = vec![];
    for i in 0..n {
        let mut row = vec![];
        for j in 0..n {
            let mut sum = 0.0;
            for k in 0..n { sum += a[i][k] * b[k][j]; }
            row.push(sum);
        }
        c.push(row);
    }
    println!("{:?}", (c[n / 2][n / 2] * 1000.0).round() / 1000.0);
}
