// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"net"
	"os"
	"path/filepath"
	"reflect"
	"runtime"
	"strings"
	"testing"
	"time"
)

// TestDockerContainerQueries_UsesFakeDocker verifies container parsing with a fake docker binary.
func TestDockerContainerQueries_UsesFakeDocker(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("requires a POSIX shell to execute the fake docker script")
	}
	withFakeDocker(t, `
has_all=0
for arg in "$@"; do
  if [ "$arg" = "-a" ]; then
    has_all=1
  fi
done
if [ "$1" = "ps" ]; then
  if [ "$has_all" = "1" ]; then
    echo "alpha"
    echo "beta"
  else
    echo "alpha"
  fi
  exit 0
fi
if [ "$1" = "start" ] || [ "$1" = "run" ]; then
  exit 0
fi
echo "unexpected args" >&2
exit 1
`)

	ctx := context.Background()
	names, err := dockerContainerNames(ctx, "ps", "-a", "--format", "{{.Names}}")
	if err != nil {
		t.Fatalf("dockerContainerNames: %v", err)
	}
	if len(names) != 2 || names[0] != "alpha" || names[1] != "beta" {
		t.Fatalf("names = %#v, want [alpha beta]", names)
	}
	exists, err := dockerContainerExists(ctx, "beta")
	if err != nil {
		t.Fatalf("dockerContainerExists: %v", err)
	}
	if !exists {
		t.Fatalf("expected beta to exist")
	}
	running, err := dockerContainerRunning(ctx, "beta")
	if err != nil {
		t.Fatalf("dockerContainerRunning: %v", err)
	}
	if running {
		t.Fatalf("expected beta to be stopped")
	}
	if err := runDocker(ctx, "start", "alpha"); err != nil {
		t.Fatalf("runDocker: %v", err)
	}
}

// TestStartDgraphDocker_NoDockerInPath verifies errors when docker is missing.
func TestStartDgraphDocker_NoDockerInPath(t *testing.T) {
	t.Setenv("PATH", t.TempDir())

	_, err := startDgraphDocker(context.Background(), dgraphDockerOptions{Name: "hylla-dgraph"})
	if err == nil {
		t.Fatalf("expected docker not found error")
	}
	if !strings.Contains(err.Error(), "docker not found") {
		t.Fatalf("error = %q, want docker not found", err.Error())
	}
}

// TestStartDgraphDocker_Timeout verifies the health check path executes with fake docker.
func TestStartDgraphDocker_Timeout(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("requires a POSIX shell to execute the fake docker script")
	}
	withFakeDocker(t, `
if [ "$1" = "ps" ]; then
  exit 0
fi
if [ "$1" = "run" ] || [ "$1" = "start" ]; then
  exit 0
fi
exit 0
`)

	grpcPort := freeTCPPort(t)
	httpPort := freeTCPPort(t)
	ctx, cancel := context.WithTimeout(context.Background(), 100*time.Millisecond)
	t.Cleanup(cancel)

	_, err := startDgraphDocker(ctx, dgraphDockerOptions{
		Name:     "hylla-dgraph-test",
		GRPCPort: grpcPort,
		HTTPPort: httpPort,
	})
	if err == nil {
		t.Fatalf("expected health check timeout error")
	}
}

// TestDgraphStandaloneCommand_Defaults verifies local standalone startup uses safe alpha tuning.
func TestDgraphStandaloneCommand_Defaults(t *testing.T) {
	got := dgraphStandaloneCommand(dgraphDockerOptions{})
	want := []string{
		"/bin/sh",
		"-lc",
		"export DGRAPH_ALPHA_WHITELIST=0.0.0.0/0; export DGRAPH_ALPHA_SECURITY=whitelist=0.0.0.0/0; dgraph zero & exec dgraph alpha --cache 'size-mb=512' --badger 'numgoroutines=4'",
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("dgraphStandaloneCommand() = %#v, want %#v", got, want)
	}
}

// TestStartDgraphDocker_NewContainerUsesTunedStandaloneCommand verifies docker run appends the tuned standalone command.
func TestStartDgraphDocker_NewContainerUsesTunedStandaloneCommand(t *testing.T) {
	if runtime.GOOS == "windows" {
		t.Skip("requires a POSIX shell to execute the fake docker script")
	}
	withFakeDocker(t, `exit 0`)
	var captured []string
	originalRunning := dockerContainerRunningFn
	originalExists := dockerContainerExistsFn
	originalRunDocker := runDockerFn
	originalWaitForHTTP := waitForDgraphHTTPFn
	dockerContainerRunningFn = func(context.Context, string) (bool, error) { return false, nil }
	dockerContainerExistsFn = func(context.Context, string) (bool, error) { return false, nil }
	runDockerFn = func(_ context.Context, args ...string) error {
		captured = append([]string(nil), args...)
		return nil
	}
	t.Cleanup(func() { dockerContainerRunningFn = originalRunning })
	t.Cleanup(func() { dockerContainerExistsFn = originalExists })
	t.Cleanup(func() { runDockerFn = originalRunDocker })
	waitForDgraphHTTPFn = func(context.Context, int) error { return nil }
	t.Cleanup(func() { waitForDgraphHTTPFn = originalWaitForHTTP })

	grpcPort := freeTCPPort(t)
	httpPort := freeTCPPort(t)
	ctx, cancel := context.WithTimeout(context.Background(), 100*time.Millisecond)
	t.Cleanup(cancel)

	_, err := startDgraphDocker(ctx, dgraphDockerOptions{
		Name:     "hylla-dgraph-test",
		GRPCPort: grpcPort,
		HTTPPort: httpPort,
	})
	if err != nil {
		t.Fatalf("startDgraphDocker: %v", err)
	}
	if len(captured) == 0 {
		t.Fatalf("expected docker run args to be captured")
	}
	got := strings.Join(captured, " ")
	if !strings.Contains(got, "/bin/sh") {
		t.Fatalf("docker run args missing shell wrapper: %q", got)
	}
	if !strings.Contains(got, "dgraph alpha --cache 'size-mb=512' --badger 'numgoroutines=4'") {
		t.Fatalf("docker run args missing tuned alpha command: %q", got)
	}
}

// withFakeDocker writes a temporary docker script and prepends it to PATH.
func withFakeDocker(t *testing.T, script string) {
	t.Helper()
	dir := t.TempDir()
	path := filepath.Join(dir, "docker")
	content := "#!/bin/sh\nset -e\n" + script + "\n"
	if err := os.WriteFile(path, []byte(content), 0o755); err != nil {
		t.Fatalf("write fake docker: %v", err)
	}
	original := os.Getenv("PATH")
	t.Setenv("PATH", dir+string(os.PathListSeparator)+original)
}

// freeTCPPort returns one currently-available localhost port for testing.
func freeTCPPort(t *testing.T) int {
	t.Helper()
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("listen on random port: %v", err)
	}
	port := listener.Addr().(*net.TCPAddr).Port
	_ = listener.Close()
	return port
}
