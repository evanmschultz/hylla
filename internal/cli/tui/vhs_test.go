// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"fmt"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

const (
	// vhsEnabledEnv gates expensive VHS screenshot coverage runs.
	vhsEnabledEnv = "HYLLA_TUI_VHS"
	// vhsArtifactDirEnv overrides where VHS test artifacts are written.
	vhsArtifactDirEnv = "HYLLA_TUI_VHS_ARTIFACT_DIR"
)

// vhsCase describes one VHS scenario.
type vhsCase struct {
	// Name identifies the case and its artifact directory.
	Name string
	// TapeTemplate is the template file name under internal/cli/tui/testdata/vhs.
	TapeTemplate string
	// ConfigTOML is written to the per-case config.toml.
	ConfigTOML string
	// ExpectedShots must exist after VHS completes.
	ExpectedShots []string
	// ExtraEnv holds optional environment variable overrides for VHS process.
	ExtraEnv []string
	// SkipFirstRunSentinel leaves first-run onboarding enabled for this case.
	SkipFirstRunSentinel bool
	// MCPListenAddr overrides the default TUI MCP listen address injected into tapes.
	MCPListenAddr string
	// SeedInspectSourceDir runs one local inspect before the TUI starts so update flows have a lineage to render.
	SeedInspectSourceDir bool
}

// tempDgraph tracks a temporary Docker Dgraph instance for VHS coverage.
type tempDgraph struct {
	Name     string
	GRPCAddr string
	cleanup  func()
}

// TestTUIVHS_MenuCoverage captures home-modal navigation coverage across key screens.
func TestTUIVHS_MenuCoverage(t *testing.T) {
	runVHSCase(t, vhsCase{
		Name:         "menu_coverage",
		TapeTemplate: "menu_coverage.tape",
		ConfigTOML:   vhsConfigTOML("localhost:9080"),
		ExpectedShots: []string{
			"01-home-modal.png",
			"02-chat-provider.png",
			"03-chat-model.png",
			"04-chat-mcp-select.png",
			"05-chat-workspace.png",
			"06-manage-processes-modal.png",
			"07-shortcuts-modal.png",
			"08-quit-modal.png",
		},
	})
}

// TestTUIVHS_FirstRunCoverage captures startup-prereq setup and dismissal preferences.
func TestTUIVHS_FirstRunCoverage(t *testing.T) {
	runVHSCase(t, vhsCase{
		Name:                 "first_run_coverage",
		TapeTemplate:         "first_run_coverage.tape",
		ConfigTOML:           vhsConfigTOMLWithOptions("localhost:9080", true, true),
		SkipFirstRunSentinel: true,
		ExpectedShots: []string{
			"01-startup-setup-modal.png",
			"02-startup-disabled-modal.png",
			"03-home-modal.png",
			"04-chat-provider-screen.png",
		},
	})
}

// TestTUIVHS_EnvCoverage captures API key entry branches for existing and replacement values.
func TestTUIVHS_EnvCoverage(t *testing.T) {
	runVHSCase(t, vhsCase{
		Name:         "env_coverage",
		TapeTemplate: "env_coverage.tape",
		ConfigTOML:   vhsConfigTOML("localhost:9080"),
		ExpectedShots: []string{
			"01-env-key-select.png",
			"02-env-use-existing.png",
			"03-env-using-existing-modal.png",
			"04-env-saved-modal.png",
		},
		ExtraEnv: []string{
			"OPENAI_API_KEY=vhs-existing-openai-key",
		},
	})
}

