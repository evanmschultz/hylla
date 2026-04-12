//go:build mage

// Package main defines Mage targets for tracked Hylla automation.
package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/evanmschultz/laslig"
	"github.com/evanmschultz/laslig/gotestout"
	"github.com/magefile/mage/mg"
)

// Default is the default Mage target.
var Default = Check

// UI groups specialist TUI verification targets.
type UI mg.Namespace

// Dgraph groups local Docker-managed Dgraph instance targets.
type Dgraph mg.Namespace

const (
	// coverageThreshold is the minimum allowed total statement coverage.
	coverageThreshold = 70.0
	// fixtureDir is the local checkout path used for cloned test fixture repos.
	fixtureDir = ".test-fixtures"
	// fixtureGoName is the primary single-module fixture repository name.
	fixtureGoName = "hylla-fixture-go"
	// fixtureGoRepo is the Git remote used for the primary fixture repository.
	fixtureGoRepo = "https://github.com/evanmschultz/hylla-fixture-go.git"
	// fixtureGo2Name is the multi-module fixture repository name.
	fixtureGo2Name = "hylla-fixture-go-2"
	// fixtureGo2Repo is the Git remote used for the multi-module fixture repository.
	fixtureGo2Repo = "https://github.com/evanmschultz/hylla-fixture-go-2.git"
	// gofumptVersion pins the formatter used by local and CI verification.
	gofumptVersion = "v0.9.2"
	// goplsVersion pins the gopls binary expected by live MCP coverage.
	goplsVersion = "v0.21.1"
	// golangciLintVersion pins the linter used by local and CI verification.
	golangciLintVersion = "v2.11.4"
	// mageVersion pins the Mage bootstrap version used by CI.
	mageVersion = "v1.17.0"
	// devDgraphName is the long-lived local Dgraph container used by run/dev flows.
	devDgraphName = "hylla-dgraph"
	// devDgraphVolume is the Docker volume used by the long-lived local Dgraph container.
	devDgraphVolume = "hylla-dgraph-data"
	// devDgraphImage is the Docker image used for the long-lived local Dgraph container.
	devDgraphImage = "dgraph/standalone:v25.1.0"
	// devDgraphInstanceName is the named Dgraph instance reserved for checkout-local mage dev runs.
	devDgraphInstanceName = "dev"
	// defaultDgraphInstanceName is the canonical local instance name used by run/dev flows.
	defaultDgraphInstanceName = "local"
	// defaultDgraphGRPCPort is the default local Dgraph gRPC port.
	defaultDgraphGRPCPort = 9080
	// defaultDgraphHTTPPort is the default local Dgraph HTTP port.
	defaultDgraphHTTPPort = 8080
	// devDgraphGRPCPort keeps checkout-local mage dev on a separate Dgraph instance from the stable dogfood runtime.
	devDgraphGRPCPort = 9180
	// devDgraphHTTPPort keeps checkout-local mage dev on a separate Dgraph HTTP port from the stable dogfood runtime.
	devDgraphHTTPPort = 8180
	// defaultInspectFixture is the default fixture repo used by the inspect helper target.
	defaultInspectFixture = fixtureGoName
	// defaultVHSArtifactDir is the default output directory for VHS artifact captures.
	defaultVHSArtifactDir = ".tmp/vhs-artifacts"
	// defaultVHSRunPattern is the default go test pattern for VHS scenarios.
	defaultVHSRunPattern = "TestTUIVHS_"
	// devMCPListenAddr keeps checkout-local dev MCP on a separate endpoint from the stable dogfood runtime.
	devMCPListenAddr = ":17389"
	// liveLLMEnv is the env var that enables llm_live tests.
	liveLLMEnv = "HYLLA_LLM_LIVE"
	// liveLLMScopeEnv is the env var that narrows llm_live execution in CI/local runs.
	liveLLMScopeEnv = "HYLLA_LLM_SCOPE"
	// summaryProviderEnv is the env var used by the inspect target to override summary providers.
	summaryProviderEnv = "HYLLA_SUMMARY_PROVIDER"
	// inspectModeEnv is the env var used by the inspect target to override enrichment mode.
	inspectModeEnv = "HYLLA_INSPECT_ENRICHMENT_MODE"
	// uiGoldenUpdateEnv is the env var that flips UI golden snapshots into update mode.
	uiGoldenUpdateEnv = "HYLLA_UI_GOLDEN_UPDATE"
	// uiVHSRunEnv is the env var that overrides the UI VHS go test run filter.
	uiVHSRunEnv = "HYLLA_TUI_VHS_RUN"
	// uiVHSDirEnv is the env var that overrides the UI VHS artifact directory.
	uiVHSDirEnv = "HYLLA_TUI_VHS_ARTIFACT_DIR"
	// defaultGoTestTimeout keeps integration-heavy packages off the Go tool default ten-minute deadline in CI.
	defaultGoTestTimeout = 20 * time.Minute
	// firstVisibleOutputUpdateDelay bounds how long output-handoff spinners wait before refreshing their text.
	firstVisibleOutputUpdateDelay = 1200 * time.Millisecond
	// minTestSpinnerVisibleDuration keeps the transient test spinner visible long enough to notice in styled terminals.
	minTestSpinnerVisibleDuration = 200 * time.Millisecond
)

var (
	// coverageTotalPattern extracts the total coverage percentage from go tool cover output.
	coverageTotalPattern = regexp.MustCompile(`^total:\s+\(statements\)\s+([0-9.]+)%$`)
	// ignoredWalkDirs are local or generated directories skipped by gofumpt file discovery.
	ignoredWalkDirs = map[string]struct{}{
		".git":           {},
		".codex":         {},
		".hylla":         {},
		".test-fixtures": {},
		".tmp":           {},
		"worklogs":       {},
	}
	// dgraphInstancePattern constrains human-provided instance names to Docker-safe, shell-friendly characters.
	dgraphInstancePattern = regexp.MustCompile(`^[a-z0-9][a-z0-9._-]*$`)
	// dockerPortPattern extracts host and container ports from docker ps port summaries.
	dockerPortPattern = regexp.MustCompile(`(?:^|:)(\d+)->(\d+)/tcp`)
)

// Bootstrap installs the pinned Go tooling required by local and CI verification.
func Bootstrap() error {
	printer := newPrinter()
	tools := []struct {
		label   string
		pkg     string
		version string
	}{
		{label: "gofumpt", pkg: "mvdan.cc/gofumpt", version: gofumptVersion},
		{label: "gopls", pkg: "golang.org/x/tools/gopls", version: goplsVersion},
		{label: "golangci-lint", pkg: "github.com/golangci/golangci-lint/v2/cmd/golangci-lint", version: golangciLintVersion},
	}
	for _, tool := range tools {
		if err := runQuietSpinnerEnv(
			printer,
			nil,
			fmt.Sprintf("Installing %s %s", tool.label, tool.version),
			fmt.Sprintf("Installed %s %s", tool.label, tool.version),
			"go",
			"install",
			tool.pkg+"@"+tool.version,
		); err != nil {
			return err
		}
	}
	if err := printer.Notice(laslig.Notice{
		Level: laslig.NoticeSuccessLevel,
		Title: "Bootstrap complete",
		Body:  "Pinned Go tooling is installed and ready for Mage verification.",
	}); err != nil {
		return fmt.Errorf("write bootstrap success: %w", err)
	}
	return nil
}

// Fix formats tracked Go sources with gofumpt.
func Fix() error {
	printer := newPrinter()
	if err := requireCommands("gofumpt"); err != nil {
		return err
	}
	if err := printer.Section("Fix"); err != nil {
		return fmt.Errorf("render fix section: %w", err)
	}
	files, err := goFiles(".")
	if err != nil {
		return err
	}
	if len(files) == 0 {
		return nil
	}
	args := append([]string{"-w"}, files...)
	return runQuietSpinnerEnv(printer, nil, "Formatting tracked Go sources", "Tracked Go sources formatted", "gofumpt", args...)
}

// Build compiles the Hylla CLI binary.
func Build() error {
	printer := newPrinter()
	if err := printer.Section("Build"); err != nil {
		return fmt.Errorf("render build section: %w", err)
	}
	return buildBinary(printer)
}

// Install builds the Hylla CLI and copies it into the active Go bin directory.
func Install() error {
	printer := newPrinter()
	if err := printer.Section("Install"); err != nil {
		return fmt.Errorf("render install section: %w", err)
	}
	if err := buildBinary(printer); err != nil {
		return err
	}
	installPath, err := resolveInstallPath()
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(installPath), 0o755); err != nil {
		return fmt.Errorf("create install dir: %w", err)
	}
	if err := copyExecutableFile("hylla", installPath); err != nil {
		return err
	}
	return printer.KV(laslig.KV{
		Title: "Installed Hylla CLI",
		Pairs: []laslig.Field{
			{Label: "binary", Value: installPath},
			{Label: "runtime", Value: "~/.hylla", Identifier: true},
			{Label: "mode", Value: "temporary stable install via mage install"},
		},
	})
}

// List prints managed local Dgraph instances discovered from Docker.
func (Dgraph) List() error {
	printer := newPrinter()
	if err := printer.Section("Dgraph"); err != nil {
		return fmt.Errorf("render dgraph list section: %w", err)
	}
	return renderDgraphListTable(printer)
}

// Help explains the checkout-local Dgraph model and points operators at the CLI-first lifecycle surface.
func (Dgraph) Help() error {
	printer := newPrinter()
	if err := printer.Section("Dgraph"); err != nil {
		return fmt.Errorf("render dgraph help section: %w", err)
	}
	return renderDgraphHelp(printer)
}

