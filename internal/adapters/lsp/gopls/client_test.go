package gopls

import (
	"context"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	golang "github.com/evanmschultz/hylla/internal/lang/go"
)

// TestClient_Definition_Smoke verifies gopls resolves a local definition.
func TestClient_Definition_Smoke(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping gopls integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	source := `package main

func helper() {}

func main() {
	helper()
}
`
	mainPath := filepath.Join(dir, "main.go")
	if err := os.WriteFile(mainPath, []byte(source), 0o600); err != nil {
		t.Fatalf("write main.go: %v", err)
	}

	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()

	client, err := New(ctx, dir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = client.Close()
	})

	pos, err := positionForSubstring(source, "helper()")
	if err != nil {
		t.Fatalf("find position: %v", err)
	}
	fileURI := fileURI(mainPath)

	def, err := client.Definition(ctx, fileURI, pos)
	if err != nil {
		t.Fatalf("definition: %v", err)
	}
	if def.URI == "" {
		t.Fatalf("definition URI is empty")
	}
}

// TestClient_Definition_SuccessDoesNotLogRequestTrace verifies successful requests do not emit per-request debug chatter.
func TestClient_Definition_SuccessDoesNotLogRequestTrace(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping gopls integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	source := `package main

func helper() {}

func main() {
	helper()
}
`
	mainPath := filepath.Join(dir, "main.go")
	if err := os.WriteFile(mainPath, []byte(source), 0o600); err != nil {
		t.Fatalf("write main.go: %v", err)
	}

	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()

	logger := &recordingLogger{}
	client, err := New(ctx, dir, WithLogger(logger), WithDebugLogging(false))
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = client.Close()
	})

	pos, err := positionForSubstring(source, "helper()")
	if err != nil {
		t.Fatalf("find position: %v", err)
	}
	if _, err := client.Definition(ctx, fileURI(mainPath), pos); err != nil {
		t.Fatalf("definition: %v", err)
	}
	for _, msg := range logger.messages {
		if strings.Contains(msg, "gopls definition") {
			t.Fatalf("unexpected per-request success log: %#v", logger.messages)
		}
	}
}

// TestClient_StartupTimeoutDoesNotKillProcess verifies a short startup context
// only bounds initialization and does not terminate a healthy gopls process
// after startup completes.
func TestClient_StartupTimeoutDoesNotKillProcess(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping gopls integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	source := `package main

func helper() {}

func main() {
	helper()
}
`
	mainPath := filepath.Join(dir, "main.go")
	if err := os.WriteFile(mainPath, []byte(source), 0o600); err != nil {
		t.Fatalf("write main.go: %v", err)
	}

	startupCtx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()

	client, err := New(startupCtx, dir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = client.Close()
	})

	time.Sleep(3 * time.Second)

	pos, err := positionForSubstring(source, "helper()")
	if err != nil {
		t.Fatalf("find position: %v", err)
	}

	reqCtx, reqCancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer reqCancel()

	if _, err := client.Definition(reqCtx, fileURI(mainPath), pos); err != nil {
		t.Fatalf("definition after startup timeout: %v", err)
	}
}

// positionForSubstring computes the LSP position of the first needle occurrence.
func positionForSubstring(source, needle string) (golang.Position, error) {
	idx := strings.Index(source, needle)
	if idx == -1 {
		return golang.Position{}, fmt.Errorf("substring not found")
	}
	line := 0
	col := 0
	for i := 0; i < idx; i++ {
		if source[i] == '\n' {
			line++
			col = 0
			continue
		}
		col++
	}
	return golang.Position{Line: line, Column: col}, nil
}