// TestTUIVHS_RuntimeCoverage captures running MCP and ingest log views with a temporary Dgraph container.
func TestTUIVHS_RuntimeCoverage(t *testing.T) {
	container, err := startTempDgraphContainer()
	if err != nil {
		t.Skipf("skip runtime VHS coverage: %v", err)
	}
	t.Cleanup(container.cleanup)
	mcpListenAddr, err := reserveLocalTCPListenAddr()
	if err != nil {
		t.Skipf("skip runtime VHS coverage: %v", err)
	}
	runVHSCase(t, vhsCase{
		Name:          "runtime_coverage",
		TapeTemplate:  "runtime_coverage.tape",
		ConfigTOML:    vhsConfigTOML(container.GRPCAddr),
		MCPListenAddr: mcpListenAddr,
		ExpectedShots: []string{
			"01-home-modal.png",
			"02-start-mcp-work-screen.png",
			"03-graph-chat-screen.png",
			"04-graph-chat-response.png",
			"05-manage-root-modal.png",
			"06-manage-processes-modal.png",
			"07-shortcuts-modal.png",
			"08-close-chat-modal.png",
			"09-no-chats-view.png",
			"10-status-screen.png",
			"11-quit-modal.png",
		},
	})
}

// TestTUIVHS_UpdateCoverage captures the update manager and in-screen policy adoption flow.
func TestTUIVHS_UpdateCoverage(t *testing.T) {
	container, err := startTempDgraphContainer()
	if err != nil {
		t.Skipf("skip update VHS coverage: %v", err)
	}
	t.Cleanup(container.cleanup)
	runVHSCase(t, vhsCase{
		Name:                 "update_coverage",
		TapeTemplate:         "update_coverage.tape",
		ConfigTOML:           vhsConfigTOML(container.GRPCAddr),
		SeedInspectSourceDir: true,
		ExpectedShots: []string{
			"01-home-modal.png",
			"02-update-screen.png",
			"03-update-policy-modal.png",
			"04-update-policy-work-screen.png",
			"05-update-policy-saved-modal.png",
			"06-update-screen-refreshed.png",
		},
	})
}

// runVHSCase builds hylla, materializes a tape, and asserts expected screenshots.
func runVHSCase(t *testing.T, tc vhsCase) {
	t.Helper()
	if os.Getenv(vhsEnabledEnv) != "1" {
		t.Skip("set HYLLA_TUI_VHS=1 to run VHS screenshot coverage")
	}
	if _, err := exec.LookPath("vhs"); err != nil {
		t.Skip("vhs binary not found in PATH")
	}
	repoRoot, err := findHyllaRepoRoot()
	if err != nil {
		t.Fatalf("find repo root: %v", err)
	}
	runDir, err := resolveVHSRunDir(repoRoot, tc.Name)
	if err != nil {
		t.Fatalf("resolve run dir: %v", err)
	}
	workDir := filepath.Join(runDir, "work")
	if err := os.MkdirAll(workDir, 0o755); err != nil {
		t.Fatalf("mkdir work dir: %v", err)
	}

	hyllaBin := filepath.Join(workDir, "hylla")
	if err := runCommand(repoRoot, "go", "build", "-o", hyllaBin, "./cmd/hylla"); err != nil {
		t.Fatalf("build hylla: %v", err)
	}
	ingestRepoPath := filepath.Join(workDir, "ingest-repo")
	if err := prepareVHSIngestRepo(repoRoot, ingestRepoPath); err != nil {
		t.Fatalf("prepare ingest repo: %v", err)
	}

	configPath := filepath.Join(workDir, "config.toml")
	if err := os.WriteFile(configPath, []byte(tc.ConfigTOML), 0o600); err != nil {
		t.Fatalf("write config: %v", err)
	}

	hyllaHome := filepath.Join(workDir, ".hylla")
	if err := os.MkdirAll(hyllaHome, 0o755); err != nil {
		t.Fatalf("mkdir hylla home: %v", err)
	}
	firstRunSentinel := filepath.Join(hyllaHome, ".first_run_seen")
	if tc.SkipFirstRunSentinel {
		if err := os.Remove(firstRunSentinel); err != nil && !os.IsNotExist(err) {
			t.Fatalf("remove first-run sentinel: %v", err)
		}
	} else {
		if err := os.WriteFile(firstRunSentinel, []byte("seen\n"), 0o600); err != nil {
			t.Fatalf("write first-run sentinel: %v", err)
		}
	}
	if tc.SeedInspectSourceDir {
		if err := seedVHSInspect(repoRoot, hyllaBin, configPath, ingestRepoPath, hyllaHome); err != nil {
			t.Fatalf("seed inspect: %v", err)
		}
	}

	shotDir := filepath.Join(runDir, "shots")
	if err := os.RemoveAll(shotDir); err != nil {
		t.Fatalf("clear shots dir: %v", err)
	}
	if err := os.MkdirAll(shotDir, 0o755); err != nil {
		t.Fatalf("mkdir shots dir: %v", err)
	}
	outputGIF := filepath.Join(runDir, tc.Name+".gif")

	tapePath, err := materializeVHSTape(repoRoot, runDir, tc.TapeTemplate, hyllaBin, configPath, ingestRepoPath, shotDir, outputGIF, tc.MCPListenAddr)
	if err != nil {
		t.Fatalf("materialize tape: %v", err)
	}

	vhsCmd := exec.Command("vhs", tapePath)
	vhsCmd.Dir = repoRoot
	vhsCmd.Env = append(os.Environ(), "HYLLA_HOME="+hyllaHome)
	vhsCmd.Env = append(vhsCmd.Env, tc.ExtraEnv...)
	output, err := vhsCmd.CombinedOutput()
	if err != nil {
		t.Fatalf("run vhs: %v\n%s", err, string(output))
	}

	for _, name := range tc.ExpectedShots {
		path := filepath.Join(shotDir, name)
		if _, err := os.Stat(path); err != nil {
			t.Fatalf("missing screenshot %s: %v", path, err)
		}
	}
}

