// Declaration constructs a Go file can carry.
package sample

import (
	"errors"
	"os"
	"sync"
)

const MaxItems = 16

var ErrEmpty = errors.New("empty")

type Color int

type Shape interface {
	Name() string
	Area() float64
}

type Square struct {
	name string
	side float64
}

func NewSquare(name string, side float64) *Square {
	return &Square{name: name, side: side}
}

func (s *Square) Name() string { return s.name }

func (s *Square) Area() float64 { return s.side * s.side }

func Total(shapes []Shape) (float64, error) {
	if len(shapes) == 0 {
		return 0, ErrEmpty
	}
	var mu sync.Mutex
	sum := 0.0
	buf := make([]float64, 0, len(shapes))
	for _, shape := range shapes {
		mu.Lock()
		sum += shape.Area()
		buf = append(buf, sum)
		mu.Unlock()
	}
	return sum, nil
}

func Dump(path string) error {
	f, err := os.Open(path)
	if err != nil {
		return err
	}
	defer f.Close()
	go func() {
		_ = f.Close()
	}()
	if f == nil {
		panic("nil file")
	}
	return nil
}
