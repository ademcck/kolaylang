def main():
    size = 5_000_000
    prime = []
    for i in range(size + 1): prime.append(i > 1)
    i = 2
    while i * i <= size:
        if prime[i]:
            k = i * i
            while k <= size:
                prime[k] = False
                k += i
        i += 1
    print(sum(1 for p in prime if p))
main()
