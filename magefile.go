//go:build mage

// Package main defines Mage targets for the Hylla rebuild.
//
// Aligned to the canonical 12-target shape (per tillsyn P6, 2026-05-30) shared
// across all sibling projects so dispatched agents always know the gate name:
// Test, TestPkg, TestFunc, Race, RacePkg, Format, FormatFile, FormatCheck, Vet,
// VetPkg, Tidy, CI (default). poly-specific surfaces preserved: Build, CheckPkg
// (the richer per-package race+vet+coverage-floor gate, `check-pkg` alias),
// Integration, UiDev, UiBuild. The historical `check` (→ CI) and `fix` (→
// Format) invocations survive as aliases. Additional surfaces (dev, inspect,
// install, dgraph:*, bootstrap) arrive in later drops when their dependencies
// land — see SKETCH §2.7 / §6 boundary invariants. Build verification routes
// through these targets only; raw `go test` / `go build` / `go vet` is
// forbidden per project CLAUDE.md § "Build Verification".
package main

import (
	"bufio"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
)

// Default is the mage default target invoked when `mage` is run with no
// argument. Per DROP_3 PLAN.md acceptance 3.1.A5 this was the Check target;
// renamed to CI per the canonical 12-target shape (2026-05-30). The `check`
// alias preserves the historical invocation.
var Default = CI

// Aliases preserves the familiar hyphenated/historical task names while keeping
// the visible target list aligned with the canonical 12-target shape shared
// across all sibling projects (so dispatched agents always know the gate name).
var Aliases = map[string]interface{}{
	"check":        CI,
	"check-pkg":    CheckPkg,
	"fix":          Format,
	"fmt":          Format,
	"fmt-check":    FormatCheck,
	"format-check": FormatCheck,
	"format-file":  FormatFile,
	"test-func":    TestFunc,
	"test-pkg":     TestPkg,
	"race-pkg":     RacePkg,
	"vet-pkg":      VetPkg,
	"ui-dev":       UiDev,
	"ui-build":     UiBuild,
}

// coverageThreshold is the per-package coverage floor in percent.
//
// Per SPEC §1.2.1 the hard floor is 70%; the project-wide target is 90%.
// DROP_3 PLAN.md acceptance 3.1.A4 + 3.2.A7 + SKETCH §9.5 lock this gate to
// per-package scope, applied only to packages that have at least one
// *_test.go file. Testless packages are excluded (no tests, no coverage to
// gate). The 70.0 here is the rebuild's authoritative floor.
const coverageThreshold = 70.0

// binDir is the rebuild's local binary output directory.
//
// `mage build` writes the hylla binary to bin/hylla. The path is
// rebuild-local and build-QA can locate the binary deterministically for the
// 3.1.A3 byte-exact help-stub check.
const binDir = "bin"

// Build compiles the rebuild's hylla CLI binary into bin/hylla.
//
// Routes through `go build` inside this magefile (the canonical path per
// CLAUDE.md § "Build Verification") rather than letting callers run raw go
// commands. The output path is pinned so build-QA scripts can `./bin/hylla
// --help` without discovering the binary's location dynamically.
func Build() error {
	if err := os.MkdirAll(binDir, 0o755); err != nil {
		return fmt.Errorf("create bin dir: %w", err)
	}
	out := filepath.Join(binDir, "hylla")
	cmd := exec.Command("go", "build", "-o", out, "./cmd/hylla")
	cmd.Stdout = os.Stdout
	cmd.Stderr = os.Stderr
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("go build ./cmd/hylla: %w", err)
	}
	return nil
}

// CI runs the rebuild's deterministic verification gate: FormatCheck (gofumpt
// -l), go vet across every package, race-detector tests with atomic coverage
// profile across every package, the per-package coverage floor (70%, applied
// only to packages with at least one *_test.go file), and Tidy (go mod tidy +
// drift check).
//
// Renamed from `Check` per the canonical 12-target shape (2026-05-30); the
// `check` alias preserves the historical invocation. FormatCheck + Tidy are
// NEW stages added for canonical consistency — they may surface preexisting
// formatting drift or go.mod drift on first run; see R_SHIP_HANDOFF.md.
//
// Per SKETCH §9.5 the per-package, tests-having-only floor matches Go's
// standard granularity — packages with zero test files are not gated.
func CI() error {
	if err := FormatCheck(); err != nil {
		return err
	}
	if err := goVet("./..."); err != nil {
		return err
	}
	if err := goTest("./..."); err != nil {
		return err
	}
	if err := coverageGate("cover.out", "."); err != nil {
		return err
	}
	return tidyCheck()
}

