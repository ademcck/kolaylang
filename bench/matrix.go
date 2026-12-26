package main

import (
	"fmt"
	"strconv"
)

func build(n int, seed float64) [][]float64 {
	rows := make([][]float64, n)
	for i := range rows {
		rows[i] = make([]float64, n)
		for j := range rows[i] {
			rows[i][j] = seed * float64(i-j) * float64(i+j) / float64(n)
		}
	}
	return rows
}

func main() {
	n := 300
	a, b, c := build(n, 1), build(n, 2), [][]float64{}
	for i := 0; i < n; i++ {
		row := []float64{}
		for j := 0; j < n; j++ {
			sum := 0.0
			for k := 0; k < n; k++ {
				sum += a[i][k] * b[k][j]
			}
			row = append(row, sum)
		}
		c = append(c, row)
	}
	fmt.Println(strconv.FormatFloat(c[n/2][n/2], 'f', 1, 64))
}
