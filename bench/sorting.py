def main():
    items = []
    seed = 42
    for i in range(2_000_000):
        seed = (seed * 1103515245 + 12345) % 2147483648
        items.append(seed)
    items.sort()
    print(items[0], items[1_000_000])
main()