// resolveVHSRunDir resolves and creates a stable scenario-specific artifact directory.
func resolveVHSRunDir(repoRoot, caseName string) (string, error) {
	if strings.TrimSpace(caseName) == "" {
		caseName = "vhs"
	}
	base := ""
	if override := strings.TrimSpace(os.Getenv(vhsArtifactDirEnv)); override != "" {
		if !filepath.IsAbs(override) {
			override = filepath.Join(repoRoot, override)
		}
		abs, err := filepath.Abs(override)
		if err != nil {
			return "", err
		}
		base = abs
	} else {
		base = filepath.Join(os.TempDir(), "hylla-vhs")
	}
	runDir := filepath.Join(base, caseName)
	if err := os.MkdirAll(runDir, 0o755); err != nil {
		return "", err
	}
	return filepath.Clean(runDir), nil
}

// materializeVHSTape expands placeholders in a tape template into a concrete tape file.
func materializeVHSTape(repoRoot, runDir, templateFile, hyllaBin, configPath, ingestRepoPath, shotDir, outputGIF string, mcpListenAddr string) (string, error) {
	templatePath := filepath.Join(repoRoot, "internal", "cli", "tui", "testdata", "vhs", templateFile)
	raw, err := os.ReadFile(templatePath)
	if err != nil {
		return "", err
	}
	mcpListenAddr = strings.TrimSpace(mcpListenAddr)
	if mcpListenAddr == "" {
		mcpListenAddr = ":7389"
	}
	replacer := strings.NewReplacer(
		"__REPO_ROOT__", escapePathForTape(repoRoot),
		"__HYLLA_BIN__", escapePathForTape(hyllaBin),
		"__HYLLA_CONFIG__", escapePathForTape(configPath),
		"__INGEST_REPO__", escapePathForTape(ingestRepoPath),
		"__SHOT_DIR__", escapePathForTape(shotDir),
		"__OUTPUT_GIF__", escapePathForTape(outputGIF),
		"__MCP_LISTEN_ADDR__", escapePathForTape(mcpListenAddr),
	)
	expanded := replacer.Replace(string(raw))
	tapePath := filepath.Join(runDir, strings.TrimSuffix(templateFile, filepath.Ext(templateFile))+".generated.tape")
	if err := os.WriteFile(tapePath, []byte(expanded), 0o600); err != nil {
		return "", err
	}
	return tapePath, nil
}

// reserveLocalTCPListenAddr reserves and returns an available local TCP listen address.
func reserveLocalTCPListenAddr() (string, error) {
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return "", err
	}
	defer func() {
		_ = listener.Close()
	}()
	addr, ok := listener.Addr().(*net.TCPAddr)
	if !ok || addr == nil || addr.Port <= 0 {
		return "", fmt.Errorf("unexpected listener address %v", listener.Addr())
	}
	return fmt.Sprintf(":%d", addr.Port), nil
}

