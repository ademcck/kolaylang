package main

import (
	"fmt"
	"slices"
)

func main() {
	items := []int{}
	seed := 42
	for i := 0; i < 2_000_000; i++ {
		seed = (seed*1103515245 + 12345) % 2147483648
		items = append(items, seed)
	}
	slices.Sort(items)
	fmt.Println(items[0], items[1_000_000])
}
