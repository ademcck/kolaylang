const build = (n, seed) => Array.from({ length: n }, (_, i) => Array.from({ length: n }, (_, j) => seed * (i - j) * (i + j) / n))
const n = 300
const a = build(n, 1), b = build(n, 2), c = []
for (let i = 0; i < n; i++) {
    const row = []
    for (let j = 0; j < n; j++) {
        let sum = 0
        for (let k = 0; k < n; k++) sum += a[i][k] * b[k][j]
        row.push(sum)
    }
    c.push(row)
}
console.log(c[n / 2][n / 2].toFixed(1))