// CheckPkg runs the same race-detector + go-vet + coverage-gate pipeline as
// Check, scoped to a single package import path (e.g. `mage checkPkg
// internal/core`).
//
// Per DROP_3 PLAN.md acceptance 3.1.A2 the argument form is the bare
// import-relative path (e.g. internal/core), NOT the dot-slash relative form
// (./internal/core) and NOT the full module path. The function normalises by
// prepending ./ before invoking go test / go vet so callers can use the
// natural import form (which is what 3.2's build-QA uses for
// `mage checkPkg internal/core`).
//
// The argument is gated through path/filepath.IsLocal so any input that would
// escape the module root (containing "..", absolute, empty, Windows-reserved)
// is rejected before go test / go vet are invoked. `.` is rejected explicitly
// (filepath.IsLocal accepts ".") since "run go test against everything" is
// what `mage check` already does; CheckPkg is the per-package gate. A `:` is
// rejected defensively to catch Windows-style drive letters and URI-shaped
// inputs that IsLocal does not flag on Unix.
//
// Closes build-QA falsification R1 C30 (path-escape via `mage checkPkg
// ../internal/core`).
func CheckPkg(pkg string) error {
	if pkg == "" {
		return fmt.Errorf("checkPkg: pkg argument is required (e.g. `mage checkPkg internal/core`)")
	}
	if strings.ContainsRune(pkg, ':') || !filepath.IsLocal(pkg) || filepath.Clean(pkg) == "." {
		return fmt.Errorf("checkPkg: %q is not a local package path (must be a relative path inside the module root)", pkg)
	}
	target := "./" + strings.TrimPrefix(pkg, "./")
	if err := goTest(target); err != nil {
		return err
	}
	if err := goVet(target); err != nil {
		return err
	}
	// Pass target as the walk root so coverageGate only inspects test-file
	// presence within the target package directory, not the full tree. Without
	// this scoping, a legitimately testless target package (e.g.
	// internal/ports, a types-only package before its test droplet lands) would
	// cause coverageGate to scan the entire module tree, find test-bearing
	// sibling packages (e.g. internal/core), then report them as
	// "placeholder-test" failures because their coverage data is absent from
	// the single-package cover.out. See DROP_5c droplet 5c.1.5 root-cause
	// analysis.
	return coverageGate("cover.out", target)
}

// Format runs the rebuild's formatter in place across the whole tree. Prefers
// gofumpt if installed (per project CLAUDE.md § "Tech Stack" → gofumpt-formatted
// code); falls back to gofmt -w when gofumpt is not on PATH.
//
// Renamed from `Fix` per the canonical 12-target shape (2026-05-30); the `fix`
// and `fmt` aliases preserve the historical/canonical invocations.
func Format() error {
	tool, _ := formatTool()
	cmd := exec.Command(tool, "-w", ".")
	cmd.Stdout = os.Stdout
	cmd.Stderr = os.Stderr
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("%s -w .: %w", tool, err)
	}
	return nil
}

// FormatFile rewrites ONE file (or directory) in place with gofumpt (gofmt
// fallback). Builder + build-QA surface — formats only the file(s) just edited.
func FormatFile(path string) error {
	path = strings.TrimSpace(path)
	if path == "" {
		return fmt.Errorf("formatFile: path required (e.g. mage formatFile internal/core/foo.go)")
	}
	if _, err := os.Stat(path); err != nil {
		return fmt.Errorf("formatFile %q: %w", path, err)
	}
	tool, _ := formatTool()
	cmd := exec.Command(tool, "-w", path)
	cmd.Stdout = os.Stdout
	cmd.Stderr = os.Stderr
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("%s -w %s: %w", tool, path, err)
	}
	return nil
}

// FormatCheck fails if any Go file is not formatter-clean (gofumpt -l, gofmt -l
// fallback). Non-empty listing = drift; the offending paths surface on stderr.
func FormatCheck() error {
	tool, _ := formatTool()
	cmd := exec.Command(tool, "-l", ".")
	out, err := cmd.Output()
	if err != nil {
		return fmt.Errorf("%s -l .: %w", tool, err)
	}
	if strings.TrimSpace(string(out)) != "" {
		fmt.Fprint(os.Stderr, string(out))
		return fmt.Errorf("files are not %s-clean (run `mage format`)", tool)
	}
	return nil
}

