package report

import (
	"strings"

	"example.com/foundation/geometry"
)

func Report(side float64) string {
	return geometry.Describe(side)
}

func Title(text string) string {
	return strings.ToUpper(strings.TrimSpace(text))
}