// Clean removes the default local Dgraph container and volume without recreating them.
func (Dgraph) Clean() error {
	printer := newPrinter()
	if err := printer.Section("Dgraph"); err != nil {
		return fmt.Errorf("render dgraph clean section: %w", err)
	}
	spec, err := resolveNamedDgraphInstance(defaultDgraphInstanceName)
	if err != nil {
		return err
	}
	if exists, err := hasContainer(spec.ContainerName); err != nil {
		return err
	} else if exists {
		if err := runQuietSpinnerEnv(printer, nil, "Removing local Dgraph container", "Removed local Dgraph container", "docker", "rm", "-f", spec.ContainerName); err != nil {
			return err
		}
	}
	if err := runQuietSpinnerEnv(printer, nil, "Removing local Dgraph volume", "Removed local Dgraph volume", "docker", "volume", "rm", spec.VolumeName); err != nil {
		var exitErr *exec.ExitError
		if !errors.As(err, &exitErr) {
			return err
		}
	}
	return printer.KV(laslig.KV{
		Title: "Cleaned local Dgraph",
		Pairs: []laslig.Field{
			{Label: "instance", Value: spec.InstanceName, Identifier: true},
			{Label: "container", Value: spec.ContainerName, Identifier: true},
			{Label: "volume", Value: spec.VolumeName, Identifier: true},
		},
	})
}

// Start launches or restarts one named local Dgraph instance.
func (Dgraph) Start(name string, grpcPort int, httpPort int) error {
	printer := newPrinter()
	if err := printer.Section("Dgraph"); err != nil {
		return fmt.Errorf("render dgraph start section: %w", err)
	}
	if isHelpArg(name) {
		return renderDgraphStartHelp(printer)
	}
	spec, err := newDgraphInstanceSpec(name, grpcPort, httpPort)
	if err != nil {
		return err
	}
	return ensureDgraphInstance(printer, spec)
}

// Stop stops and removes one named local Dgraph container while preserving its volume.
func (Dgraph) Stop(name string) error {
	printer := newPrinter()
	if err := printer.Section("Dgraph"); err != nil {
		return fmt.Errorf("render dgraph stop section: %w", err)
	}
	if isHelpArg(name) {
		return renderDgraphSelectionHelp(printer, "stop")
	}
	spec, err := resolveNamedDgraphInstance(name)
	if err != nil {
		return err
	}
	exists, err := hasContainer(spec.ContainerName)
	if err != nil {
		return err
	}
	if !exists {
		return printer.Notice(laslig.Notice{
			Level: laslig.NoticeInfoLevel,
			Title: "Dgraph instance not found",
			Body:  fmt.Sprintf("No container exists for instance %q.", spec.InstanceName),
		})
	}
	if err := runQuietSpinnerEnv(printer, nil, fmt.Sprintf("Stopping Dgraph instance %s", spec.InstanceName), fmt.Sprintf("Stopped Dgraph instance %s", spec.InstanceName), "docker", "rm", "-f", spec.ContainerName); err != nil {
		return err
	}
	return printer.KV(laslig.KV{
		Title: "Stopped instance",
		Pairs: []laslig.Field{
			{Label: "instance", Value: spec.InstanceName, Identifier: true},
			{Label: "container", Value: spec.ContainerName, Identifier: true},
			{Label: "volume", Value: spec.VolumeName, Identifier: true},
		},
	})
}

// Destroy stops and removes one named local Dgraph instance, including its volume, without restarting it.
func (Dgraph) Destroy(name string) error {
	printer := newPrinter()
	if err := printer.Section("Dgraph"); err != nil {
		return fmt.Errorf("render dgraph destroy section: %w", err)
	}
	if isHelpArg(name) {
		return renderDgraphSelectionHelp(printer, "destroy")
	}
	spec, err := resolveNamedDgraphInstance(name)
	if err != nil {
		return renderDgraphDestroyError(printer, err)
	}
	if exists, err := hasContainer(spec.ContainerName); err != nil {
		return renderDgraphDestroyError(printer, err)
	} else if exists {
		if err := runQuietSpinnerEnv(printer, nil, fmt.Sprintf("Removing Dgraph container %s", spec.InstanceName), fmt.Sprintf("Removed Dgraph container %s", spec.InstanceName), "docker", "rm", "-f", spec.ContainerName); err != nil {
			return renderDgraphDestroyError(printer, err)
		}
	}
	if err := runQuietSpinnerEnv(printer, nil, fmt.Sprintf("Removing Dgraph volume %s", spec.InstanceName), fmt.Sprintf("Removed Dgraph volume %s", spec.InstanceName), "docker", "volume", "rm", spec.VolumeName); err != nil {
		var exitErr *exec.ExitError
		if !errors.As(err, &exitErr) {
			return renderDgraphDestroyError(printer, err)
		}
	}
	return printer.KV(laslig.KV{
		Title: "Destroyed instance",
		Pairs: []laslig.Field{
			{Label: "instance", Value: spec.InstanceName, Identifier: true},
			{Label: "container", Value: spec.ContainerName, Identifier: true},
			{Label: "volume", Value: spec.VolumeName, Identifier: true},
		},
	})
}

// Reset wipes one named local Dgraph instance and recreates it with the same or default ports.
func (Dgraph) Reset(name string) error {
	printer := newPrinter()
	if err := printer.Section("Dgraph"); err != nil {
		return fmt.Errorf("render dgraph reset section: %w", err)
	}
	if isHelpArg(name) {
		return renderDgraphSelectionHelp(printer, "reset")
	}
	spec, err := resolveDgraphInstanceForReset(name)
	if err != nil {
		if renderErr := renderDgraphResetError(printer, err); renderErr != nil {
			return renderErr
		}
		return err
	}
	if exists, err := hasContainer(spec.ContainerName); err != nil {
		if renderErr := renderDgraphResetError(printer, err); renderErr != nil {
			return renderErr
		}
		return err
	} else if exists {
		if err := runQuietSpinnerEnv(printer, nil, fmt.Sprintf("Removing Dgraph container %s", spec.InstanceName), fmt.Sprintf("Removed Dgraph container %s", spec.InstanceName), "docker", "rm", "-f", spec.ContainerName); err != nil {
			if renderErr := renderDgraphResetError(printer, err); renderErr != nil {
				return renderErr
			}
			return err
		}
	}
	if err := runQuietSpinnerEnv(printer, nil, fmt.Sprintf("Removing Dgraph volume %s", spec.InstanceName), fmt.Sprintf("Removed Dgraph volume %s", spec.InstanceName), "docker", "volume", "rm", spec.VolumeName); err != nil {
		var exitErr *exec.ExitError
		if !errors.As(err, &exitErr) {
			if renderErr := renderDgraphResetError(printer, err); renderErr != nil {
				return renderErr
			}
			return err
		}
	}
	if err := ensureDgraphInstance(printer, spec); err != nil {
		if renderErr := renderDgraphResetError(printer, err); renderErr != nil {
			return renderErr
		}
		return err
	}
	return nil
}

// Logs streams docker logs for one named local Dgraph instance.
func (Dgraph) Logs(name string) error {
	printer := newPrinter()
	if err := printer.Section("Dgraph"); err != nil {
		return fmt.Errorf("render dgraph logs section: %w", err)
	}
	if isHelpArg(name) {
		return renderDgraphSelectionHelp(printer, "logs")
	}
	spec, err := resolveNamedDgraphInstance(name)
	if err != nil {
		return err
	}
	exists, err := hasContainer(spec.ContainerName)
	if err != nil {
		return err
	}
	if !exists {
		return fmt.Errorf("dgraph instance %q not found", spec.InstanceName)
	}
	if err := printer.StatusLine(laslig.StatusLine{
		Level:  laslig.NoticeInfoLevel,
		Text:   "Streaming Dgraph logs",
		Detail: spec.InstanceName,
	}); err != nil {
		return fmt.Errorf("write dgraph logs status: %w", err)
	}
	return runStreamingEnv(printer, nil, fmt.Sprintf("Waiting for Dgraph logs from %s", spec.InstanceName), fmt.Sprintf("Still waiting for Dgraph logs from %s", spec.InstanceName), "Dgraph log output detected", "Dgraph logs command exited without streamed output", "docker", "logs", "-f", spec.ContainerName)
}

// Dev starts one checkout-local Dgraph instance when needed and launches Hylla with the local config plus dev runtime overrides.
func Dev() error {
	printer := newPrinter()
	if err := printer.Section("Dev"); err != nil {
		return fmt.Errorf("render dev section: %w", err)
	}
	devSpec, err := ensureDevDgraph(printer)
	if err != nil {
		return err
	}
	if err := printer.StatusLine(laslig.StatusLine{
		Level:  laslig.NoticeInfoLevel,
		Text:   "Launching Hylla CLI",
		Detail: fmt.Sprintf("checkout-local config + dev dgraph %s", dgraphAddrForPort(devSpec.GRPCPort)),
	}); err != nil {
		return fmt.Errorf("write dev launch status: %w", err)
	}
	args := []string{"run", "./cmd/hylla"}
	if config := resolvedConfigPath(false); config != "" {
		args = append(args, "--config", config)
	}
	args = append(args, "--dgraph-addr", dgraphAddrForPort(devSpec.GRPCPort))
	env := []string{"HYLLA_TUI_DEFAULT_MCP_LISTEN_ADDR=" + devMCPListenAddr}
	return runStreamingEnv(
		printer,
		env,
		"Waiting for Hylla CLI output",
		"Still waiting for Hylla CLI output",
		"Hylla CLI output detected",
		"Hylla CLI exited without streamed output",
		"go",
		args...,
	)
}

