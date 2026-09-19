package geometry

import "fmt"

func SquareArea(side float64) float64 {
	return side * side
}

func Describe(side float64) string {
	return fmt.Sprintf("area=%v perimeter=%v", SquareArea(side), SquarePerimeter(side))
}
