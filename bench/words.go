package main

import "fmt"

func main() {
	counts := map[string]int{}
	seed := 42
	for i := 0; i < 2_000_000; i++ {
		seed = (seed*1103515245 + 12345) % 2147483648
		word := fmt.Sprintf("word%d", seed/65536%5000)
		if _, found := counts[word]; found {
			counts[word]++
		} else {
			counts[word] = 1
		}
	}
	fmt.Println(len(counts), counts["word7"])
}
