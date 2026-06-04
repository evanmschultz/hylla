package bage

import (
	"context"
	"fmt"

	"github.com/evanmschultz/hylla/internal/ports"
)

// Parser adapts bage's parser to Hylla's ParserPort interface.
type Parser struct{}

// NewParser creates a new bage-backed ParserPort adapter.
func NewParser() ports.ParserPort {
	return &Parser{}
}

// ParseFiles implements ports.ParserPort.
// Currently a fail-loud placeholder; real parse lifecycle is in a subsequent droplet.
func (p *Parser) ParseFiles(ctx context.Context, paths []string) ([]ports.ParsedFile, error) {
	return nil, fmt.Errorf("ParseFiles not yet implemented")
}

// Compile-time assertion that Parser implements ports.ParserPort.
var _ ports.ParserPort = (*Parser)(nil)
