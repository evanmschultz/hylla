// Package cli verifies the Dgraph CLI operator surface.
package cli

import (
	"context"
	"strings"
	"testing"
)

// TestRunDgraphList_PrintsManagedInstances verifies the local Dgraph inventory output.
func TestRunDgraphList_PrintsManagedInstances(t *testing.T) {
	t.Parallel()
	original := listDgraphContainersFn
	listDgraphContainersFn = func(context.Context) ([]dgraphContainerStatus, error) {
		return []dgraphContainerStatus{
			{Name: "hylla-dgraph", Status: "Up 2 hours", Ports: "0.0.0.0:8080->8080/tcp, 0.0.0.0:9080->9080/tcp"},
			{Name: "hylla-dgraph-fantasy", Status: "Exited (0) 3 minutes ago", Ports: "0.0.0.0:8180->8080/tcp, 0.0.0.0:9180->9080/tcp"},
		}, nil
	}
	t.Cleanup(func() {
		listDgraphContainersFn = original
	})

	output, err := captureStdout(func() error {
		return (&Runner{}).runDgraphList(contextBackground(), nil)
	})
	if err != nil {
		t.Fatalf("runDgraphList: %v", err)
	}
	if !strings.Contains(output, "Managed local Dgraph instances") {
		t.Fatalf("expected dgraph list table, got %q", output)
	}
	if !strings.Contains(output, "local") || !strings.Contains(output, "fantasy") {
		t.Fatalf("expected local and fantasy instances, got %q", output)
	}
}

// TestRunDgraphStartCommand_NewNamedInstanceRequiresPorts verifies new named instances must opt into explicit ports.
func TestRunDgraphStartCommand_NewNamedInstanceRequiresPorts(t *testing.T) {
	t.Parallel()
	originalExists := dockerContainerExistsFn
	dockerContainerExistsFn = func(context.Context, string) (bool, error) {
		return false, nil
	}
	t.Cleanup(func() {
		dockerContainerExistsFn = originalExists
	})

	err := (&Runner{}).runDgraphStartCommand(contextBackground(), []string{"--name", "fantasy"})
	if err == nil || !strings.Contains(err.Error(), "grpc-port and http-port are required") {
		t.Fatalf("expected explicit-port error, got %v", err)
	}
}

// TestRunDgraphStartCommand_ExistingInstanceUsesDiscoveredPorts verifies existing instances can be restarted without retyping ports.
func TestRunDgraphStartCommand_ExistingInstanceUsesDiscoveredPorts(t *testing.T) {
	t.Parallel()
	originalExists := dockerContainerExistsFn
	originalStart := startDgraphDockerFn
	originalList := listDgraphContainersFn
	dockerContainerExistsFn = func(context.Context, string) (bool, error) {
		return true, nil
	}
	startDgraphDockerFn = func(_ context.Context, options dgraphDockerOptions) (dgraphDockerInstance, error) {
		return dgraphDockerInstance{
			Name:     options.Name,
			Volume:   options.Volume,
			GRPCPort: 9180,
			HTTPPort: 8180,
			Addr:     "localhost:9180",
		}, nil
	}
	listDgraphContainersFn = func(context.Context) ([]dgraphContainerStatus, error) {
		return []dgraphContainerStatus{
			{Name: "hylla-dgraph-fantasy", Status: "Up 1 second", Ports: "0.0.0.0:8180->8080/tcp, 0.0.0.0:9180->9080/tcp"},
		}, nil
	}
	t.Cleanup(func() {
		dockerContainerExistsFn = originalExists
		startDgraphDockerFn = originalStart
		listDgraphContainersFn = originalList
	})

	output, err := captureStdout(func() error {
		return (&Runner{}).runDgraphStartCommand(contextBackground(), []string{"--name", "fantasy"})
	})
	if err != nil {
		t.Fatalf("runDgraphStartCommand: %v", err)
	}
	if !strings.Contains(output, "Local Dgraph ready") || !strings.Contains(output, "fantasy") || !strings.Contains(output, "9180") {
		t.Fatalf("expected ready summary with discovered ports, got %q", output)
	}
}

// TestRunDgraphDestroy_RemovesVolumeEvenWhenContainerMissing verifies destroy clears persisted data for stopped-or-missing instances.
func TestRunDgraphDestroy_RemovesVolumeEvenWhenContainerMissing(t *testing.T) {
	t.Parallel()
	originalExists := dockerContainerExistsFn
	originalRun := runDockerFn
	dockerContainerExistsFn = func(context.Context, string) (bool, error) {
		return false, nil
	}
	var calls []string
	runDockerFn = func(_ context.Context, args ...string) error {
		calls = append(calls, strings.Join(args, " "))
		return nil
	}
	t.Cleanup(func() {
		dockerContainerExistsFn = originalExists
		runDockerFn = originalRun
	})

	output, err := captureStdout(func() error {
		return (&Runner{}).runDgraphDestroy(contextBackground(), []string{"--name", "fantasy"})
	})
	if err != nil {
		t.Fatalf("runDgraphDestroy: %v", err)
	}
	if len(calls) != 1 || calls[0] != "volume rm hylla-dgraph-data-fantasy" {
		t.Fatalf("docker calls = %v", calls)
	}
	if !strings.Contains(output, "Local Dgraph destroyed") || !strings.Contains(output, "fantasy") {
		t.Fatalf("expected destroy summary, got %q", output)
	}
}