// prepareVHSIngestRepo creates a tiny local git repo for deterministic ingest scenarios.
func prepareVHSIngestRepo(_ string, dest string) error {
	if err := os.RemoveAll(dest); err != nil {
		return err
	}
	if err := os.MkdirAll(dest, 0o755); err != nil {
		return err
	}
	files := map[string]string{
		"go.mod": "module example.com/hylla/vhsrepo\n\ngo 1.25\n",
		"lib/lib.go": `package lib

// Add returns the sum of two integers.
func Add(a, b int) int {
	return a + b
}
`,
		"lib/use.go": `package lib

// AddThree returns the sum of three integers.
func AddThree(a, b, c int) int {
	return Add(Add(a, b), c)
}
`,
	}
	for path, content := range files {
		target := filepath.Join(dest, path)
		if err := os.MkdirAll(filepath.Dir(target), 0o755); err != nil {
			return err
		}
		if err := os.WriteFile(target, []byte(content), 0o600); err != nil {
			return err
		}
	}
	if _, err := runCommandOutput(dest, "git", "init"); err != nil {
		return err
	}
	if _, err := runCommandOutput(dest, "git", "add", "."); err != nil {
		return err
	}
	if _, err := runCommandOutput(
		dest,
		"git",
		"-c", "user.name=hylla-vhs",
		"-c", "user.email=hylla-vhs@example.com",
		"commit",
		"--no-gpg-sign",
		"-m",
		"init",
	); err != nil {
		return err
	}
	return nil
}

// escapePathForTape escapes backslashes so VHS tape literals remain valid.
func escapePathForTape(path string) string {
	return strings.ReplaceAll(path, "\\", "\\\\")
}

// runCommand executes a command in a specific working directory.
func runCommand(workdir string, name string, args ...string) error {
	_, err := runCommandOutput(workdir, name, args...)
	return err
}

// runCommandOutput executes a command and returns combined output.
func runCommandOutput(workdir string, name string, args ...string) (string, error) {
	return runCommandOutputWithEnv(workdir, nil, name, args...)
}

// runCommandOutputWithEnv executes a command with extra environment variables and returns combined output.
func runCommandOutputWithEnv(workdir string, env []string, name string, args ...string) (string, error) {
	cmd := exec.Command(name, args...)
	cmd.Dir = workdir
	if len(env) > 0 {
		cmd.Env = append(os.Environ(), env...)
	}
	output, err := cmd.CombinedOutput()
	if err != nil {
		return string(output), &commandError{
			Command: name + " " + strings.Join(args, " "),
			Output:  string(output),
			Err:     err,
		}
	}
	return string(output), nil
}

// seedVHSInspect runs one deterministic local inspect so update VHS coverage has lineage metadata to render.
func seedVHSInspect(repoRoot string, hyllaBin string, configPath string, ingestRepoPath string, hyllaHome string) error {
	_, err := runCommandOutputWithEnv(
		repoRoot,
		[]string{"HYLLA_HOME=" + hyllaHome},
		hyllaBin,
		"--config",
		configPath,
		"inspect",
		"--source-dir",
		ingestRepoPath,
		"--graph",
		"local",
	)
	return err
}

// commandError carries command output for failures.
type commandError struct {
	Command string
	Output  string
	Err     error
}

// Error formats command failure details.
func (e *commandError) Error() string {
	if e == nil {
		return "command failed"
	}
	return e.Command + ": " + e.Err.Error() + "\n" + e.Output
}

// findHyllaRepoRoot resolves the repository root for VHS test assets.
func findHyllaRepoRoot() (string, error) {
	cwd, err := os.Getwd()
	if err != nil {
		return "", err
	}
	for dir := cwd; ; dir = filepath.Dir(dir) {
		if _, err := os.Stat(filepath.Join(dir, "go.mod")); err == nil {
			if strings.HasPrefix(filepath.ToSlash(dir), filepath.ToSlash(cwd)) || strings.HasPrefix(filepath.ToSlash(cwd), filepath.ToSlash(dir)) {
				return dir, nil
			}
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			break
		}
	}
	return "", os.ErrNotExist
}