// formatTool returns the formatter binary to use — gofumpt when on PATH, else
// gofmt. The bool reports whether gofumpt (the preferred tool) was found.
func formatTool() (string, bool) {
	if _, err := exec.LookPath("gofumpt"); err == nil {
		return "gofumpt", true
	}
	return "gofmt", false
}

// goTest runs `go test -race -coverprofile=cover.out -covermode=atomic
// <target>` so race detection is on by default per CLAUDE.md § "Concurrency"
// (race detector always on in tests) and coverage is captured for the gate.
func goTest(target string) error {
	cmd := exec.Command("go", "test", "-race", "-coverprofile=cover.out", "-covermode=atomic", target)
	cmd.Stdout = os.Stdout
	cmd.Stderr = os.Stderr
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("go test %s: %w", target, err)
	}
	return nil
}

// goVet runs `go vet <target>` and surfaces any diagnostic as a hard failure.
func goVet(target string) error {
	cmd := exec.Command("go", "vet", target)
	cmd.Stdout = os.Stdout
	cmd.Stderr = os.Stderr
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("go vet %s: %w", target, err)
	}
	return nil
}

// --- Canonical 12-target shape (per tillsyn P6 — names identical across every
// sibling project so dispatched agents always know the gate name). These sit
// alongside poly's richer Check-lineage gate (now CI) + CheckPkg per-package
// gate, which keep their coverage-floor machinery. ---

// Test runs `go test -count=1 ./...` (no race, no coverage). Closeout/orch surface.
func Test() error {
	return goRun("test", "-count=1", "./...")
}

// TestPkg runs `go test -count=1 <pkg>` for ONE package (no race). Plan-QA surface.
func TestPkg(pkg string) error {
	target, err := normalizePkg(pkg)
	if err != nil {
		return fmt.Errorf("testPkg: %w", err)
	}
	return goRun("test", "-count=1", target)
}

// TestFunc runs `go test -run "^<testName>$" -race -count=1 <pkg>` — ONE named
// test function in ONE package with race detection. Builder + build-QA surface.
func TestFunc(pkg, testName string) error {
	target, err := normalizePkg(pkg)
	if err != nil {
		return fmt.Errorf("testFunc: %w", err)
	}
	testName = strings.TrimSpace(testName)
	if testName == "" {
		return fmt.Errorf("testFunc: test function name required (e.g. mage testFunc internal/core TestMyThing)")
	}
	return goRun("test", "-run", "^"+testName+"$", "-race", "-count=1", target)
}

// Race runs `go test -race -count=1 ./...`. Closeout/orch surface.
func Race() error {
	return goRun("test", "-race", "-count=1", "./...")
}

// RacePkg runs `go test -race -count=1 <pkg>` for ONE package. Build-QA surface.
func RacePkg(pkg string) error {
	target, err := normalizePkg(pkg)
	if err != nil {
		return fmt.Errorf("racePkg: %w", err)
	}
	return goRun("test", "-race", "-count=1", target)
}

// Vet runs `go vet ./...`.
func Vet() error {
	return goVet("./...")
}

// VetPkg runs `go vet <pkg>` for ONE package. Builder + build-QA surface.
func VetPkg(pkg string) error {
	target, err := normalizePkg(pkg)
	if err != nil {
		return fmt.Errorf("vetPkg: %w", err)
	}
	return goVet(target)
}

// Tidy runs `go mod tidy` and fails if go.mod or go.sum changed.
func Tidy() error {
	return tidyCheck()
}

// goRun runs `go <args>` streaming stdout/stderr to the terminal.
func goRun(args ...string) error {
	cmd := exec.Command("go", args...)
	cmd.Stdout = os.Stdout
	cmd.Stderr = os.Stderr
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("go %s: %w", strings.Join(args, " "), err)
	}
	return nil
}

// normalizePkg validates a caller-supplied package path and returns the
// dot-slash relative form. Accepts the bare import-relative form (internal/core)
// or the dot-slash form (./internal/core); rejects escapes via filepath.IsLocal.
// Mirrors CheckPkg's guard so the canonical per-package targets share its safety.
func normalizePkg(pkg string) (string, error) {
	pkg = strings.TrimSpace(pkg)
	if pkg == "" {
		return "", fmt.Errorf("package path required (e.g. internal/core)")
	}
	trimmed := strings.TrimPrefix(pkg, "./")
	if strings.ContainsRune(trimmed, ':') || !filepath.IsLocal(trimmed) {
		return "", fmt.Errorf("%q is not a local package path (must be a relative path inside the module root)", pkg)
	}
	return "./" + trimmed, nil
}

