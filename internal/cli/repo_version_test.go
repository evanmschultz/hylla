// Package cli provides tests for repo version helpers.
package cli

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// TestParseSemverTag_Valid verifies semver parsing for stable tags.
func TestParseSemverTag_Valid(t *testing.T) {
	t.Parallel()
	parsed, ok := parseSemverTag("v1.2.3")
	if !ok {
		t.Fatalf("expected semver to parse")
	}
	if parsed.Major != 1 || parsed.Minor != 2 || parsed.Patch != 3 || parsed.Pre != "" {
		t.Fatalf("unexpected parts: %+v", parsed)
	}
}

// TestParseSemverTag_PreRelease verifies prerelease parsing.
func TestParseSemverTag_PreRelease(t *testing.T) {
	t.Parallel()
	parsed, ok := parseSemverTag("v1.2.3-rc.1")
	if !ok {
		t.Fatalf("expected prerelease to parse")
	}
	if parsed.Pre != "rc.1" {
		t.Fatalf("expected prerelease rc.1, got %q", parsed.Pre)
	}
}

// TestParseSemverTag_ModulePrefixed verifies module-prefixed semver tag parsing.
func TestParseSemverTag_ModulePrefixed(t *testing.T) {
	t.Parallel()
	parsed, ok := parseSemverTag("submodule/v1.2.3")
	if !ok {
		t.Fatalf("expected module-prefixed semver to parse")
	}
	if parsed.Prefix != "submodule" {
		t.Fatalf("expected prefix submodule, got %q", parsed.Prefix)
	}
	if parsed.Major != 1 || parsed.Minor != 2 || parsed.Patch != 3 {
		t.Fatalf("unexpected parts: %+v", parsed)
	}
}

// TestLatestSemverTagFromList verifies highest semver is selected.
func TestLatestSemverTagFromList(t *testing.T) {
	t.Parallel()
	tags := []string{"v1.2.3", "v1.3.0", "v1.2.3-rc.1", "not-a-tag"}
	latest := latestSemverTagFromList(tags)
	if latest != "v1.3.0" {
		t.Fatalf("expected v1.3.0, got %q", latest)
	}
}

// TestLatestSemverTagFromList_ModulePrefixed verifies module-prefixed semver tags are considered.
func TestLatestSemverTagFromList_ModulePrefixed(t *testing.T) {
	t.Parallel()
	tags := []string{"sub/v0.0.9", "sub/v0.0.10", "not-a-tag"}
	latest := latestSemverTagFromList(tags)
	if latest != "sub/v0.0.10" {
		t.Fatalf("expected sub/v0.0.10, got %q", latest)
	}
}

// TestLatestSemverTagFromList_PrefersUnprefixed verifies root tags win when both root and module tags exist.
func TestLatestSemverTagFromList_PrefersUnprefixed(t *testing.T) {
	t.Parallel()
	tags := []string{"v1.2.3", "sub/v9.9.9"}
	latest := latestSemverTagFromList(tags)
	if latest != "v1.2.3" {
		t.Fatalf("expected v1.2.3, got %q", latest)
	}
}

// TestPseudoVersion_FromRelease verifies patch bump pseudo-version formatting.
func TestPseudoVersion_FromRelease(t *testing.T) {
	t.Parallel()
	stamp := time.Date(2025, 2, 5, 12, 34, 56, 0, time.UTC)
	got := pseudoVersion("v0.4.4", "v0", stamp, "3b93b3b1c60ff8e4957e62e20f35c6b12c5a6ad1")
	want := "v0.4.5-0.20250205123456-3b93b3b1c60f"
	if got != want {
		t.Fatalf("expected %q, got %q", want, got)
	}
}

// TestPseudoVersion_PreRelease verifies prerelease pseudo-version formatting.
func TestPseudoVersion_PreRelease(t *testing.T) {
	t.Parallel()
	stamp := time.Date(2025, 2, 5, 12, 34, 56, 0, time.UTC)
	got := pseudoVersion("v1.2.3-rc.1", "v1", stamp, "abc1234567890")
	want := "v1.2.3-rc.1.0.20250205123456-abc123456789"
	if got != want {
		t.Fatalf("expected %q, got %q", want, got)
	}
}

// TestPseudoVersion_NoBase verifies pseudo-version when no tags exist.
func TestPseudoVersion_NoBase(t *testing.T) {
	t.Parallel()
	stamp := time.Date(2025, 2, 5, 12, 34, 56, 0, time.UTC)
	got := pseudoVersion("", "v2", stamp, "abc1234567890")
	want := "v2.0.0-20250205123456-abc123456789"
	if got != want {
		t.Fatalf("expected %q, got %q", want, got)
	}
}

// TestModulePathMajor verifies module major extraction.
func TestModulePathMajor(t *testing.T) {
	t.Parallel()
	if got := modulePathMajor("github.com/acme/foo/v2"); got != "v2" {
		t.Fatalf("expected v2, got %q", got)
	}
	if got := modulePathMajor("github.com/acme/foo"); got != "v0" {
		t.Fatalf("expected v0, got %q", got)
	}
}

