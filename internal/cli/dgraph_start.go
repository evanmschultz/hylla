// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"strings"
)

// dgraphStartOptions captures CLI overrides for starting Dgraph in Docker.
type dgraphStartOptions struct {
	Enabled  bool   // Enabled controls whether to start a Dgraph container.
	Name     string // Name overrides the Docker container name.
	Image    string // Image overrides the Docker image reference.
	Volume   string // Volume overrides the Docker volume name.
	GRPCPort int    // GRPCPort overrides the host gRPC port.
	HTTPPort int    // HTTPPort overrides the host HTTP port.
}

// hasOverrides reports whether any Docker override field is set.
func (o dgraphStartOptions) hasOverrides() bool {
	return strings.TrimSpace(o.Name) != "" ||
		strings.TrimSpace(o.Image) != "" ||
		strings.TrimSpace(o.Volume) != "" ||
		o.GRPCPort != 0 ||
		o.HTTPPort != 0
}

// runDgraphStart starts a Dgraph Docker container with the provided overrides.
func (r *Runner) runDgraphStart(ctx context.Context, options dgraphStartOptions) error {
	if r == nil {
		return fmt.Errorf("runner is nil")
	}
	dockerOptions := dgraphDockerOptions{
		Name:     strings.TrimSpace(options.Name),
		Image:    strings.TrimSpace(options.Image),
		Volume:   strings.TrimSpace(options.Volume),
		GRPCPort: options.GRPCPort,
		HTTPPort: options.HTTPPort,
	}
	_, err := startDgraphDocker(ctx, dockerOptions)
	return err
}
