// Package store keeps keyed byte slices behind a mutex.
package store

import (
	"errors"
	"os"
	"sync"
)

const ShardLimit = 1024

var ErrMissing = errors.New("missing key")

// Backend loads values by key.
type Backend interface {
	Load(key string) ([]byte, error)
	Name() string
}

// Store is an in-memory Backend.
type Store struct {
	mu      sync.Mutex
	entries map[string][]byte
	hits    int
}

// New returns an empty store.
func New() *Store {
	return &Store{entries: make(map[string][]byte)}
}

// Load returns the value for key.
func (s *Store) Load(key string) ([]byte, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	v, ok := s.entries[key]
	if !ok {
		return nil, ErrMissing
	}
	s.hits++
	return v, nil
}

// Name identifies the backend.
func (s *Store) Name() string { return "memory" }

// OpenLog reads the log file at path.
func OpenLog(path string) ([]byte, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	buf := new([64]byte)
	n, err := f.Read(buf[:])
	return buf[:n], err
}

// Warm loads keys in the background.
func Warm(s *Store, keys []string) {
	var wg sync.WaitGroup
	for _, k := range keys {
		wg.Add(1)
		go func(key string) {
			defer wg.Done()
			if _, err := s.Load(key); err != nil {
				panic(err)
			}
		}(k)
	}
	wg.Wait()
}
