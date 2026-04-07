// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"net/http"
	"os/exec"
	"strings"
	"time"
)

var (
	// startDgraphDockerFn allows CLI command tests to stub Docker startup behavior.
	startDgraphDockerFn = startDgraphDocker
	// dockerContainerExistsFn allows CLI command tests to stub Docker existence checks.
	dockerContainerExistsFn = dockerContainerExists
	// runDockerFn allows CLI command tests to stub Docker mutation commands.
	runDockerFn = runDocker
	// runDockerOutputFn allows CLI command tests to stub Docker output commands.
	runDockerOutputFn = runDockerOutput
)

const (
	// defaultDgraphImage is the default Docker image for Dgraph standalone.
	defaultDgraphImage = "dgraph/standalone:v25.1.0"
	// defaultDgraphName is the default Docker container name for Dgraph.
	defaultDgraphName = "hylla-dgraph"
	// defaultDgraphGRPCPort is the default host gRPC port for Dgraph.
	defaultDgraphGRPCPort = 9080
	// defaultDgraphHTTPPort is the default host HTTP port for Dgraph.
	defaultDgraphHTTPPort = 8080
)

// dgraphDockerOptions configures how a Dgraph Docker container is started.
type dgraphDockerOptions struct {
	Name     string // Name is the Docker container name.
	Image    string // Image is the Docker image reference.
	Volume   string // Volume is the Docker volume name for Dgraph data.
	GRPCPort int    // GRPCPort is the host port mapped to Dgraph gRPC (9080).
	HTTPPort int    // HTTPPort is the host port mapped to Dgraph HTTP (8080).
}

// dgraphDockerInstance describes a started Dgraph Docker container.
type dgraphDockerInstance struct {
	Name     string // Name is the Docker container name.
	Image    string // Image is the Docker image reference.
	Volume   string // Volume is the Docker volume name for Dgraph data.
	GRPCPort int    // GRPCPort is the host gRPC port.
	HTTPPort int    // HTTPPort is the host HTTP port.
	Addr     string // Addr is the Dgraph gRPC address (host:port).
}

// normalizeDgraphDockerOptions applies defaults and validates the Docker options.
func normalizeDgraphDockerOptions(options dgraphDockerOptions) (dgraphDockerOptions, error) {
	name := strings.TrimSpace(options.Name)
	if name == "" {
		name = defaultDgraphName
	}
	image := strings.TrimSpace(options.Image)
	if image == "" {
		image = defaultDgraphImage
	}
	grpcPort := options.GRPCPort
	httpPort := options.HTTPPort
	if grpcPort == 0 {
		grpcPort = defaultDgraphGRPCPort
	}
	if httpPort == 0 {
		if grpcPort == defaultDgraphGRPCPort {
			httpPort = defaultDgraphHTTPPort
		} else if grpcPort > 1000 {
			httpPort = grpcPort - 1000
		}
	}
	if grpcPort <= 0 {
		return dgraphDockerOptions{}, fmt.Errorf("dgraph grpc port must be positive")
	}
	if httpPort <= 0 {
		return dgraphDockerOptions{}, fmt.Errorf("dgraph http port must be positive")
	}
	volume := strings.TrimSpace(options.Volume)
	if volume == "" {
		volume = defaultDgraphVolume(name)
	}
	return dgraphDockerOptions{
		Name:     name,
		Image:    image,
		Volume:   volume,
		GRPCPort: grpcPort,
		HTTPPort: httpPort,
	}, nil
}

// dgraphDockerOptionsForTarget builds Docker options from a graph target.
func dgraphDockerOptionsForTarget(target dgraphGraphTarget, overrides dgraphStartOptions) (dgraphDockerOptions, error) {
	options := dgraphDockerOptions{
		Name:     strings.TrimSpace(overrides.Name),
		Image:    strings.TrimSpace(overrides.Image),
		Volume:   strings.TrimSpace(overrides.Volume),
		GRPCPort: overrides.GRPCPort,
		HTTPPort: overrides.HTTPPort,
	}
	if options.Name == "" {
		options.Name = dockerNameFromGraph(target.Name)
	}
	if options.GRPCPort == 0 {
		if _, port, err := dgraphHostPort(target.Addr); err == nil {
			options.GRPCPort = port
		}
	}
	return normalizeDgraphDockerOptions(options)
}

// defaultDgraphVolume derives a Docker volume name for the container.
func defaultDgraphVolume(containerName string) string {
	containerName = strings.TrimSpace(containerName)
	if containerName == "" || containerName == defaultDgraphName {
		return "hylla-dgraph-data"
	}
	return fmt.Sprintf("hylla-dgraph-data-%s", containerName)
}