// Check runs the deterministic tracked verification lane.
func Check() error {
	printer := newPrinter()
	session, err := startTestSession(printer)
	if err != nil {
		return err
	}
	defer func() {
		_ = session.Cleanup()
	}()
	if err := runDeterministicChecks(printer, session, "./..."); err != nil {
		return err
	}
	return nil
}

// CheckPkg runs the strict package-scoped verification lane.
func CheckPkg(pkg string) error {
	pkg = strings.TrimSpace(pkg)
	if pkg == "" {
		return errors.New("package argument is required, for example: mage checkPkg ./internal/cli")
	}

	printer := newPrinter()
	session, err := startTestSession(printer)
	if err != nil {
		return err
	}
	defer func() {
		_ = session.Cleanup()
	}()
	return runPackageChecks(printer, session, pkg, strings.TrimSpace(os.Getenv("HYLLA_TEST_RUN")))
}

// Integration runs only the live LLM/provider integration lane.
func Integration() error {
	config := resolvedConfigPath(true)
	if config == "" {
		return errors.New("HYLLA_CONFIG or .hylla/config.toml is required for live LLM checks")
	}

	printer := newPrinter()
	session, err := startTestSession(printer)
	if err != nil {
		return err
	}
	defer func() {
		_ = session.Cleanup()
	}()
	scope, err := resolveLiveScope()
	if err != nil {
		return err
	}

	if err := printer.Section("Live LLM"); err != nil {
		return fmt.Errorf("render live section: %w", err)
	}
	if err := runHyllaStreamed(
		printer,
		session.Env(),
		config,
		"Waiting for llm-config output",
		"Still waiting for llm-config output",
		"llm-config output detected",
		"llm-config completed without streamed output",
		"llm-config",
	); err != nil {
		return err
	}
	pattern := liveTestPattern(scope)
	if err := runGoTestJSON(printer, goTestOptions{
		Packages:     []string{"./internal/cli"},
		Env:          session.EnvWith(liveLLMEnv + "=1"),
		Run:          pattern,
		Tags:         "llm_live",
		Count:        1,
		CompactView:  false,
		CoverProfile: "",
	}); err != nil {
		return err
	}
	if err := printer.Notice(laslig.Notice{
		Level: laslig.NoticeSuccessLevel,
		Title: "Live LLM checks passed",
		Body:  fmt.Sprintf("Scope %q completed successfully.", scope),
	}); err != nil {
		return fmt.Errorf("write live success notice: %w", err)
	}
	return nil
}

// Inspect runs one local inspect pass against the primary fixture repository.
func Inspect() error {
	config := resolvedConfigPath(false)
	printer := newPrinter()
	session, err := startTestSession(printer)
	if err != nil {
		return err
	}
	defer func() {
		_ = session.Cleanup()
	}()
	if err := printer.Section("Inspect"); err != nil {
		return fmt.Errorf("render inspect section: %w", err)
	}

	mode := strings.TrimSpace(os.Getenv(inspectModeEnv))
	if mode == "" {
		mode = "full_enrichment"
	}
	sourceDir := filepath.Join(session.fixtureRoot, defaultInspectFixture)
	args := []string{"inspect", "--source-dir", sourceDir, "--dgraph-start", "--enrichment-mode", mode}
	if provider := strings.TrimSpace(os.Getenv(summaryProviderEnv)); provider != "" {
		args = append(args, "--summary-provider", provider)
	}
	return runHyllaStreamed(
		printer,
		session.Env(),
		config,
		"Waiting for inspect output",
		"Still waiting for inspect output",
		"Inspect output detected",
		"Inspect completed without streamed output",
		args...,
	)
}

// Golden runs deterministic TUI golden coverage and updates snapshots when requested via env.
func (UI) Golden() error {
	printer := newPrinter()
	if err := printer.Section("UI Golden"); err != nil {
		return fmt.Errorf("render UI golden section: %w", err)
	}
	args := []string{"test", "./internal/cli/tui", "-count=1", "-run", "^TestAppGolden_"}
	if isTruthy(os.Getenv(uiGoldenUpdateEnv)) {
		args = append(args, "-update")
	}
	return runQuietSpinnerEnv(printer, nil, "Running TUI golden coverage", "TUI golden coverage passed", "go", args...)
}

// VHS runs TUI VHS scenarios into the configured artifact directory.
func (UI) VHS() error {
	printer := newPrinter()
	if err := printer.Section("UI VHS"); err != nil {
		return fmt.Errorf("render UI VHS section: %w", err)
	}
	dir := strings.TrimSpace(os.Getenv(uiVHSDirEnv))
	if dir == "" {
		dir = defaultVHSArtifactDir
	}
	runPattern := strings.TrimSpace(os.Getenv(uiVHSRunEnv))
	if runPattern == "" {
		runPattern = defaultVHSRunPattern
	}
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return fmt.Errorf("create VHS artifact dir: %w", err)
	}
	return runStreamingEnv(
		printer,
		[]string{
			"HYLLA_TUI_VHS=1",
			uiVHSDirEnv + "=" + dir,
		},
		"Waiting for VHS test output",
		"Still waiting for VHS test output",
		"VHS output detected",
		"VHS run completed without streamed output",
		"go",
		"test",
		"./internal/cli/tui",
		"-run",
		runPattern,
		"-count=1",
		"-v",
	)
}

// testSession captures temporary fixture lifecycle state for one Mage verification lane.
type testSession struct {
	fixtureRoot      string
	keepFixtureRepos bool
	keepTestDgraph   bool
}

// Cleanup tears down temporary fixture state according to the configured retention flags.
func (s *testSession) Cleanup() error {
	if s == nil {
		return nil
	}

	var errs []error
	if !s.keepTestDgraph {
		if err := removeTestDgraph(); err != nil {
			errs = append(errs, err)
		}
	}
	if !s.keepFixtureRepos {
		if err := os.RemoveAll(fixtureDir); err != nil {
			errs = append(errs, fmt.Errorf("remove %s: %w", fixtureDir, err))
		}
	}
	return errors.Join(errs...)
}

// Env returns the test-session environment overrides required by fixture-backed tests.
func (s *testSession) Env() []string {
	if s == nil {
		return nil
	}
	return []string{
		"HYLLA_FIXTURE_DIR=" + s.fixtureRoot,
		"HYLLA_REQUIRE_FIXTURES=1",
	}
}

// EnvWith returns the test-session environment plus additional overrides.
func (s *testSession) EnvWith(extra ...string) []string {
	return append(s.Env(), extra...)
}

// goTestOptions describes one go test invocation rendered through gotestout.
type goTestOptions struct {
	Dir          string
	Packages     []string
	Env          []string
	Run          string
	Tags         string
	Count        int
	Timeout      time.Duration
	Race         bool
	CoverProfile string
	CompactView  bool
}

// startTestSession clones fixture repos, verifies their shape, and records cleanup policy.
func startTestSession(printer *laslig.Printer) (*testSession, error) {
	if err := requireCommands("git", "go", "docker", "gofumpt", "golangci-lint"); err != nil {
		return nil, err
	}
	if err := printer.Section("Setup"); err != nil {
		return nil, fmt.Errorf("render setup section: %w", err)
	}
	root, err := filepath.Abs(fixtureDir)
	if err != nil {
		return nil, fmt.Errorf("abs fixture dir: %w", err)
	}
	if err := cloneFixtureRepo(printer, fixtureGoName, fixtureGoRepo); err != nil {
		return nil, err
	}
	if err := cloneFixtureRepo(printer, fixtureGo2Name, fixtureGo2Repo); err != nil {
		return nil, err
	}
	if err := fixtureDepsAll(printer); err != nil {
		return nil, err
	}
	if err := verifyFixtureLayout(root); err != nil {
		return nil, err
	}
	if err := printer.StatusLine(laslig.StatusLine{
		Level:  laslig.NoticeSuccessLevel,
		Text:   "Fixture layout verified",
		Detail: "hylla-fixture-go + hylla-fixture-go-2",
	}); err != nil {
		return nil, fmt.Errorf("write setup success: %w", err)
	}
	return &testSession{
		fixtureRoot:      root,
		keepFixtureRepos: isTruthy(os.Getenv("HYLLA_KEEP_TEST_REPOS")),
		keepTestDgraph:   isTruthy(os.Getenv("HYLLA_KEEP_TEST_DGRAPH")),
	}, nil
}

// runDeterministicChecks runs the full deterministic repository verification lane.
func runDeterministicChecks(printer *laslig.Printer, session *testSession, packages string) error {
	if err := runStage(printer, "Format", func() error { return fmtCheck(printer) }); err != nil {
		return err
	}
	if err := runStage(printer, "Vet", func() error { return vetPackages(printer, packages) }); err != nil {
		return err
	}
	if err := runStage(printer, "Lint", func() error { return lintPackages(printer, packages) }); err != nil {
		return err
	}
	if err := runStage(printer, "Fixtures", func() error {
		if err := fixtureTestAll(printer); err != nil {
			return err
		}
		return nil
	}); err != nil {
		return err
	}
	if err := stageSuccess(printer, "Fixture checks passed", "hylla-fixture-go + hylla-fixture-go-2"); err != nil {
		return err
	}

	profile, err := tempCoverageProfile()
	if err != nil {
		return err
	}
	defer func() {
		_ = os.Remove(profile)
	}()

	if err := runStage(printer, "Tests", func() error {
		return runGoTestJSON(printer, goTestOptions{
			Packages:     []string{packages},
			Env:          session.Env(),
			Race:         true,
			Count:        1,
			CoverProfile: profile,
			CompactView:  true,
		})
	}); err != nil {
		return err
	}
	if err := runStage(printer, "Coverage", func() error { return renderCoverage(printer, profile) }); err != nil {
		return err
	}
	if err := runStage(printer, "Build", func() error { return buildBinary(printer) }); err != nil {
		return err
	}
	return nil
}