// tidyCheck runs `go mod tidy` and fails if go.mod or go.sum drifted.
func tidyCheck() error {
	before, err := snapshotFiles("go.mod", "go.sum")
	if err != nil {
		return err
	}
	if err := goRun("mod", "tidy"); err != nil {
		return err
	}
	after, err := snapshotFiles("go.mod", "go.sum")
	if err != nil {
		return err
	}
	if before != after {
		return errors.New("go.mod or go.sum changed; commit the tidy result")
	}
	return nil
}

// snapshotFiles concatenates the given files' contents for drift comparison.
// Missing files (e.g. go.sum on a freshly-tidied module) are treated as empty.
func snapshotFiles(paths ...string) (string, error) {
	var b strings.Builder
	for _, p := range paths {
		data, err := os.ReadFile(p)
		if err != nil {
			if errors.Is(err, os.ErrNotExist) {
				continue
			}
			return "", fmt.Errorf("snapshot %s: %w", p, err)
		}
		b.WriteString(p)
		b.WriteByte('\n')
		b.Write(data)
		b.WriteByte('\n')
	}
	return b.String(), nil
}

// coverageGate parses the cover.out profile and enforces the per-package
// coverage floor. Packages with zero *_test.go files are excluded from the
// gate per SKETCH §9.5 — they have no tests, so they have no coverage to
// enforce. This matches Go's standard granularity (per-package, not per-file).
//
// walkRoot controls which directory subtree is walked when scanning for
// *_test.go files. Check passes "." (full tree). CheckPkg passes the target
// package directory (e.g. "./internal/ports") so that the gate only considers
// test-file presence within that package and does not misreport sibling
// packages as placeholder-test failures when their coverage data is absent
// from the single-package cover.out.
//
//   - "zero test files in walkRoot" (legitimate testless package) → gate is a
//     no-op; returns nil.
//   - "*_test.go present in walkRoot but no TestX functions ran" (placeholder
//     test) → fails loudly per [[fail-loud-always]].
//
// The profile may legitimately not exist (e.g. `go test ./...` against a tree
// with zero test files in any package); that is treated as
// gate-passes-trivially.
func coverageGate(profilePath, walkRoot string) error {
	f, err := os.Open(profilePath)
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			return nil
		}
		return fmt.Errorf("open coverage profile %s: %w", profilePath, err)
	}
	defer f.Close()

	// per-package totals: pkg -> (covered statements, total statements). The
	// pkg key is the package's import path as it appears in the profile (e.g.
	// github.com/evanmschultz/hylla/cmd/hylla).
	type cov struct {
		covered int64
		total   int64
	}
	pkgs := map[string]*cov{}
	scanner := bufio.NewScanner(f)
	first := true
	for scanner.Scan() {
		line := scanner.Text()
		if first {
			// First line is the mode declaration (e.g. "mode: atomic"); skip.
			first = false
			continue
		}
		if line == "" {
			continue
		}
		// Format: <file>:<startLine>.<startCol>,<endLine>.<endCol> <numStatements> <count>
		// File path includes the module path; package is everything up to the last /.
		spaceIdx := strings.IndexByte(line, ' ')
		if spaceIdx < 0 {
			continue
		}
		fileLoc := line[:spaceIdx]
		rest := strings.TrimSpace(line[spaceIdx+1:])
		fields := strings.Fields(rest)
		if len(fields) != 2 {
			continue
		}
		numStmts, err := strconv.ParseInt(fields[0], 10, 64)
		if err != nil {
			continue
		}
		count, err := strconv.ParseInt(fields[1], 10, 64)
		if err != nil {
			continue
		}
		// Strip the trailing ":<startLine>.<startCol>,..." region marker by
		// finding the last ':' before the region; file path is everything
		// before that ':'.
		colonIdx := strings.LastIndexByte(fileLoc, ':')
		if colonIdx < 0 {
			continue
		}
		filePath := fileLoc[:colonIdx]
		// Package import path is the directory containing the file.
		pkg := filePath
		if slash := strings.LastIndexByte(filePath, '/'); slash >= 0 {
			pkg = filePath[:slash]
		}
		c, ok := pkgs[pkg]
		if !ok {
			c = &cov{}
			pkgs[pkg] = c
		}
		c.total += numStmts
		if count > 0 {
			c.covered += numStmts
		}
	}
	if err := scanner.Err(); err != nil {
		return fmt.Errorf("read coverage profile: %w", err)
	}

	// Determine which packages have at least one *_test.go file. Per SKETCH
	// §9.5 the gate applies only to packages with tests; testless packages
	// are excluded. The walk maps import paths back to filesystem dirs by
	// finding go.mod above the working dir, then matching pkg suffixes.
	// walkRoot scopes the scan to the relevant subtree (full tree for Check,
	// single package dir for CheckPkg) so sibling packages do not bleed into
	// a per-package gate run.
	hasTests, err := packagesWithTests(walkRoot)
	if err != nil {
		return fmt.Errorf("scan for test files: %w", err)
	}

	var failures []string
	// Iterate hasTests (not pkgs) so packages declared "has tests" via file
	// presence but absent / empty in the coverage profile are caught. A
	// package can land in hasTests but produce zero coverage rows when every
	// *_test.go in it is excluded by build tag (e.g. //go:build never) and
	// the package has no production *.go files for the profile to instrument,
	// OR when the test files compile but no func TestX runs. Either way a
	// hasTests package with zero coverage rows is a placeholder-test bypass
	// per SKETCH §9.9 / CLAUDE.md M12 — fail loudly.
	//
	// Closes build-QA falsification R1 C31.
	for pkg := range hasTests {
		c, ok := pkgs[pkg]
		if !ok || c.total == 0 {
			failures = append(failures, fmt.Sprintf("  %s: *_test.go files present but no test functions ran (placeholder-test? excluded by build tag?)", pkg))
			continue
		}
		pct := float64(c.covered) / float64(c.total) * 100.0
		if pct < coverageThreshold {
			failures = append(failures, fmt.Sprintf("  %s: %.1f%% < %.1f%%", pkg, pct, coverageThreshold))
		}
	}
	if len(failures) > 0 {
		return fmt.Errorf("coverage floor (%.1f%%) violated:\n%s", coverageThreshold, strings.Join(failures, "\n"))
	}
	return nil
}