// TestResolveRequestedRef verifies ref precedence.
func TestResolveRequestedRef(t *testing.T) {
	t.Parallel()
	if got := resolveRequestedRef("main", "v1.0.0"); got != "main" {
		t.Fatalf("expected main, got %q", got)
	}
	if got := resolveRequestedRef("", "v1.0.0"); got != "v1.0.0" {
		t.Fatalf("expected v1.0.0, got %q", got)
	}
}

// TestBuildRepoVersionInfo_ExactSemverTag verifies exact semver tags are preserved as module versions.
func TestBuildRepoVersionInfo_ExactSemverTag(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	commit, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "v1.2.3", strings.TrimSpace(commit)); err != nil {
		t.Fatalf("git tag: %v", err)
	}
	info, err := buildRepoVersionInfo(context.Background(), repo, "example.com/repo", strings.TrimSpace(commit), "v1.2.3", "v1.2.3")
	if err != nil {
		t.Fatalf("buildRepoVersionInfo: %v", err)
	}
	if info.Commit != strings.TrimSpace(commit) {
		t.Fatalf("expected commit %q, got %q", strings.TrimSpace(commit), info.Commit)
	}
	if info.ModuleVersion != "v1.2.3" {
		t.Fatalf("expected module version v1.2.3, got %q", info.ModuleVersion)
	}
	if info.LatestTag != "v1.2.3" || info.LatestRelease != "v1.2.3" {
		t.Fatalf("unexpected latest metadata: latest_tag=%q latest_release=%q", info.LatestTag, info.LatestRelease)
	}
}

// TestBuildRepoVersionInfo_ExactSemverTag_ModulePrefixed verifies module versions stay canonical when tags are module-prefixed.
func TestBuildRepoVersionInfo_ExactSemverTag_ModulePrefixed(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	commit, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "sub/v1.2.3", strings.TrimSpace(commit)); err != nil {
		t.Fatalf("git tag: %v", err)
	}
	info, err := buildRepoVersionInfo(context.Background(), repo, "example.com/repo", strings.TrimSpace(commit), "sub/v1.2.3", "sub/v1.2.3")
	if err != nil {
		t.Fatalf("buildRepoVersionInfo: %v", err)
	}
	if info.ModuleVersion != "v1.2.3" {
		t.Fatalf("expected canonical module version v1.2.3, got %q", info.ModuleVersion)
	}
}

// TestBuildRepoVersionInfo_PseudoVersionBetweenSemverTags verifies non-tag commits derive pseudo versions.
func TestBuildRepoVersionInfo_PseudoVersionBetweenSemverTags(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	firstCommit, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse first: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "v1.2.3", strings.TrimSpace(firstCommit)); err != nil {
		t.Fatalf("git tag: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repo, "second.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write second.go: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "add", "second.go"); err != nil {
		t.Fatalf("git add second.go: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "commit", "-m", "second"); err != nil {
		t.Fatalf("git commit second: %v", err)
	}
	secondCommit, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse second: %v", err)
	}
	info, err := buildRepoVersionInfo(context.Background(), repo, "example.com/repo", strings.TrimSpace(secondCommit), "v1.2.3", "v1.2.3")
	if err != nil {
		t.Fatalf("buildRepoVersionInfo: %v", err)
	}
	if info.Commit != strings.TrimSpace(secondCommit) {
		t.Fatalf("expected commit %q, got %q", strings.TrimSpace(secondCommit), info.Commit)
	}
	if !strings.HasPrefix(info.ModuleVersion, "v1.2.4-0.") {
		t.Fatalf("expected pseudo module version with v1.2.4-0 prefix, got %q", info.ModuleVersion)
	}
	if !strings.HasSuffix(info.ModuleVersion, shortHash(strings.TrimSpace(secondCommit))) {
		t.Fatalf("expected pseudo module version to end with short hash %q, got %q", shortHash(strings.TrimSpace(secondCommit)), info.ModuleVersion)
	}
}

// TestDefaultRepoRef verifies the default ref selection order.
func TestDefaultRepoRef(t *testing.T) {
	t.Parallel()
	if got := defaultArtifactRef("v1.2.3", "v1.2.0"); got != "v1.2.3" {
		t.Fatalf("expected v1.2.3, got %q", got)
	}
	if got := defaultArtifactRef("", "v1.2.0"); got != "v1.2.0" {
		t.Fatalf("expected v1.2.0, got %q", got)
	}
	if got := defaultArtifactRef("", ""); got != "HEAD" {
		t.Fatalf("expected HEAD, got %q", got)
	}
}

// TestParseSemverTag_Invalid verifies invalid tags are rejected.
func TestParseSemverTag_Invalid(t *testing.T) {
	t.Parallel()
	if _, ok := parseSemverTag("1.2.3"); ok {
		t.Fatalf("expected non-v tag to be invalid")
	}
	if _, ok := parseSemverTag("v1.2"); ok {
		t.Fatalf("expected incomplete tag to be invalid")
	}
	if _, ok := parseSemverTag("v1.2.x"); ok {
		t.Fatalf("expected non-numeric patch to be invalid")
	}
	if _, ok := parseSemverTag("sub/1.2.3"); ok {
		t.Fatalf("expected prefix without semver v-tag to be invalid")
	}
	if _, ok := parseSemverTag("sub//v1.2.3"); ok {
		t.Fatalf("expected malformed prefix tag to be invalid")
	}
}