// runPackageChecks runs the strict package-scoped verification lane.
func runPackageChecks(printer *laslig.Printer, session *testSession, pkg string, runFilter string) error {
	if err := runStage(printer, "Format", func() error { return fmtCheck(printer) }); err != nil {
		return err
	}
	if err := runStage(printer, "Vet", func() error { return vetPackages(printer, pkg) }); err != nil {
		return err
	}
	if err := runStage(printer, "Lint", func() error { return lintPackages(printer, pkg) }); err != nil {
		return err
	}

	profile, err := tempCoverageProfile()
	if err != nil {
		return err
	}
	defer func() {
		_ = os.Remove(profile)
	}()

	if err := runStage(printer, "Tests", func() error {
		return runGoTestJSON(printer, goTestOptions{
			Packages:     []string{pkg},
			Env:          session.Env(),
			Run:          runFilter,
			Race:         true,
			Count:        1,
			CoverProfile: profile,
			CompactView:  true,
		})
	}); err != nil {
		return err
	}
	return runStage(printer, "Coverage", func() error { return renderCoverage(printer, profile) })
}

// fmtCheck reports unformatted Go files without mutating them.
func fmtCheck(printer *laslig.Printer) error {
	files, err := goFiles(".")
	if err != nil {
		return err
	}
	if len(files) == 0 {
		return nil
	}
	args := append([]string{"-l"}, files...)
	out, err := outputQuietSpinnerEnv(
		printer,
		nil,
		"Checking formatting with gofumpt",
		"Format check passed (gofumpt)",
		"gofumpt",
		args...,
	)
	if err != nil {
		return err
	}
	if strings.TrimSpace(out) != "" {
		return fmt.Errorf("gofumpt required for:\n%s", strings.TrimSpace(out))
	}
	return nil
}

// vetPackages runs go vet for the selected package pattern.
func vetPackages(printer *laslig.Printer, packages string) error {
	packages = strings.TrimSpace(packages)
	if packages == "" {
		packages = "./..."
	}
	return runQuietSpinnerEnv(printer, nil, "Running go vet", fmt.Sprintf("Vet passed (%s)", packages), "go", "vet", packages)
}

// lintPackages runs golangci-lint for the selected package pattern.
func lintPackages(printer *laslig.Printer, packages string) error {
	packages = strings.TrimSpace(packages)
	if packages == "" {
		packages = "./..."
	}
	return runQuietSpinnerEnv(printer, nil, "Running golangci-lint", fmt.Sprintf("Lint passed (%s)", packages), "golangci-lint", "run", packages)
}

// buildBinary compiles the Hylla CLI binary with spinner-backed quiet output.
func buildBinary(printer *laslig.Printer) error {
	return runQuietSpinnerEnv(printer, nil, "Building Hylla CLI", "Build ready (./cmd/hylla)", "go", "build", "-o", "hylla", "./cmd/hylla")
}

// resolveInstallPath returns the binary path used by the temporary mage install flow.
func resolveInstallPath() (string, error) {
	dir, err := resolveGoBinDir()
	if err != nil {
		return "", err
	}
	return filepath.Join(dir, "hylla"), nil
}

// resolveGoBinDir resolves the active Go bin directory using the same precedence as go install.
func resolveGoBinDir() (string, error) {
	if dir := strings.TrimSpace(os.Getenv("GOBIN")); dir != "" {
		return dir, nil
	}
	if data, err := output("go", "env", "GOBIN"); err == nil {
		if dir := strings.TrimSpace(data); dir != "" {
			return dir, nil
		}
	}
	if data, err := output("go", "env", "GOPATH"); err == nil {
		for _, entry := range filepath.SplitList(strings.TrimSpace(data)) {
			entry = strings.TrimSpace(entry)
			if entry != "" {
				return filepath.Join(entry, "bin"), nil
			}
		}
	}
	home, err := os.UserHomeDir()
	if err != nil {
		return "", fmt.Errorf("resolve home dir for install path: %w", err)
	}
	return filepath.Join(home, "go", "bin"), nil
}

// copyExecutableFile copies one built binary to its install destination and makes it executable.
func copyExecutableFile(src string, dst string) error {
	source, err := os.Open(src)
	if err != nil {
		return fmt.Errorf("open source binary: %w", err)
	}
	defer source.Close()

	target, err := os.OpenFile(dst, os.O_CREATE|os.O_TRUNC|os.O_WRONLY, 0o755)
	if err != nil {
		return fmt.Errorf("open install target: %w", err)
	}
	defer target.Close()

	if _, err := io.Copy(target, source); err != nil {
		return fmt.Errorf("copy installed binary: %w", err)
	}
	if err := target.Chmod(0o755); err != nil {
		return fmt.Errorf("chmod installed binary: %w", err)
	}
	return nil
}

// runStage renders one section heading before executing a verification stage.
func runStage(printer *laslig.Printer, title string, fn func() error) error {
	if err := printer.Section(title); err != nil {
		return fmt.Errorf("render %s stage: %w", title, err)
	}
	return fn()
}

// stageSuccess writes one semantic success line for a stage that would otherwise be silent on success.
func stageSuccess(printer *laslig.Printer, text string, detail string) error {
	if err := printer.StatusLine(laslig.StatusLine{
		Level:  laslig.NoticeSuccessLevel,
		Text:   text,
		Detail: detail,
	}); err != nil {
		return fmt.Errorf("write stage success: %w", err)
	}
	return nil
}

// renderCoverage enforces the repository-wide total coverage threshold.
func renderCoverage(printer *laslig.Printer, profile string) error {
	total, err := coverageTotal(printer, profile)
	if err != nil {
		return err
	}
	row := []string{"total", fmt.Sprintf("%.1f%%", total)}
	if err := printer.Table(laslig.Table{
		Header:  []string{"scope", "cover"},
		Rows:    [][]string{row},
		Caption: fmt.Sprintf("Minimum total coverage: %.1f%%.", coverageThreshold),
	}); err != nil {
		return fmt.Errorf("write coverage table: %w", err)
	}
	if total < coverageThreshold {
		if err := printer.Notice(laslig.Notice{
			Level: laslig.NoticeErrorLevel,
			Title: "Coverage threshold not met",
			Body:  fmt.Sprintf("Total coverage must stay at or above %.1f%%.", coverageThreshold),
			Detail: []string{
				fmt.Sprintf("total=%.1f%%", total),
			},
		}); err != nil {
			return fmt.Errorf("write coverage failure notice: %w", err)
		}
		return fmt.Errorf("coverage below %.1f%%: %.1f%%", coverageThreshold, total)
	}
	if err := printer.Notice(laslig.Notice{
		Level: laslig.NoticeSuccessLevel,
		Title: "Coverage threshold met",
		Body:  fmt.Sprintf("Total coverage is %.1f%%.", total),
	}); err != nil {
		return fmt.Errorf("write coverage success notice: %w", err)
	}
	return nil
}

// coverageTotal reads the go tool cover summary and extracts the total coverage percentage.
func coverageTotal(printer *laslig.Printer, profile string) (float64, error) {
	out, err := outputQuietSpinnerEnv(
		printer,
		nil,
		"Summarizing coverage",
		"Coverage summary ready",
		"go",
		"tool",
		"cover",
		"-func="+profile,
	)
	if err != nil {
		return 0, err
	}
	scanner := bufio.NewScanner(strings.NewReader(out))
	for scanner.Scan() {
		line := strings.TrimSpace(scanner.Text())
		match := coverageTotalPattern.FindStringSubmatch(line)
		if match == nil {
			continue
		}
		value, err := strconv.ParseFloat(match[1], 64)
		if err != nil {
			return 0, fmt.Errorf("parse total coverage %q: %w", match[1], err)
		}
		return value, nil
	}
	if err := scanner.Err(); err != nil {
		return 0, fmt.Errorf("scan coverage summary: %w", err)
	}
	return 0, errors.New("total coverage line not found")
}

// tempCoverageProfile allocates a temporary coverage profile path for one go test run.
func tempCoverageProfile() (string, error) {
	file, err := os.CreateTemp("", "hylla-coverage-*.out")
	if err != nil {
		return "", fmt.Errorf("create temp coverage profile: %w", err)
	}
	path := file.Name()
	if err := file.Close(); err != nil {
		return "", fmt.Errorf("close temp coverage profile: %w", err)
	}
	return path, nil
}