// packagesWithTests walks the rebuild tree rooted at root and returns the set
// of package import paths that have at least one *_test.go file. The import
// path is constructed by reading the module path from go.mod and appending the
// package's relative directory.
//
// root is the filesystem directory to walk. Callers pass "." for a full-tree
// scan (Check) or a specific package directory such as "./internal/ports" for a
// single-package scan (CheckPkg). Scoping the walk prevents false-positive
// placeholder-test failures when a per-package cover.out is absent for sibling
// packages that were not part of the tested target.
//
// This is the SKETCH §9.5 testless-carve-out enforcement point: only packages
// in this set are subject to the coverage gate.
func packagesWithTests(root string) (map[string]bool, error) {
	modPath, err := readModulePath("go.mod")
	if err != nil {
		return nil, err
	}
	out := map[string]bool{}
	err = filepath.WalkDir(root, func(path string, d fs.DirEntry, walkErr error) error {
		if walkErr != nil {
			return walkErr
		}
		if d.IsDir() {
			// Skip vendor / hidden / bin so we don't traverse build output.
			name := d.Name()
			if name == "bin" || name == "vendor" || (name != "." && strings.HasPrefix(name, ".")) {
				return fs.SkipDir
			}
			return nil
		}
		if !strings.HasSuffix(path, "_test.go") {
			return nil
		}
		dir := filepath.Dir(path)
		rel := filepath.ToSlash(dir)
		if rel == "." {
			out[modPath] = true
			return nil
		}
		out[modPath+"/"+rel] = true
		return nil
	})
	if err != nil {
		return nil, fmt.Errorf("walk for test files: %w", err)
	}
	return out, nil
}

// readModulePath reads go.mod and returns the module path declared on the
// `module` directive.
func readModulePath(goModPath string) (string, error) {
	f, err := os.Open(goModPath)
	if err != nil {
		return "", fmt.Errorf("open %s: %w", goModPath, err)
	}
	defer f.Close()
	scanner := bufio.NewScanner(f)
	for scanner.Scan() {
		line := strings.TrimSpace(scanner.Text())
		if strings.HasPrefix(line, "module ") {
			return strings.TrimSpace(strings.TrimPrefix(line, "module")), nil
		}
	}
	if err := scanner.Err(); err != nil {
		return "", fmt.Errorf("read %s: %w", goModPath, err)
	}
	return "", fmt.Errorf("module directive not found in %s", goModPath)
}