// TestSemverCompare verifies comparison ordering.
func TestSemverCompare(t *testing.T) {
	t.Parallel()
	a, _ := parseSemverTag("v1.2.3")
	b, _ := parseSemverTag("v1.2.4")
	if semverCompare(a, b) >= 0 {
		t.Fatalf("expected v1.2.3 < v1.2.4")
	}
	if semverCompare(b, a) <= 0 {
		t.Fatalf("expected v1.2.4 > v1.2.3")
	}
	pre, _ := parseSemverTag("v1.2.3-rc.1")
	if semverCompare(pre, a) >= 0 {
		t.Fatalf("expected prerelease to sort below stable")
	}
}

// TestShortHash verifies hash shortening.
func TestShortHash(t *testing.T) {
	t.Parallel()
	if got := shortHash("abc"); got != "abc" {
		t.Fatalf("expected short hash to stay, got %q", got)
	}
	if got := shortHash("1234567890abcdef"); got != "1234567890ab" {
		t.Fatalf("expected 12-char hash, got %q", got)
	}
}

// TestGitExactSemverTag verifies exact semver tag discovery.
func TestGitExactSemverTag(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	commit, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "v1.2.3"); err != nil {
		t.Fatalf("git tag: %v", err)
	}
	tag, err := gitExactSemverTag(context.Background(), repo, commit)
	if err != nil {
		t.Fatalf("gitExactSemverTag: %v", err)
	}
	if tag != "v1.2.3" {
		t.Fatalf("expected v1.2.3, got %q", tag)
	}
}

// TestGitExactSemverTag_NonSemver verifies non-semver tags are ignored.
func TestGitExactSemverTag_NonSemver(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	commit, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "not-semver"); err != nil {
		t.Fatalf("git tag: %v", err)
	}
	tag, err := gitExactSemverTag(context.Background(), repo, commit)
	if err != nil {
		t.Fatalf("gitExactSemverTag: %v", err)
	}
	if tag != "" {
		t.Fatalf("expected empty tag, got %q", tag)
	}
}

// TestGitExactSemverTag_ModulePrefixed verifies exact module-prefixed semver tags are discovered.
func TestGitExactSemverTag_ModulePrefixed(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	commit, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "sub/v1.2.3"); err != nil {
		t.Fatalf("git tag: %v", err)
	}
	tag, err := gitExactSemverTag(context.Background(), repo, commit)
	if err != nil {
		t.Fatalf("gitExactSemverTag: %v", err)
	}
	if tag != "sub/v1.2.3" {
		t.Fatalf("expected sub/v1.2.3, got %q", tag)
	}
}

// TestGitLatestSemverTag_ModulePrefixed verifies latest semver discovery includes module-prefixed tags.
func TestGitLatestSemverTag_ModulePrefixed(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	if _, err := runGit(context.Background(), repo, "tag", "sub/v0.0.9"); err != nil {
		t.Fatalf("git tag sub/v0.0.9: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "sub/v0.0.10"); err != nil {
		t.Fatalf("git tag sub/v0.0.10: %v", err)
	}
	tag, err := gitLatestSemverTag(context.Background(), repo)
	if err != nil {
		t.Fatalf("gitLatestSemverTag: %v", err)
	}
	if tag != "sub/v0.0.10" {
		t.Fatalf("expected sub/v0.0.10, got %q", tag)
	}
}

// TestGitLatestSemverTag_PrefersUnprefixed verifies mixed tag sets default to root tags when available.
func TestGitLatestSemverTag_PrefersUnprefixed(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	if _, err := runGit(context.Background(), repo, "tag", "v1.2.3"); err != nil {
		t.Fatalf("git tag v1.2.3: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "sub/v9.9.9"); err != nil {
		t.Fatalf("git tag sub/v9.9.9: %v", err)
	}
	tag, err := gitLatestSemverTag(context.Background(), repo)
	if err != nil {
		t.Fatalf("gitLatestSemverTag: %v", err)
	}
	if tag != "v1.2.3" {
		t.Fatalf("expected v1.2.3, got %q", tag)
	}
}

// TestGitCommitTime verifies commit timestamps are parsed.
func TestGitCommitTime(t *testing.T) {
	pathEnv := os.Getenv("PATH")
	if pathEnv == "" {
		pathEnv = "/usr/bin:/bin:/usr/local/bin"
	}
	t.Setenv("PATH", pathEnv)
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	commit, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	stamp, err := gitCommitTime(context.Background(), repo, commit)
	if err != nil {
		t.Fatalf("gitCommitTime: %v", err)
	}
	if stamp.IsZero() {
		t.Fatalf("expected non-zero commit time")
	}
}
