package gopls

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/testutil"
)

// TestClient_Definition_Fixture verifies gopls resolves fixture definitions and deps.
func TestClient_Definition_Fixture(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping gopls fixture test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	repoDir := testutil.FixtureRepoPath(t, "hylla-fixture-go")
	greeterPath := filepath.Join(repoDir, "pkg", "beta", "greeter.go")
	greeterSource, err := os.ReadFile(greeterPath)
	if err != nil {
		t.Fatalf("read greeter: %v", err)
	}

	uuidPath := filepath.Join(repoDir, "pkg", "beta", "uuid.go")
	uuidSource, err := os.ReadFile(uuidPath)
	if err != nil {
		t.Fatalf("read uuid: %v", err)
	}

	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()

	client, err := New(ctx, repoDir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = client.Close()
	})

	alphaPos, err := positionForSubstring(string(greeterSource), "Hello(")
	if err != nil {
		t.Fatalf("find alpha position: %v", err)
	}
	alphaDef, err := client.Definition(ctx, fileURI(greeterPath), alphaPos)
	if err != nil {
		t.Fatalf("alpha definition: %v", err)
	}
	if alphaDef.URI == "" {
		t.Fatalf("alpha definition URI is empty")
	}
	if !strings.Contains(alphaDef.URI, "/pkg/alpha/alpha.go") {
		t.Fatalf("expected alpha definition in alpha.go, got %q", alphaDef.URI)
	}

	uuidPos, err := positionForSubstring(string(uuidSource), "NewString(")
	if err != nil {
		t.Fatalf("find uuid position: %v", err)
	}
	uuidDef, err := client.Definition(ctx, fileURI(uuidPath), uuidPos)
	if err != nil {
		t.Fatalf("uuid definition: %v", err)
	}
	if uuidDef.URI == "" {
		t.Fatalf("uuid definition URI is empty")
	}
	if strings.HasPrefix(uuidDef.URI, fileURI(repoDir)) {
		t.Fatalf("expected uuid definition outside fixture repo, got %q", uuidDef.URI)
	}
	if !strings.Contains(strings.ToLower(uuidDef.URI), "uuid") {
		t.Fatalf("expected uuid definition URI to mention uuid, got %q", uuidDef.URI)
	}
}
