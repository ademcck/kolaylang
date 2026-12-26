const { Worker, isMainThread, parentPort } = require("node:worker_threads")

function countPrimes(from) {
    let count = 0
    for (let n = from; n < from + 100_000; n++) {
        let prime = n > 1
        for (let d = 2; prime && d * d <= n; d++) if (n % d === 0) prime = false
        if (prime) count++
    }
    return count
}

if (isMainThread) {
    let next = 0, done = 0, total = 0
    for (let i = 0; i < require("node:os").availableParallelism(); i++) {
        const worker = new Worker(__filename)
        const give = () => next < 16 ? worker.postMessage(next++ * 100_000) : worker.terminate()
        worker.on("message", count => {
            total += count
            if (++done === 16) console.log(total)
            give()
        })
        give()
    }
} else parentPort.on("message", from => parentPort.postMessage(countPrimes(from)))