// runGoTestJSON executes go test -json and renders the stream through laslig/gotestout.
func runGoTestJSON(printer *laslig.Printer, options goTestOptions) error {
	args := []string{"test", "-json"}
	timeout := options.Timeout
	if timeout <= 0 {
		timeout = defaultGoTestTimeout
	}
	args = append(args, "-timeout", timeout.String())
	if options.Tags != "" {
		args = append(args, "-tags", options.Tags)
	}
	if options.Race {
		args = append(args, "-race")
	}
	if options.Count > 0 {
		args = append(args, "-count", strconv.Itoa(options.Count))
	}
	if options.Run != "" {
		args = append(args, "-run", options.Run)
	}
	if options.CoverProfile != "" {
		args = append(args, "-covermode=atomic", "-coverprofile", options.CoverProfile)
	} else {
		args = append(args, "-cover")
	}
	args = append(args, options.Packages...)

	cmd := exec.Command("go", args...)
	if options.Dir != "" {
		cmd.Dir = options.Dir
	}
	cmd.Env = append(os.Environ(), options.Env...)
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return fmt.Errorf("create go test stdout pipe: %w", err)
	}
	cmd.Stderr = os.Stderr

	if err := cmd.Start(); err != nil {
		return fmt.Errorf("start go test: %w", err)
	}

	if err := printer.StatusLine(laslig.StatusLine{
		Level:  laslig.NoticeInfoLevel,
		Text:   "Started go test -json",
		Detail: strings.Join(options.Packages, " "),
	}); err != nil {
		return fmt.Errorf("write go test start status: %w", err)
	}

	spin := printer.NewSpinner()
	if err := spin.Start("Waiting for first test event"); err != nil {
		return fmt.Errorf("start test spinner: %w", err)
	}
	spinStartedAt := time.Now()
	stopUpdate := make(chan struct{})
	go func() {
		timer := time.NewTimer(firstVisibleOutputUpdateDelay)
		defer timer.Stop()
		select {
		case <-timer.C:
			_ = spin.Update("Waiting for first test event from go test -json")
		case <-stopUpdate:
		}
	}()

	reader := bufio.NewReader(stdout)
	var buffered bytes.Buffer
	streamDetected := false
	for {
		line, readErr := reader.ReadBytes('\n')
		if len(line) > 0 {
			if _, err := buffered.Write(line); err != nil {
				close(stopUpdate)
				_ = spin.Stop("Test stream buffering failed", laslig.NoticeErrorLevel)
				_ = cmd.Wait()
				return fmt.Errorf("buffer test stream: %w", err)
			}
			if shouldStopTestSpinner(printer, line) {
				streamDetected = true
				close(stopUpdate)
				waitForVisibleTestSpinner(printer, spinStartedAt)
				if err := spin.Stop("Test stream detected", laslig.NoticeSuccessLevel); err != nil {
					return fmt.Errorf("stop test spinner: %w", err)
				}
				break
			}
		}
		if readErr != nil {
			close(stopUpdate)
			if !errors.Is(readErr, io.EOF) {
				_ = spin.Stop("Test stream failed before visible output", laslig.NoticeErrorLevel)
				_ = cmd.Wait()
				return fmt.Errorf("read first visible go test event: %w", readErr)
			}
			if err := spin.Stop("Test process finished before visible output", laslig.NoticeInfoLevel); err != nil {
				return fmt.Errorf("stop empty test spinner: %w", err)
			}
			break
		}
	}

	view := gotestout.ViewCompact
	if !options.CompactView {
		view = gotestout.ViewDetailed
	}
	stream := io.Reader(bytes.NewReader(buffered.Bytes()))
	if streamDetected {
		stream = io.MultiReader(bytes.NewReader(buffered.Bytes()), reader)
	}
	summary, renderErr := gotestout.Render(os.Stdout, stream, gotestout.Options{
		Policy: laslig.Policy{
			Format: laslig.FormatAuto,
			Style:  laslig.StyleAuto,
		},
		View: view,
	})
	waitErr := cmd.Wait()

	if renderErr != nil {
		return fmt.Errorf("render go test output: %w", renderErr)
	}
	if waitErr != nil {
		return fmt.Errorf("go test %s: %w", strings.Join(options.Packages, " "), waitErr)
	}
	if summary.HasFailures() {
		return fmt.Errorf("go test %s: test summary reported failures", strings.Join(options.Packages, " "))
	}
	return nil
}

// waitForVisibleTestSpinner gives styled human terminals a brief chance to render the transient spinner before handoff.
func waitForVisibleTestSpinner(printer *laslig.Printer, startedAt time.Time) {
	if printer.Mode().Format != laslig.FormatHuman || !printer.Mode().Styled {
		return
	}
	remaining := minTestSpinnerVisibleDuration - time.Since(startedAt)
	if remaining > 0 {
		time.Sleep(remaining)
	}
}

// shouldStopTestSpinner reports whether one buffered go test event starts visible renderer output.
func shouldStopTestSpinner(printer *laslig.Printer, line []byte) bool {
	if printer.Mode().Format == laslig.FormatJSON {
		return len(bytes.TrimSpace(line)) > 0
	}
	var event gotestout.Event
	if err := json.Unmarshal(bytes.TrimSpace(line), &event); err != nil {
		return len(bytes.TrimSpace(line)) > 0
	}
	return event.Action.IsTerminal()
}

// newPrinter builds the default laslig printer used by Mage targets.
func newPrinter() *laslig.Printer {
	return laslig.New(os.Stdout, laslig.Policy{
		Format: laslig.FormatAuto,
		Style:  laslig.StyleAuto,
	})
}

// requireCommands fails early when required external commands are unavailable.
func requireCommands(commands ...string) error {
	for _, name := range commands {
		if _, err := exec.LookPath(name); err != nil {
			return fmt.Errorf("%s is required; install it or run `mage bootstrap` for pinned Go tools", name)
		}
	}
	return nil
}

// resolvedConfigPath returns a config path from HYLLA_CONFIG or .hylla/config.toml.
func resolvedConfigPath(required bool) string {
	if config := strings.TrimSpace(os.Getenv("HYLLA_CONFIG")); config != "" {
		return config
	}
	if _, err := os.Stat(".hylla/config.toml"); err == nil {
		return ".hylla/config.toml"
	}
	if required {
		return ""
	}
	return ""
}

// resolveLiveScope normalizes the optional live-scope selector.
func resolveLiveScope() (string, error) {
	scope := strings.TrimSpace(strings.ToLower(os.Getenv(liveLLMScopeEnv)))
	if scope == "" {
		return "all", nil
	}
	switch scope {
	case "all", "provider", "mcp":
		return scope, nil
	default:
		return "", fmt.Errorf("%s must be one of all, provider, or mcp", liveLLMScopeEnv)
	}
}

// liveTestPattern converts one live scope into the go test run pattern used by Integration.
func liveTestPattern(scope string) string {
	switch scope {
	case "provider":
		return "TestFantasyLiveProviders"
	case "mcp":
		return "TestMCP_Live"
	default:
		return "TestFantasyLiveProviders|TestMCP_Live"
	}
}

// ensureDevDgraph starts the checkout-local dev Dgraph container when it is missing or stopped.
func ensureDevDgraph(printer *laslig.Printer) (dgraphInstanceSpec, error) {
	spec, err := newDgraphInstanceSpec(devDgraphInstanceName, devDgraphGRPCPort, devDgraphHTTPPort)
	if err != nil {
		return dgraphInstanceSpec{}, err
	}
	if err := ensureDgraphInstance(printer, spec); err != nil {
		return dgraphInstanceSpec{}, err
	}
	return spec, nil
}

// renderDgraphHelp explains the checkout-local Dgraph model and lists known instances.
func renderDgraphHelp(printer *laslig.Printer) error {
	if err := printer.KV(laslig.KV{
		Title: "Checkout-local Dgraph model",
		Pairs: []laslig.Field{
			{Label: "docker daemon", Value: "One shared local Docker daemon hosts every Hylla-managed Dgraph container."},
			{Label: "instance selector", Value: "The instance name selects which container + volume pair to act on."},
			{Label: "default instance", Value: defaultDgraphInstanceName, Identifier: true},
			{Label: "mage dev instance", Value: devDgraphInstanceName, Identifier: true},
			{Label: "mage dev container", Value: dgraphContainerName(devDgraphInstanceName), Identifier: true},
			{Label: "mage dev volume", Value: dgraphVolumeName(devDgraphInstanceName), Identifier: true},
		},
	}); err != nil {
		return fmt.Errorf("render dgraph help kv: %w", err)
	}
	if err := printer.Notice(laslig.Notice{
		Level: laslig.NoticeInfoLevel,
		Title: "Primary operator surface",
		Body: strings.Join([]string{
			"Use `./hylla dgraph ...` for named-instance lifecycle management.",
			"`./hylla dgraph start --name <instance> --grpc-port <port> --http-port <port>` creates a named instance.",
			"`./hylla dgraph stop --name <instance>` stops one instance without deleting its data.",
			"`./hylla dgraph destroy --name <instance>` removes one instance and its volume.",
			"`./hylla dgraph logs --name <instance>` streams Docker logs for one instance.",
		}, "\n"),
	}); err != nil {
		return fmt.Errorf("render dgraph help notice: %w", err)
	}
	if err := renderDgraphListTable(printer); err != nil {
		return err
	}
	return printer.Notice(laslig.Notice{
		Level: laslig.NoticeInfoLevel,
		Title: "Mage convenience",
		Body: strings.Join([]string{
			"`mage dgraph:list`",
			"`mage dgraph:clean`",
			"",
			"`mage dgraph:clean` only wipes the checkout-local `local` instance",
			"(container `hylla-dgraph`, volume `hylla-dgraph-data`) without recreating it.",
		}, "\n"),
	})
}

// dgraphAddrForPort builds one localhost Dgraph address for a managed instance port.
func dgraphAddrForPort(port int) string {
	return fmt.Sprintf("localhost:%d", port)
}

