const counts = new Map()
let seed = 42
for (let i = 0; i < 2_000_000; i++) {
    seed = (Math.imul(seed, 1103515245) + 12345) & 0x7fffffff
    const word = `word${(seed >> 16) % 5000}`
    if (counts.has(word)) counts.set(word, counts.get(word) + 1)
    else counts.set(word, 1)
}
console.log(`${counts.size} ${counts.get("word7")}`)
