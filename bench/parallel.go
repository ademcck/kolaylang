package main

import (
	"fmt"
	"sync"
	"sync/atomic"
)

func countPrimes(from int) int {
	count := 0
	for n := from; n < from+100_000; n++ {
		prime := n > 1
		for d := 2; prime && d*d <= n; d++ {
			if n%d == 0 {
				prime = false
			}
		}
		if prime {
			count++
		}
	}
	return count
}

func main() {
	var total atomic.Int64
	var group sync.WaitGroup
	for i := range 16 {
		group.Go(func() { total.Add(int64(countPrimes(i * 100_000))) })
	}
	group.Wait()
	fmt.Println(total.Load())
}