// renderDgraphStartHelp explains the start target and current instance list.
func renderDgraphStartHelp(printer *laslig.Printer) error {
	if err := printer.Notice(laslig.Notice{
		Level: laslig.NoticeInfoLevel,
		Title: "Usage",
		Body: strings.Join([]string{
			"`mage dgraph:start <name> <grpcPort> <httpPort>`",
			"",
			"`name` is the logical instance selector.",
			"`grpcPort` publishes Dgraph gRPC (container 9080).",
			"`httpPort` publishes Dgraph HTTP (container 8080).",
		}, "\n"),
	}); err != nil {
		return fmt.Errorf("render dgraph start help notice: %w", err)
	}
	return renderDgraphListTable(printer)
}

// renderDgraphSelectionHelp explains selector-based targets like reset/stop/logs.
func renderDgraphSelectionHelp(printer *laslig.Printer, verb string) error {
	action := map[string]string{
		"reset":   "wipe one named instance and recreate it with the same discovered ports",
		"stop":    "stop and remove one named container while preserving its volume",
		"destroy": "remove one named instance completely without restarting it",
		"logs":    "stream logs for one named instance",
	}[verb]
	if action == "" {
		action = "act on one named instance"
	}
	if err := printer.Notice(laslig.Notice{
		Level: laslig.NoticeInfoLevel,
		Title: "Usage",
		Body: strings.Join([]string{
			fmt.Sprintf("`mage dgraph:%s <name>`", verb),
			"",
			fmt.Sprintf("This command will %s.", action),
			"`name` is the instance selector for one Docker-managed Dgraph instance, not a remote endpoint.",
			"Use `mage dgraph:list` to see the currently managed instances.",
		}, "\n"),
	}); err != nil {
		return fmt.Errorf("render dgraph %s help notice: %w", verb, err)
	}
	return renderDgraphListTable(printer)
}

// renderDgraphResetError renders one reset-specific operator error with the current instance list.
func renderDgraphResetError(printer *laslig.Printer, targetErr error) error {
	if err := printer.Notice(laslig.Notice{
		Level: laslig.NoticeErrorLevel,
		Title: "Dgraph reset failed",
		Body:  targetErr.Error(),
		Detail: []string{
			"Run `mage dgraph:list` to confirm the managed instance name and ports.",
		},
	}); err != nil {
		return fmt.Errorf("render dgraph reset error notice: %w", err)
	}
	return renderDgraphListTable(printer)
}

// renderDgraphDestroyError renders one destroy-specific operator error with the current instance list.
func renderDgraphDestroyError(printer *laslig.Printer, targetErr error) error {
	if err := printer.Notice(laslig.Notice{
		Level: laslig.NoticeErrorLevel,
		Title: "Dgraph destroy failed",
		Body:  targetErr.Error(),
		Detail: []string{
			"Run `mage dgraph:list` to confirm the managed instance name before destroying it.",
		},
	}); err != nil {
		return fmt.Errorf("render dgraph destroy error notice: %w", err)
	}
	return renderDgraphListTable(printer)
}

// renderDgraphListTable renders the known managed-instance table for Dgraph help/list flows.
func renderDgraphListTable(printer *laslig.Printer) error {
	instances, err := listManagedDgraphInstances()
	if err != nil {
		return err
	}
	rows := make([][]string, 0, len(instances))
	for _, instance := range instances {
		rows = append(rows, []string{
			instance.InstanceName,
			instance.ContainerName,
			formatDgraphPort(instance.GRPCPort),
			formatDgraphPort(instance.HTTPPort),
			formatDgraphStatus(instance.Status),
			instance.VolumeName,
		})
	}
	return printer.Table(laslig.Table{
		Title:  "Managed Dgraph instances",
		Header: []string{"instance", "container", "grpc", "http", "status", "volume"},
		Rows:   rows,
		Empty:  "No managed Dgraph instances found.",
	})
}

// isHelpArg reports whether one positional target argument is acting as help.
func isHelpArg(value string) bool {
	switch strings.TrimSpace(strings.ToLower(value)) {
	case "-h", "--help", "h", "help":
		return true
	default:
		return false
	}
}

// dgraphInstanceSpec captures one named local Dgraph instance.
type dgraphInstanceSpec struct {
	InstanceName  string
	ContainerName string
	VolumeName    string
	GRPCPort      int
	HTTPPort      int
	Status        string
}

// newDgraphInstanceSpec normalizes one requested instance definition.
func newDgraphInstanceSpec(name string, grpcPort int, httpPort int) (dgraphInstanceSpec, error) {
	instanceName, err := normalizeDgraphInstanceName(name)
	if err != nil {
		return dgraphInstanceSpec{}, err
	}
	if grpcPort <= 0 || httpPort <= 0 {
		return dgraphInstanceSpec{}, fmt.Errorf("grpc and http ports must be positive")
	}
	if grpcPort == httpPort {
		return dgraphInstanceSpec{}, fmt.Errorf("grpc and http ports must differ")
	}
	return dgraphInstanceSpec{
		InstanceName:  instanceName,
		ContainerName: dgraphContainerName(instanceName),
		VolumeName:    dgraphVolumeName(instanceName),
		GRPCPort:      grpcPort,
		HTTPPort:      httpPort,
	}, nil
}

// resolveNamedDgraphInstance resolves one instance identity without inferring ports.
func resolveNamedDgraphInstance(name string) (dgraphInstanceSpec, error) {
	instanceName, err := normalizeDgraphInstanceName(name)
	if err != nil {
		return dgraphInstanceSpec{}, err
	}
	return dgraphInstanceSpec{
		InstanceName:  instanceName,
		ContainerName: dgraphContainerName(instanceName),
		VolumeName:    dgraphVolumeName(instanceName),
	}, nil
}

// resolveDgraphInstanceForReset resolves one reset target using live container ports when available.
func resolveDgraphInstanceForReset(name string) (dgraphInstanceSpec, error) {
	spec, err := resolveNamedDgraphInstance(name)
	if err != nil {
		return dgraphInstanceSpec{}, err
	}
	instances, err := listManagedDgraphInstances()
	if err != nil {
		return dgraphInstanceSpec{}, err
	}
	for _, instance := range instances {
		if instance.InstanceName == spec.InstanceName {
			if instance.GRPCPort > 0 {
				spec.GRPCPort = instance.GRPCPort
			}
			if instance.HTTPPort > 0 {
				spec.HTTPPort = instance.HTTPPort
			}
			return spec, nil
		}
	}
	if spec.InstanceName == defaultDgraphInstanceName {
		spec.GRPCPort = defaultDgraphGRPCPort
		spec.HTTPPort = defaultDgraphHTTPPort
		return spec, nil
	}
	return dgraphInstanceSpec{}, fmt.Errorf("dgraph instance %q not found; start it first so ports can be discovered", spec.InstanceName)
}

// ensureDgraphInstance starts or launches one named Dgraph instance.
func ensureDgraphInstance(printer *laslig.Printer, spec dgraphInstanceSpec) error {
	running, err := hasRunningContainer(spec.ContainerName)
	if err != nil {
		return err
	}
	if running {
		return printer.Notice(laslig.Notice{
			Level: laslig.NoticeInfoLevel,
			Title: "Dgraph already running",
			Body:  fmt.Sprintf("Instance %q is already running on grpc=%d http=%d.", spec.InstanceName, spec.GRPCPort, spec.HTTPPort),
		})
	}

	exists, err := hasContainer(spec.ContainerName)
	if err != nil {
		return err
	}
	if exists {
		if err := runQuietSpinnerEnv(printer, nil, fmt.Sprintf("Starting Dgraph instance %s", spec.InstanceName), fmt.Sprintf("Dgraph instance %s ready", spec.InstanceName), "docker", "start", spec.ContainerName); err != nil {
			return err
		}
		return nil
	}
	args := []string{
		"run",
		"-d",
		"--name", spec.ContainerName,
		"-p", fmt.Sprintf("%d:8080", spec.HTTPPort),
		"-p", fmt.Sprintf("%d:9080", spec.GRPCPort),
		"-v", spec.VolumeName + ":/dgraph",
		"--restart", "unless-stopped",
		"--label", "hylla.managed=true",
		"--label", "hylla.kind=dgraph",
		"--label", "hylla.instance=" + spec.InstanceName,
		devDgraphImage,
	}
	return runQuietSpinnerEnv(printer, nil, fmt.Sprintf("Launching Dgraph instance %s", spec.InstanceName), fmt.Sprintf("Dgraph instance %s ready", spec.InstanceName), "docker", args...)
}

// listManagedDgraphInstances returns Docker-managed Hylla Dgraph instances in stable order.
func listManagedDgraphInstances() ([]dgraphInstanceSpec, error) {
	out, err := output("docker", "ps", "-a", "--format", "{{.Names}}\t{{.Status}}\t{{.Ports}}")
	if err != nil {
		return nil, err
	}
	instances := make([]dgraphInstanceSpec, 0)
	for _, line := range strings.Split(strings.TrimSpace(out), "\n") {
		line = strings.TrimSpace(line)
		if line == "" {
			continue
		}
		parts := strings.SplitN(line, "\t", 3)
		if len(parts) < 3 {
			continue
		}
		instanceName, ok := dgraphInstanceNameFromContainer(parts[0])
		if !ok {
			continue
		}
		grpcPort, httpPort := parseDgraphPublishedPorts(parts[2])
		instances = append(instances, dgraphInstanceSpec{
			InstanceName:  instanceName,
			ContainerName: parts[0],
			VolumeName:    dgraphVolumeName(instanceName),
			GRPCPort:      grpcPort,
			HTTPPort:      httpPort,
			Status:        strings.TrimSpace(parts[1]),
		})
	}
	sort.Slice(instances, func(i, j int) bool {
		return instances[i].InstanceName < instances[j].InstanceName
	})
	return instances, nil
}

