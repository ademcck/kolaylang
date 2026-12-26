from multiprocessing import Pool
def count_primes(start):
    count = 0
    for n in range(start, start + 100_000):
        prime = n > 1
        d = 2
        while prime and d * d <= n:
            if n % d == 0: prime = False
            d += 1
        if prime: count += 1
    return count
if __name__ == "__main__":
    with Pool() as p: print(sum(p.map(count_primes, [i * 100_000 for i in range(16)], chunksize=1)))