// UiDev runs `wails dev` inside ui/. Hot-reload Wails+Astro loop: launches the
// Astro dev server on http://localhost:4348 (per ui/frontend/astro.config.mjs +
// ui/wails.json frontend:dev:serverUrl), builds the Go host with the `wails`
// build tag, runs the Wails AssetServer on http://localhost:34917 with
// window.go.main.App.* IPC bindings injected against the live Go backend,
// opens a native WebView window pointing at 34917 with live-reload wired to
// both sides. Invoke as `mage uiDev` from the project root.
//
// Port choice: 34917 is the Hylla-specific Wails AssetServer port (set via
// the `-devserver localhost:34917` CLI flag below). Wails' factory default is
// 34115, which collides with every other Wails app on the same machine —
// notably the dev's Tillsyn desktop app, which keeps the default. Hylla picks
// 34917 to coexist with any other locally-running Wails app indefinitely
// (Wails-family 34xxx range, 917 suffix not used by any common dev tool).
//
// Playwright / FE QA target: http://localhost:34917 (NOT 4348 — the bare
// Astro standalone has no window.go bindings and silently produces empty-
// state false-PASSES). See docs/wails-e2e-playwright-best-practices-2026-05-22.md.
//
// Requires the wails v2 CLI on $PATH and pnpm. Run `go mod tidy` +
// `cd ui/frontend && pnpm install` before first invocation.
func UiDev() error {
	cmd := exec.Command("wails", "dev", "-devserver", "localhost:34917")
	cmd.Dir = "ui"
	cmd.Stdout = os.Stdout
	cmd.Stderr = os.Stderr
	cmd.Stdin = os.Stdin
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("wails dev: %w", err)
	}
	return nil
}

// UiBuild runs `wails build` inside ui/. Production binary emitting
// ui/build/bin/Hylla.app on macOS (platform-equivalent paths on Linux/Windows).
// Embeds the built Astro output at compile time via //go:embed in ui/main.go.
// Invoke as `mage uiBuild` from the project root.
func UiBuild() error {
	cmd := exec.Command("wails", "build")
	cmd.Dir = "ui"
	cmd.Stdout = os.Stdout
	cmd.Stderr = os.Stderr
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("wails build: %w", err)
	}
	return nil
}

// Integration runs the rebuild's opt-in real-integration tests against live
// container dependencies (currently the DGraph standalone container spun up
// by testcontainers-go in internal/adapters/storage/dgraph). The target is
// kept OFF the default `mage check` pipeline per CLAUDE.md § "Build
// Verification" — integration tests need Docker, take longer than the unit
// suite, and only become required when storage / live-provider behavior
// changes.
//
// Requirements:
//
//  1. Docker daemon must be running and reachable by the current user.
//     testcontainers-go uses the Docker socket to spin up the
//     dgraph/standalone container; without Docker the test setup fails fast
//     rather than hanging.
//  2. The HYLLA_INTEGRATION=1 environment variable is set automatically by
//     this target. Tests guard on it so a stray `go test -tags=integration`
//     invocation outside this target still short-circuits if Docker is
//     unavailable (the env var is the second-layer gate).
//
// Invocation:
//
//	mage integration
//
// Build tag: -tags=integration selects every *_test.go that begins with
// //go:build integration. Race detector is on; -p 1 serializes package
// execution so only one heavy dgraph testcontainers container runs at a time
// (v25.3.5 never stabilizes under concurrent multi-container load); timeout
// is bumped to 30m to accommodate the serialized container startup sequence
// on cold-Docker hosts.
//
// Per droplet_11_6 AC A8: the target is documented as Docker-required and
// passes HYLLA_INTEGRATION=1 to the child go-test process.
func Integration() error {
	cmd := exec.Command("go", "test", "-p", "1", "-race", "-tags=integration", "-timeout=30m", "./...")
	cmd.Env = append(os.Environ(), "HYLLA_INTEGRATION=1")
	cmd.Stdout = os.Stdout
	cmd.Stderr = os.Stderr
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("go test -tags=integration: %w", err)
	}
	return nil
}