// normalizeDgraphInstanceName validates one human-provided instance name.
func normalizeDgraphInstanceName(name string) (string, error) {
	name = strings.ToLower(strings.TrimSpace(name))
	if name == "" {
		return "", fmt.Errorf("instance name is required")
	}
	if name == "local" {
		name = defaultDgraphInstanceName
	}
	if !dgraphInstancePattern.MatchString(name) {
		return "", fmt.Errorf("instance name %q is invalid; use lowercase letters, numbers, dots, dashes, or underscores", name)
	}
	return name, nil
}

// dgraphContainerName returns the Docker container name for one instance.
func dgraphContainerName(instance string) string {
	if strings.TrimSpace(instance) == defaultDgraphInstanceName {
		return devDgraphName
	}
	return devDgraphName + "-" + strings.TrimSpace(instance)
}

// dgraphVolumeName returns the Docker volume name for one instance.
func dgraphVolumeName(instance string) string {
	if strings.TrimSpace(instance) == defaultDgraphInstanceName {
		return devDgraphVolume
	}
	return devDgraphVolume + "-" + strings.TrimSpace(instance)
}

// dgraphInstanceNameFromContainer maps a managed Docker container name back to one logical instance name.
func dgraphInstanceNameFromContainer(container string) (string, bool) {
	container = strings.TrimSpace(container)
	switch {
	case container == devDgraphName:
		return defaultDgraphInstanceName, true
	case container == "hylla-dgraph-test":
		return "", false
	case strings.HasPrefix(container, devDgraphName+"-"):
		return strings.TrimPrefix(container, devDgraphName+"-"), true
	default:
		return "", false
	}
}

// parseDgraphPublishedPorts extracts published host ports for Dgraph gRPC and HTTP from docker ps output.
func parseDgraphPublishedPorts(value string) (int, int) {
	matches := dockerPortPattern.FindAllStringSubmatch(value, -1)
	var grpcPort int
	var httpPort int
	for _, match := range matches {
		if len(match) != 3 {
			continue
		}
		hostPort, err := strconv.Atoi(match[1])
		if err != nil {
			continue
		}
		switch match[2] {
		case "9080":
			grpcPort = hostPort
		case "8080":
			httpPort = hostPort
		}
	}
	return grpcPort, httpPort
}

// formatDgraphPort renders one Dgraph port or a placeholder.
func formatDgraphPort(port int) string {
	if port <= 0 {
		return "-"
	}
	return strconv.Itoa(port)
}

// formatDgraphStatus renders one Dgraph status or a placeholder.
func formatDgraphStatus(status string) string {
	status = strings.TrimSpace(status)
	if status == "" {
		return "-"
	}
	return status
}

// hasRunningContainer reports whether one Docker container is currently running.
func hasRunningContainer(name string) (bool, error) {
	out, err := output("docker", "ps", "--format", "{{.Names}}")
	if err != nil {
		return false, err
	}
	for _, line := range strings.Split(out, "\n") {
		if strings.TrimSpace(line) == name {
			return true, nil
		}
	}
	return false, nil
}

// hasContainer reports whether one Docker container exists regardless of running state.
func hasContainer(name string) (bool, error) {
	out, err := output("docker", "ps", "-a", "--format", "{{.Names}}")
	if err != nil {
		return false, err
	}
	for _, line := range strings.Split(out, "\n") {
		if strings.TrimSpace(line) == name {
			return true, nil
		}
	}
	return false, nil
}

// cloneFixtureRepo clones one fixture repository when the local checkout is missing.
func cloneFixtureRepo(printer *laslig.Printer, name string, repo string) error {
	target := filepath.Join(fixtureDir, name)
	if _, err := os.Stat(filepath.Join(target, ".git")); err == nil {
		if err := printer.StatusLine(laslig.StatusLine{
			Level:  laslig.NoticeInfoLevel,
			Text:   "Using cached fixture repo",
			Detail: name,
		}); err != nil {
			return fmt.Errorf("write fixture cache status: %w", err)
		}
		return nil
	}
	if err := os.MkdirAll(fixtureDir, 0o755); err != nil {
		return fmt.Errorf("create fixture dir: %w", err)
	}
	if err := runQuietSpinnerEnv(
		printer,
		nil,
		fmt.Sprintf("Cloning fixture repo %s", name),
		fmt.Sprintf("Cloned fixture repo %s", name),
		"git",
		"clone",
		repo,
		target,
	); err != nil {
		return err
	}
	return nil
}

// fixtureDepsAll prefetches dependencies for every configured fixture repository.
func fixtureDepsAll(printer *laslig.Printer) error {
	for _, repo := range []string{fixtureGoName, fixtureGo2Name} {
		if err := fixtureDeps(printer, repo); err != nil {
			return err
		}
	}
	return nil
}

// fixtureDeps prefetches test dependencies for every module in one fixture repository.
func fixtureDeps(printer *laslig.Printer, repo string) error {
	modules := fixtureModules(filepath.Join(fixtureDir, repo))
	spin := printer.NewSpinner()
	if err := spin.Start(fmt.Sprintf("Prefetching fixture dependencies for %s", repo)); err != nil {
		return fmt.Errorf("start fixture dependency spinner: %w", err)
	}
	for index, module := range modules {
		moduleDir := module.dir
		if len(modules) > 1 {
			if err := spin.Update(fmt.Sprintf("Prefetching fixture dependencies for %s (%d/%d)", repo, index+1, len(modules))); err != nil {
				return fmt.Errorf("update fixture dependency spinner: %w", err)
			}
		}
		if err := runQuietEnv(
			nil,
			"go",
			"-C",
			moduleDir,
			"list",
			"-e",
			"-test",
			"-deps",
			"./...",
		); err != nil {
			_ = spin.Stop(fmt.Sprintf("Fixture dependency prefetch failed for %s", repo), laslig.NoticeErrorLevel)
			return err
		}
	}
	if err := spin.Stop(fmt.Sprintf("Fixture dependencies ready for %s", repo), laslig.NoticeSuccessLevel); err != nil {
		return fmt.Errorf("stop fixture dependency spinner: %w", err)
	}
	return nil
}

// fixtureTestAll runs go test for every configured fixture repository module.
func fixtureTestAll(printer *laslig.Printer) error {
	for _, repo := range []string{fixtureGoName, fixtureGo2Name} {
		if err := fixtureTest(printer, repo); err != nil {
			return err
		}
	}
	return nil
}

// fixtureTest runs go test for every discovered module in one fixture repository.
func fixtureTest(printer *laslig.Printer, repo string) error {
	if err := printer.StatusLine(laslig.StatusLine{
		Level:  laslig.NoticeInfoLevel,
		Text:   "Running fixture tests",
		Detail: repo,
	}); err != nil {
		return fmt.Errorf("write fixture test status: %w", err)
	}
	for _, module := range fixtureModules(filepath.Join(fixtureDir, repo)) {
		if err := runGoTestJSON(printer, goTestOptions{
			Dir:         module.dir,
			Packages:    []string{"./..."},
			Count:       1,
			CompactView: true,
		}); err != nil {
			return err
		}
	}
	return nil
}

// fixtureModule describes one Go module discovered inside a fixture repository.
type fixtureModule struct {
	dir string
}

// fixtureModules discovers Go module roots below one fixture repository checkout.
func fixtureModules(root string) []fixtureModule {
	modules := make([]fixtureModule, 0)
	_ = filepath.WalkDir(root, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if entry.IsDir() {
			switch entry.Name() {
			case ".git", "vendor", "node_modules":
				return filepath.SkipDir
			}
			return nil
		}
		if entry.Name() == "go.mod" {
			modules = append(modules, fixtureModule{dir: filepath.Dir(path)})
		}
		return nil
	})
	return modules
}

// verifyFixtureLayout preserves the current canonical multi-module fixture assumptions.
func verifyFixtureLayout(root string) error {
	repo1 := filepath.Join(root, fixtureGoName)
	repo2 := filepath.Join(root, fixtureGo2Name)
	for _, module := range []string{".", "codec", "x/clock"} {
		moduleDir := repo2
		if module != "." {
			moduleDir = filepath.Join(repo2, module)
		}
		if _, err := os.Stat(filepath.Join(moduleDir, "go.mod")); err != nil {
			return fmt.Errorf("verify fixture module %s: %w", moduleDir, err)
		}
	}
	checks := []struct {
		path string
		want string
	}{
		{path: filepath.Join(repo2, "go.work"), want: "use"},
		{path: filepath.Join(repo1, "pkg/remote/remote.go"), want: "github.com/evanmschultz/hylla-fixture-go-2/pkg/ping"},
		{path: filepath.Join(repo1, "pkg/remote/remote.go"), want: "github.com/evanmschultz/hylla-fixture-go-2/codec/pkg/label"},
		{path: filepath.Join(repo1, "pkg/remote/remote.go"), want: "github.com/evanmschultz/hylla-fixture-go-2/x/clock/pkg/frozen"},
	}
	for _, check := range checks {
		data, err := os.ReadFile(check.path)
		if err != nil {
			return fmt.Errorf("read fixture file %s: %w", check.path, err)
		}
		if !strings.Contains(string(data), check.want) {
			return fmt.Errorf("fixture file %s missing %q", check.path, check.want)
		}
	}
	return nil
}

