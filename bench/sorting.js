const items = []
let seed = 42
for (let i = 0; i < 2_000_000; i++) {
    seed = (Math.imul(seed, 1103515245) + 12345) & 0x7fffffff
    items.push(seed)
}
items.sort((a, b) => a - b)
console.log(`${items[0]} ${items[1_000_000]}`)
