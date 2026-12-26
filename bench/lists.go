package main

import "fmt"

func main() {
	size := 5_000_000
	prime := []bool{}
	for i := 0; i <= size; i++ {
		prime = append(prime, i > 1)
	}
	for i := 2; i*i <= size; i++ {
		if prime[i] {
			for k := i * i; k <= size; k += i {
				prime[k] = false
			}
		}
	}
	count := 0
	for _, p := range prime {
		if p {
			count++
		}
	}
	fmt.Println(count)
}