// removeTestDgraph removes the reusable test Dgraph container if it exists.
func removeTestDgraph() error {
	cmd := exec.Command("docker", "rm", "-f", "hylla-dgraph-test")
	cmd.Stdout = io.Discard
	cmd.Stderr = io.Discard
	if err := cmd.Run(); err != nil {
		var exitErr *exec.ExitError
		if errors.As(err, &exitErr) {
			return nil
		}
		return fmt.Errorf("docker rm -f hylla-dgraph-test: %w", err)
	}
	return nil
}

// goFiles discovers Go source files under one root while skipping generated/local directories.
func goFiles(root string) ([]string, error) {
	files := make([]string, 0)
	err := filepath.WalkDir(root, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if entry.IsDir() {
			if _, ok := ignoredWalkDirs[entry.Name()]; ok && path != root {
				return filepath.SkipDir
			}
			return nil
		}
		if filepath.Ext(path) == ".go" {
			files = append(files, path)
		}
		return nil
	})
	if err != nil {
		return nil, fmt.Errorf("walk Go files: %w", err)
	}
	return files, nil
}

// runHyllaStreamed executes one go run ./cmd/hylla command with spinner-backed handoff until the CLI starts writing output.
func runHyllaStreamed(printer *laslig.Printer, env []string, config string, startText string, updateText string, handoffText string, quietSuccessText string, args ...string) error {
	goArgs := []string{"run", "./cmd/hylla"}
	if strings.TrimSpace(config) != "" {
		goArgs = append(goArgs, "--config", config)
	}
	goArgs = append(goArgs, args...)
	return runStreamingEnv(printer, env, startText, updateText, handoffText, quietSuccessText, "go", goArgs...)
}

// output runs one command and returns its stdout as a string.
func output(name string, args ...string) (string, error) {
	cmd := exec.Command(name, args...)
	cmd.Stderr = os.Stderr
	data, err := cmd.Output()
	if err != nil {
		return "", fmt.Errorf("%s %s: %w", name, strings.Join(args, " "), err)
	}
	return string(data), nil
}

// outputQuietSpinnerEnv executes one quiet command with spinner feedback and returns captured output on success.
func outputQuietSpinnerEnv(printer *laslig.Printer, extraEnv []string, startText string, successText string, name string, args ...string) (string, error) {
	spin := printer.NewSpinner()
	if err := spin.Start(startText); err != nil {
		return "", fmt.Errorf("start spinner for %s %s: %w", name, strings.Join(args, " "), err)
	}

	cmd := exec.Command(name, args...)
	cmd.Env = append(os.Environ(), extraEnv...)
	data, err := cmd.CombinedOutput()
	if err != nil {
		_ = spin.Stop(fmt.Sprintf("%s failed", startText), laslig.NoticeErrorLevel)
		message := strings.TrimSpace(string(data))
		if message != "" {
			return "", fmt.Errorf("%s %s: %w\n%s", name, strings.Join(args, " "), err, message)
		}
		return "", fmt.Errorf("%s %s: %w", name, strings.Join(args, " "), err)
	}
	if err := spin.Stop(successText, laslig.NoticeSuccessLevel); err != nil {
		return "", fmt.Errorf("stop spinner for %s %s: %w", name, strings.Join(args, " "), err)
	}
	return string(data), nil
}

// runQuietEnv executes one command quietly and only prints captured output when it fails.
func runQuietEnv(extraEnv []string, name string, args ...string) error {
	cmd := exec.Command(name, args...)
	cmd.Env = append(os.Environ(), extraEnv...)
	data, err := cmd.CombinedOutput()
	if err != nil {
		message := strings.TrimSpace(string(data))
		if message != "" {
			return fmt.Errorf("%s %s: %w\n%s", name, strings.Join(args, " "), err, message)
		}
		return fmt.Errorf("%s %s: %w", name, strings.Join(args, " "), err)
	}
	return nil
}

// streamedChunk carries one best-effort chunk of command output to the terminal handoff loop.
type streamedChunk struct {
	data   []byte
	stderr bool
	err    error
	eof    bool
}

// runStreamingEnv starts one command with spinner-backed quiet-wait reporting, then hands the terminal to live output on the first observed bytes.
func runStreamingEnv(printer *laslig.Printer, extraEnv []string, startText string, updateText string, handoffText string, quietSuccessText string, name string, args ...string) error {
	cmd := exec.Command(name, args...)
	cmd.Env = append(os.Environ(), extraEnv...)
	cmd.Stdin = os.Stdin

	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return fmt.Errorf("create stdout pipe for %s %s: %w", name, strings.Join(args, " "), err)
	}
	stderr, err := cmd.StderrPipe()
	if err != nil {
		return fmt.Errorf("create stderr pipe for %s %s: %w", name, strings.Join(args, " "), err)
	}

	spin := printer.NewSpinner()
	if err := spin.Start(startText); err != nil {
		return fmt.Errorf("start spinner for %s %s: %w", name, strings.Join(args, " "), err)
	}

	stopUpdate := make(chan struct{})
	var stopUpdateOnce sync.Once
	stopSpinnerUpdate := func() {
		stopUpdateOnce.Do(func() {
			close(stopUpdate)
		})
	}
	go func() {
		timer := time.NewTimer(firstVisibleOutputUpdateDelay)
		defer timer.Stop()
		select {
		case <-timer.C:
			if strings.TrimSpace(updateText) != "" {
				_ = spin.Update(updateText)
			}
		case <-stopUpdate:
		}
	}()

	if err := cmd.Start(); err != nil {
		stopSpinnerUpdate()
		_ = spin.Stop(fmt.Sprintf("%s failed to start", startText), laslig.NoticeErrorLevel)
		return fmt.Errorf("start %s %s: %w", name, strings.Join(args, " "), err)
	}

	chunks := make(chan streamedChunk, 16)
	go relayStream(stdout, false, chunks)
	go relayStream(stderr, true, chunks)

	openStreams := 2
	streamDetected := false
	for openStreams > 0 {
		chunk := <-chunks
		if chunk.err != nil {
			stopSpinnerUpdate()
			_ = spin.Stop(fmt.Sprintf("%s failed", startText), laslig.NoticeErrorLevel)
			_ = cmd.Wait()
			return fmt.Errorf("stream %s %s: %w", name, strings.Join(args, " "), chunk.err)
		}
		if chunk.eof {
			openStreams--
			continue
		}
		if len(chunk.data) == 0 {
			continue
		}
		if !streamDetected {
			streamDetected = true
			stopSpinnerUpdate()
			if err := spin.Stop(handoffText, laslig.NoticeSuccessLevel); err != nil {
				return fmt.Errorf("stop spinner for %s %s: %w", name, strings.Join(args, " "), err)
			}
		}
		target := io.Writer(os.Stdout)
		if chunk.stderr {
			target = os.Stderr
		}
		if _, err := target.Write(chunk.data); err != nil {
			_ = cmd.Wait()
			return fmt.Errorf("write streamed output for %s %s: %w", name, strings.Join(args, " "), err)
		}
	}

	stopSpinnerUpdate()
	if !streamDetected {
		if err := spin.Stop(quietSuccessText, laslig.NoticeSuccessLevel); err != nil {
			return fmt.Errorf("stop quiet spinner for %s %s: %w", name, strings.Join(args, " "), err)
		}
	}

	if err := cmd.Wait(); err != nil {
		return fmt.Errorf("%s %s: %w", name, strings.Join(args, " "), err)
	}
	return nil
}

// runQuietSpinnerEnv executes one quiet command while rendering one transient spinner during the wait.
func runQuietSpinnerEnv(printer *laslig.Printer, extraEnv []string, startText string, successText string, name string, args ...string) error {
	spin := printer.NewSpinner()
	if err := spin.Start(startText); err != nil {
		return fmt.Errorf("start spinner for %s %s: %w", name, strings.Join(args, " "), err)
	}

	cmd := exec.Command(name, args...)
	cmd.Env = append(os.Environ(), extraEnv...)
	data, err := cmd.CombinedOutput()
	if err != nil {
		_ = spin.Stop(fmt.Sprintf("%s failed", startText), laslig.NoticeErrorLevel)
		message := strings.TrimSpace(string(data))
		if message != "" {
			return fmt.Errorf("%s %s: %w\n%s", name, strings.Join(args, " "), err, message)
		}
		return fmt.Errorf("%s %s: %w", name, strings.Join(args, " "), err)
	}
	if err := spin.Stop(successText, laslig.NoticeSuccessLevel); err != nil {
		return fmt.Errorf("stop spinner for %s %s: %w", name, strings.Join(args, " "), err)
	}
	return nil
}

// relayStream forwards one command stream to the handoff loop without assuming line-oriented output.
func relayStream(source io.ReadCloser, stderr bool, chunks chan<- streamedChunk) {
	defer source.Close()
	buffer := make([]byte, 4096)
	for {
		n, err := source.Read(buffer)
		if n > 0 {
			chunk := append([]byte(nil), buffer[:n]...)
			chunks <- streamedChunk{data: chunk, stderr: stderr}
		}
		if err != nil {
			if errors.Is(err, io.EOF) {
				chunks <- streamedChunk{stderr: stderr, eof: true}
				return
			}
			chunks <- streamedChunk{stderr: stderr, err: err}
			return
		}
	}
}

// isTruthy reports whether one env value should be treated as enabled.
func isTruthy(value string) bool {
	switch strings.ToLower(strings.TrimSpace(value)) {
	case "1", "true", "yes", "on":
		return true
	default:
		return false
	}
}
