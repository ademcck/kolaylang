def build(n, seed): return [[seed * float(i - j) * float(i + j) / float(n) for j in range(n)] for i in range(n)]
def main():
    n = 300
    a, b, c = build(n, 1.0), build(n, 2.0), []
    for i in range(n):
        row = []
        for j in range(n):
            total = 0.0
            for k in range(n): total += a[i][k] * b[k][j]
            row.append(total)
        c.append(row)
    print(round(c[n // 2][n // 2], 3))
main()
