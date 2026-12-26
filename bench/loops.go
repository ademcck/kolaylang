package main

import "fmt"

func main() {
	longest, best := 0, 0
	for start := 1; start < 1_000_000; start++ {
		n, steps := start, 0
		for n != 1 {
			if n%2 == 0 {
				n = n / 2
			} else {
				n = 3*n + 1
			}
			steps++
		}
		if steps > longest {
			longest, best = steps, start
		}
	}
	fmt.Println(best, longest)
}
