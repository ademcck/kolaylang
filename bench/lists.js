const size = 5_000_000
const prime = []
for (let i = 0; i <= size; i++) prime.push(i > 1)
for (let i = 2; i * i <= size; i++) {
    if (prime[i]) for (let k = i * i; k <= size; k += i) prime[k] = false
}
console.log(prime.filter(p => p).length)