// startDgraphDocker ensures a Dgraph Docker container is running with the provided options.
func startDgraphDocker(ctx context.Context, options dgraphDockerOptions) (dgraphDockerInstance, error) {
	normalized, err := normalizeDgraphDockerOptions(options)
	if err != nil {
		return dgraphDockerInstance{}, err
	}
	if _, err := exec.LookPath("docker"); err != nil {
		return dgraphDockerInstance{}, fmt.Errorf("docker not found on PATH. Install Docker Desktop or a compatible daemon")
	}
	running, err := dockerContainerRunning(ctx, normalized.Name)
	if err != nil {
		return dgraphDockerInstance{}, err
	}
	if running {
		return dgraphDockerInstance{
			Name:     normalized.Name,
			Image:    normalized.Image,
			Volume:   normalized.Volume,
			GRPCPort: normalized.GRPCPort,
			HTTPPort: normalized.HTTPPort,
			Addr:     fmt.Sprintf("localhost:%d", normalized.GRPCPort),
		}, nil
	}
	if err := ensurePortAvailable(normalized.GRPCPort); err != nil {
		return dgraphDockerInstance{}, err
	}
	if err := ensurePortAvailable(normalized.HTTPPort); err != nil {
		return dgraphDockerInstance{}, err
	}
	exists, err := dockerContainerExists(ctx, normalized.Name)
	if err != nil {
		return dgraphDockerInstance{}, err
	}
	if exists {
		if err := runDocker(ctx, "start", normalized.Name); err != nil {
			return dgraphDockerInstance{}, err
		}
	} else {
		args := []string{
			"run", "-d",
			"--name", normalized.Name,
			"-p", fmt.Sprintf("%d:8080", normalized.HTTPPort),
			"-p", fmt.Sprintf("%d:9080", normalized.GRPCPort),
			"-v", fmt.Sprintf("%s:/dgraph", normalized.Volume),
			"--restart", "unless-stopped",
			normalized.Image,
		}
		if err := runDocker(ctx, args...); err != nil {
			return dgraphDockerInstance{}, err
		}
	}
	if err := waitForDgraphHTTP(ctx, normalized.HTTPPort); err != nil {
		return dgraphDockerInstance{}, err
	}
	return dgraphDockerInstance{
		Name:     normalized.Name,
		Image:    normalized.Image,
		Volume:   normalized.Volume,
		GRPCPort: normalized.GRPCPort,
		HTTPPort: normalized.HTTPPort,
		Addr:     fmt.Sprintf("localhost:%d", normalized.GRPCPort),
	}, nil
}

// waitForDgraphHTTP polls the Dgraph HTTP health endpoint until ready.
func waitForDgraphHTTP(ctx context.Context, httpPort int) error {
	if httpPort <= 0 {
		return nil
	}
	endpoint := fmt.Sprintf("http://localhost:%d/health", httpPort)
	client := &http.Client{Timeout: 2 * time.Second}
	for attempt := 0; attempt < 5; attempt++ {
		req, err := http.NewRequestWithContext(ctx, http.MethodGet, endpoint, http.NoBody)
		if err != nil {
			return fmt.Errorf("build dgraph health request: %w", err)
		}
		resp, err := client.Do(req)
		if err == nil && resp != nil {
			_ = resp.Body.Close()
			if resp.StatusCode >= 200 && resp.StatusCode < 300 {
				return nil
			}
		}
		select {
		case <-ctx.Done():
			return fmt.Errorf("dgraph health check canceled: %w", ctx.Err())
		case <-time.After(2 * time.Second):
		}
	}
	return fmt.Errorf("dgraph health check failed at %s", endpoint)
}

// dockerContainerExists reports whether a Docker container exists by name.
func dockerContainerExists(ctx context.Context, name string) (bool, error) {
	names, err := dockerContainerNames(ctx, "ps", "-a", "--format", "{{.Names}}")
	if err != nil {
		return false, err
	}
	return sliceContains(names, name), nil
}

// dockerContainerRunning reports whether a Docker container is running by name.
func dockerContainerRunning(ctx context.Context, name string) (bool, error) {
	names, err := dockerContainerNames(ctx, "ps", "--format", "{{.Names}}")
	if err != nil {
		return false, err
	}
	return sliceContains(names, name), nil
}

// dockerContainerNames executes a docker command and returns parsed container names.
func dockerContainerNames(ctx context.Context, args ...string) ([]string, error) {
	output, err := runDockerOutputFn(ctx, args...)
	if err != nil {
		return nil, err
	}
	lines := strings.Split(strings.TrimSpace(output), "\n")
	names := make([]string, 0, len(lines))
	for _, line := range lines {
		line = strings.TrimSpace(line)
		if line != "" {
			names = append(names, line)
		}
	}
	return names, nil
}

// runDocker executes a docker CLI command and returns any error.
func runDocker(ctx context.Context, args ...string) error {
	cmd := exec.CommandContext(ctx, "docker", args...)
	output, err := cmd.CombinedOutput()
	if err != nil {
		return fmt.Errorf("docker %s failed: %w (%s)", strings.Join(args, " "), err, strings.TrimSpace(string(output)))
	}
	return nil
}

// runDockerOutput executes a docker CLI command and returns stdout output.
func runDockerOutput(ctx context.Context, args ...string) (string, error) {
	cmd := exec.CommandContext(ctx, "docker", args...)
	output, err := cmd.Output()
	if err != nil {
		return "", fmt.Errorf("docker %s failed: %w", strings.Join(args, " "), err)
	}
	return string(output), nil
}

// sliceContains reports whether a string slice contains a target value.
func sliceContains(values []string, target string) bool {
	for _, value := range values {
		if value == target {
			return true
		}
	}
	return false
}

// dockerNameFromGraph builds a docker-safe container name from a graph ref.
func dockerNameFromGraph(graphRef string) string {
	graphRef = strings.TrimSpace(graphRef)
	if graphRef == "" {
		return defaultDgraphName
	}
	var builder strings.Builder
	for _, r := range graphRef {
		switch {
		case r >= 'a' && r <= 'z':
			builder.WriteRune(r)
		case r >= 'A' && r <= 'Z':
			builder.WriteRune(r + ('a' - 'A'))
		case r >= '0' && r <= '9':
			builder.WriteRune(r)
		case r == '-', r == '_', r == '.':
			builder.WriteRune(r)
		default:
			builder.WriteRune('-')
		}
	}
	name := strings.Trim(builder.String(), "-")
	if name == "" {
		return defaultDgraphName
	}
	return fmt.Sprintf("hylla-dgraph-%s", name)
}
