let longest = 0, best = 0
for (let start = 1; start < 1_000_000; start++) {
    let n = start, steps = 0
    while (n !== 1) {
        if (n % 2 === 0) n = n / 2
        else n = 3 * n + 1
        steps++
    }
    if (steps > longest) { longest = steps; best = start }
}
console.log(`${best} ${longest}`)
