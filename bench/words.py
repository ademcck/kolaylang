def main():
    counts = {}
    seed = 42
    for i in range(2_000_000):
        seed = (seed * 1103515245 + 12345) % 2147483648
        word = f"word{seed // 65536 % 5000}"
        if word in counts: counts[word] += 1
        else: counts[word] = 1
    print(len(counts), counts["word7"])
main()