// startTempDgraphContainer launches a temporary Dgraph standalone container for runtime VHS coverage.
func startTempDgraphContainer() (*tempDgraph, error) {
	if _, err := exec.LookPath("docker"); err != nil {
		return nil, err
	}
	name := fmt.Sprintf("hylla-vhs-%d", time.Now().UnixNano())
	if _, err := runCommandOutput("", "docker", "run", "-d", "--name", name, "-p", "0:8080", "-p", "0:9080", "dgraph/standalone:v25.1.0"); err != nil {
		return nil, err
	}
	cleanup := func() {
		_, _ = runCommandOutput("", "docker", "rm", "-f", name)
	}
	grpcPort, err := dockerMappedPort(name, "9080")
	if err != nil {
		cleanup()
		return nil, err
	}
	httpPort, err := dockerMappedPort(name, "8080")
	if err != nil {
		cleanup()
		return nil, err
	}
	if err := waitForHTTPHealth("http://localhost:"+httpPort+"/health", 30*time.Second); err != nil {
		cleanup()
		return nil, err
	}
	return &tempDgraph{
		Name:     name,
		GRPCAddr: "localhost:" + grpcPort,
		cleanup:  cleanup,
	}, nil
}

// dockerMappedPort resolves the host port for a published container port.
func dockerMappedPort(containerName, containerPort string) (string, error) {
	output, err := runCommandOutput("", "docker", "port", containerName, containerPort)
	if err != nil {
		return "", err
	}
	line := strings.TrimSpace(strings.Split(output, "\n")[0])
	if line == "" {
		return "", fmt.Errorf("docker port returned empty mapping for %s:%s", containerName, containerPort)
	}
	idx := strings.LastIndex(line, ":")
	if idx < 0 || idx == len(line)-1 {
		return "", fmt.Errorf("unexpected docker port mapping %q", line)
	}
	return strings.TrimSpace(line[idx+1:]), nil
}

// waitForHTTPHealth polls an HTTP endpoint until it returns a 2xx status or times out.
func waitForHTTPHealth(url string, timeout time.Duration) error {
	deadline := time.Now().Add(timeout)
	client := &http.Client{Timeout: 2 * time.Second}
	for time.Now().Before(deadline) {
		resp, err := client.Get(url)
		if err == nil {
			_ = resp.Body.Close()
			if resp.StatusCode >= 200 && resp.StatusCode < 300 {
				return nil
			}
		}
		time.Sleep(500 * time.Millisecond)
	}
	return fmt.Errorf("timed out waiting for health endpoint %s", url)
}

// vhsConfigTOML returns deterministic config for VHS coverage with home-modal startup.
func vhsConfigTOML(grpcAddr string) string {
	return vhsConfigTOMLWithOptions(grpcAddr, false, true)
}

// vhsConfigTOMLWithOptions returns deterministic config for VHS coverage with TUI startup controls.
func vhsConfigTOMLWithOptions(grpcAddr string, showPrereq bool, showHome bool) string {
	grpcAddr = strings.TrimSpace(grpcAddr)
	if grpcAddr == "" {
		grpcAddr = "localhost:9080"
	}
	return fmt.Sprintf(`
[dgraph]
addr = %q

[mcp]
default_graph = "local"

[graphs.local]
backend = "dgraph"
addr = %q

[providers.openai]
driver = "fantasy"
type = "openai"
api_key_env = "OPENAI_API_KEY"
skip_auth = true

[chat]
provider_ref = "openai"
model = "gpt-5-mini"

[enrichment]
provider_ref = "openai"
model = "gpt-5-mini"

[embedding]
provider_ref = "openai"
model = "text-embedding-3-small"

[tui]
show_prereq_setup_on_startup = %t
show_home_on_startup = %t
confirm_auto_ports = true
	`, grpcAddr, grpcAddr, showPrereq, showHome)
}
