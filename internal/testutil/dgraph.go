// Package testutil provides shared helpers for integration tests.
package testutil

import (
	"context"
	"fmt"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/testcontainers/testcontainers-go"
	"github.com/testcontainers/testcontainers-go/wait"
)

const (
	// DgraphReuseEnv enables Dgraph container reuse across test runs when set.
	DgraphReuseEnv = "HYLLA_TEST_DGRAPH_REUSE"
	// DgraphContainerName is the reused container name when reuse is enabled.
	DgraphContainerName = "hylla-dgraph-test"
)

// DgraphReuseEnabled reports whether Dgraph container reuse is enabled.
func DgraphReuseEnabled() bool {
	value := strings.TrimSpace(strings.ToLower(os.Getenv(DgraphReuseEnv)))
	switch value {
	case "1", "true", "yes", "y":
		return true
	default:
		return false
	}
}

// StartDgraphContainer provisions a Dgraph container and returns its address.
func StartDgraphContainer(t *testing.T, image string) (context.Context, string) {
	t.Helper()

	ctx := context.Background()
	defer func() {
		if r := recover(); r != nil {
			t.Skipf("docker unavailable: %v", r)
		}
	}()

	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}

	options := []testcontainers.ContainerCustomizer{
		testcontainers.WithExposedPorts("9080/tcp", "8080/tcp"),
		testcontainers.WithWaitStrategy(
			wait.ForHTTP("/health").
				WithPort("8080/tcp").
				WithStartupTimeout(2 * time.Minute),
		),
	}

	if DgraphReuseEnabled() {
		options = append(options, testcontainers.WithReuseByName(DgraphContainerName))
	}

	container, err := testcontainers.Run(ctx, image, options...)
	if err != nil {
		if DockerUnavailable(err) {
			t.Skipf("docker unavailable: %v", err)
		}
		t.Fatalf("start dgraph container: %v", err)
	}
	if !DgraphReuseEnabled() {
		t.Cleanup(func() {
			stopCtx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
			defer cancel()
			_ = container.Terminate(stopCtx, testcontainers.StopTimeout(20*time.Second))
		})
	}

	host, err := container.Host(ctx)
	if err != nil {
		t.Fatalf("dgraph container host: %v", err)
	}
	port, err := container.MappedPort(ctx, "9080/tcp")
	if err != nil {
		if DockerUnavailable(err) || strings.Contains(strings.ToLower(err.Error()), "port") {
			t.Skipf("docker unavailable: %v", err)
		}
		t.Fatalf("dgraph container port: %v", err)
	}

	addr := fmt.Sprintf("%s:%s", host, port.Port())
	return ctx, addr
}

// DockerUnavailable reports whether an error indicates Docker is unreachable.
func DockerUnavailable(err error) bool {
	if err == nil {
		return false
	}
	msg := strings.ToLower(err.Error())
	switch {
	case strings.Contains(msg, "cannot connect to the docker daemon"):
		return true
	case strings.Contains(msg, "docker daemon is not running"):
		return true
	case strings.Contains(msg, "is the docker daemon running"):
		return true
	case strings.Contains(msg, "dial unix") && strings.Contains(msg, "docker.sock"):
		return true
	case strings.Contains(msg, "docker host") && strings.Contains(msg, "not found"):
		return true
	default:
		return false
	}
}
