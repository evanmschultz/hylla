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

// TestLatestSemverTagForRepoIDFromList_RootIgnoresPrefixed verifies root artifacts only resolve unprefixed tags.
func TestLatestSemverTagForRepoIDFromList_RootIgnoresPrefixed(t *testing.T) {
	t.Parallel()
	tags := []string{"v1.2.3", "codec/v9.9.9", "x/clock/v8.8.8"}
	latest := latestSemverTagForRepoIDFromList(tags, "github.com/acme/project")
	if latest != "v1.2.3" {
		t.Fatalf("expected v1.2.3, got %q", latest)
	}
}

// TestLatestSemverTagForRepoIDFromList_NestedUsesMatchingPrefix verifies nested artifacts resolve only matching prefix tags.
func TestLatestSemverTagForRepoIDFromList_NestedUsesMatchingPrefix(t *testing.T) {
	t.Parallel()
	tags := []string{"v1.2.3", "codec/v0.1.0", "codec/v0.2.0", "x/clock/v9.9.9"}
	latest := latestSemverTagForRepoIDFromList(tags, "github.com/acme/project/codec")
	if latest != "codec/v0.2.0" {
		t.Fatalf("expected codec/v0.2.0, got %q", latest)
	}
}

// TestLatestSemverTagForRepoIDFromList_MultiSegmentPrefix verifies multi-segment nested prefixes are matched exactly.
func TestLatestSemverTagForRepoIDFromList_MultiSegmentPrefix(t *testing.T) {
	t.Parallel()
	tags := []string{"x/clock/v0.1.0", "x/clock/v0.3.0", "x/other/v9.9.9", "clock/v9.9.9"}
	latest := latestSemverTagForRepoIDFromList(tags, "github.com/acme/project/x/clock")
	if latest != "x/clock/v0.3.0" {
		t.Fatalf("expected x/clock/v0.3.0, got %q", latest)
	}
}

// TestLatestSemverTagForRepoIDFromList_RootMajorVersionUsesRootTags verifies semantic import major suffixes still use root tags.
func TestLatestSemverTagForRepoIDFromList_RootMajorVersionUsesRootTags(t *testing.T) {
	t.Parallel()
	tags := []string{"v2.0.0", "v2.1.0", "codec/v9.9.9"}
	latest := latestSemverTagForRepoIDFromList(tags, "github.com/acme/project/v2")
	if latest != "v2.1.0" {
		t.Fatalf("expected v2.1.0, got %q", latest)
	}
}

// TestResolveSelectableArtifactID_FallsBackToLocalModule verifies nested local module roots infer the artifact identity from go.mod.
func TestResolveSelectableArtifactID_FallsBackToLocalModule(t *testing.T) {
	t.Parallel()
	repo := t.TempDir()
	moduleRoot := filepath.Join(repo, "codec")
	if err := os.MkdirAll(moduleRoot, 0o700); err != nil {
		t.Fatalf("mkdir codec: %v", err)
	}
	if err := os.WriteFile(filepath.Join(moduleRoot, "go.mod"), []byte("module github.com/acme/project/codec\n\ngo 1.26.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if got := resolveSelectableArtifactID(moduleRoot, "", ""); got != "github.com/acme/project/codec" {
		t.Fatalf("resolveSelectableArtifactID() = %q, want %q", got, "github.com/acme/project/codec")
	}
}

// TestResolveSelectableArtifactID_PrefersDetectedCanonicalID verifies GitHub-backed local ingests use the detected canonical source identity.
func TestResolveSelectableArtifactID_PrefersDetectedCanonicalID(t *testing.T) {
	t.Parallel()
	repo := t.TempDir()
	if err := os.WriteFile(filepath.Join(repo, "go.mod"), []byte("module github.com/old-owner/project\n\ngo 1.26.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if got := resolveSelectableArtifactID(repo, "", "github.com/acme/project"); got != "github.com/acme/project" {
		t.Fatalf("resolveSelectableArtifactID() = %q, want %q", got, "github.com/acme/project")
	}
}

// TestModuleTagPrefix verifies nested module tag prefixes are derived from artifact identities.
func TestModuleTagPrefix(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name   string
		repoID string
		want   string
	}{
		{name: "root github", repoID: "github.com/acme/project", want: ""},
		{name: "root github v2", repoID: "github.com/acme/project/v2", want: ""},
		{name: "nested github", repoID: "github.com/acme/project/codec", want: "codec"},
		{name: "nested github v2", repoID: "github.com/acme/project/codec/v2", want: "codec"},
		{name: "multi github", repoID: "github.com/acme/project/x/clock", want: "x/clock"},
		{name: "root generic", repoID: "example.com/project", want: ""},
		{name: "root generic v3", repoID: "example.com/project/v3", want: ""},
		{name: "nested generic", repoID: "example.com/project/codec", want: "codec"},
	}
	for _, tc := range cases {
		if got := moduleTagPrefix(tc.repoID); got != tc.want {
			t.Fatalf("%s: moduleTagPrefix(%q) = %q, want %q", tc.name, tc.repoID, got, tc.want)
		}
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

// TestNormalizeVersionSelector_ExactSemver verifies exact semver tags become filterable selectors.
func TestNormalizeVersionSelector_ExactSemver(t *testing.T) {
	t.Parallel()
	selector, ordinal := normalizeVersionSelector("v1.2.3")
	if selector != "v1.2.3" {
		t.Fatalf("selector = %q, want %q", selector, "v1.2.3")
	}
	if ordinal == 0 {
		t.Fatalf("expected non-zero semver ordinal")
	}
}

// TestNormalizeVersionSelector_PseudoVersionIgnored verifies pseudo versions do not open semver intervals.
func TestNormalizeVersionSelector_PseudoVersionIgnored(t *testing.T) {
	t.Parallel()
	selector, ordinal := normalizeVersionSelector("v1.2.4-0.20250205123456-abc123456789")
	if selector != "v1.2.4-0.20250205123456-abc123456789" {
		t.Fatalf("selector = %q", selector)
	}
	if ordinal != 0 {
		t.Fatalf("ordinal = %d, want 0", ordinal)
	}
}

// TestSemverOrdinal_Order verifies stable semver ordering across release stages.
func TestSemverOrdinal_Order(t *testing.T) {
	t.Parallel()
	alpha, ok := semverOrdinal("v1.2.3-alpha.1")
	if !ok {
		t.Fatalf("expected alpha semver ordinal")
	}
	beta, ok := semverOrdinal("v1.2.3-beta.1")
	if !ok {
		t.Fatalf("expected beta semver ordinal")
	}
	rc, ok := semverOrdinal("v1.2.3-rc.1")
	if !ok {
		t.Fatalf("expected rc semver ordinal")
	}
	stable, ok := semverOrdinal("v1.2.3")
	if !ok {
		t.Fatalf("expected stable semver ordinal")
	}
	next, ok := semverOrdinal("v1.2.4")
	if !ok {
		t.Fatalf("expected next patch semver ordinal")
	}
	if alpha >= beta || beta >= rc || rc >= stable || stable >= next {
		t.Fatalf("unexpected semver ordering: alpha=%d beta=%d rc=%d stable=%d next=%d", alpha, beta, rc, stable, next)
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

// TestResolveCheckoutTargetRef verifies checkout precedence stays aligned with ingest target selection.
func TestResolveCheckoutTargetRef(t *testing.T) {
	t.Parallel()
	if got := resolveCheckoutTargetRef("v1.0.0", "feature/bootstrap", "deadbeef", "persisted/main"); got != "deadbeef" {
		t.Fatalf("expected explicit commit to win, got %q", got)
	}
	if got := resolveCheckoutTargetRef("v1.0.0", "feature/bootstrap", "", "persisted/main"); got != "v1.0.0" {
		t.Fatalf("expected requested ref to win, got %q", got)
	}
	if got := resolveCheckoutTargetRef("", "feature/bootstrap", "", "persisted/main"); got != "feature/bootstrap" {
		t.Fatalf("expected explicit branch to win, got %q", got)
	}
	if got := resolveCheckoutTargetRef("", "", "", "persisted/main"); got != "persisted/main" {
		t.Fatalf("expected persisted ref fallback, got %q", got)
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
	if info.VersionSemverStr != "v1.2.3" {
		t.Fatalf("expected version semver selector v1.2.3, got %q", info.VersionSemverStr)
	}
	if info.VersionOrdinal == 0 {
		t.Fatalf("expected non-zero version ordinal for exact semver tag")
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
	info, err := buildRepoVersionInfo(context.Background(), repo, "github.com/example/repo/sub", strings.TrimSpace(commit), "sub/v1.2.3", "sub/v1.2.3")
	if err != nil {
		t.Fatalf("buildRepoVersionInfo: %v", err)
	}
	if info.ModuleVersion != "v1.2.3" {
		t.Fatalf("expected canonical module version v1.2.3, got %q", info.ModuleVersion)
	}
	if info.VersionSemverStr != "v1.2.3" {
		t.Fatalf("expected version semver selector v1.2.3, got %q", info.VersionSemverStr)
	}
	if info.VersionOrdinal == 0 {
		t.Fatalf("expected non-zero version ordinal for exact nested semver tag")
	}
	if info.LatestTag != "sub/v1.2.3" {
		t.Fatalf("expected latest tag sub/v1.2.3, got %q", info.LatestTag)
	}
	if info.LatestRelease != "" {
		t.Fatalf("expected nested latest release to be empty, got %q", info.LatestRelease)
	}
	if info.GitDescribe != "sub/v1.2.3" {
		t.Fatalf("expected nested git describe sub/v1.2.3, got %q", info.GitDescribe)
	}
}

// TestBuildRepoVersionInfo_RootIgnoresNestedExactTag verifies root artifacts ignore exact nested-module tags.
func TestBuildRepoVersionInfo_RootIgnoresNestedExactTag(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	commit, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "codec/v1.2.3", strings.TrimSpace(commit)); err != nil {
		t.Fatalf("git tag: %v", err)
	}
	info, err := buildRepoVersionInfo(context.Background(), repo, "github.com/example/repo", strings.TrimSpace(commit), "codec/v1.2.3", "codec/v1.2.3")
	if err != nil {
		t.Fatalf("buildRepoVersionInfo: %v", err)
	}
	if info.ModuleVersion != "0" {
		t.Fatalf("expected root artifact to ignore nested exact tag and fall back to 0, got %q", info.ModuleVersion)
	}
	if info.VersionSemverStr != "" || info.VersionOrdinal != 0 {
		t.Fatalf("expected no semver selector for ignored nested tag, got selector=%q ordinal=%d", info.VersionSemverStr, info.VersionOrdinal)
	}
	if info.LatestTag != "" {
		t.Fatalf("expected root artifact latest tag to ignore nested tag input, got %q", info.LatestTag)
	}
	if info.LatestRelease != "" {
		t.Fatalf("expected root artifact latest release to ignore nested tag input, got %q", info.LatestRelease)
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
	if info.VersionSemverStr != "" || info.VersionOrdinal != 0 {
		t.Fatalf("expected non-tag commit to skip semver interval data, got selector=%q ordinal=%d", info.VersionSemverStr, info.VersionOrdinal)
	}
}

// TestBuildRepoVersionInfo_PseudoVersionBetweenMatchingModuleTags verifies nested artifacts derive pseudo versions from matching prefixed tags only.
func TestBuildRepoVersionInfo_PseudoVersionBetweenMatchingModuleTags(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	firstCommit, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse first: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "codec/v1.2.3", strings.TrimSpace(firstCommit)); err != nil {
		t.Fatalf("git tag codec/v1.2.3: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "v9.9.9", strings.TrimSpace(firstCommit)); err != nil {
		t.Fatalf("git tag v9.9.9: %v", err)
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
	info, err := buildRepoVersionInfo(context.Background(), repo, "github.com/example/repo/codec", strings.TrimSpace(secondCommit), "codec/v1.2.3", "codec/v1.2.3")
	if err != nil {
		t.Fatalf("buildRepoVersionInfo: %v", err)
	}
	if !strings.HasPrefix(info.ModuleVersion, "v1.2.4-0.") {
		t.Fatalf("expected nested pseudo module version with v1.2.4-0 prefix, got %q", info.ModuleVersion)
	}
	if info.VersionSemverStr != "" || info.VersionOrdinal != 0 {
		t.Fatalf("expected nested non-tag commit to skip semver interval data, got selector=%q ordinal=%d", info.VersionSemverStr, info.VersionOrdinal)
	}
	if info.LatestTag != "codec/v1.2.3" {
		t.Fatalf("expected latest tag codec/v1.2.3, got %q", info.LatestTag)
	}
	if info.LatestRelease != "" {
		t.Fatalf("expected nested latest release to be empty, got %q", info.LatestRelease)
	}
	if !strings.HasPrefix(info.GitDescribe, "codec/v1.2.3-1-g") {
		t.Fatalf("expected nested git describe to use codec prefix, got %q", info.GitDescribe)
	}
}

// TestResolveSelectableLatestVersion_RootPreservesRootRelease verifies root artifacts keep unprefixed release metadata.
func TestResolveSelectableLatestVersion_RootPreservesRootRelease(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	if _, err := runGit(context.Background(), repo, "tag", "v0.1.0"); err != nil {
		t.Fatalf("git tag v0.1.0: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "codec/v9.9.9"); err != nil {
		t.Fatalf("git tag codec/v9.9.9: %v", err)
	}
	latestRelease, latestSemver, err := resolveSelectableLatestVersion(context.Background(), repo, "github.com/example/repo", "v0.1.0")
	if err != nil {
		t.Fatalf("resolveSelectableLatestVersion: %v", err)
	}
	if latestRelease != "v0.1.0" {
		t.Fatalf("expected latest release v0.1.0, got %q", latestRelease)
	}
	if latestSemver != "v0.1.0" {
		t.Fatalf("expected latest semver v0.1.0, got %q", latestSemver)
	}
}

// TestResolveSelectableLatestVersion_RootMajorVersionUsesRootReleaseTags verifies root semantic import major modules use root release tags.
func TestResolveSelectableLatestVersion_RootMajorVersionUsesRootReleaseTags(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	if _, err := runGit(context.Background(), repo, "tag", "v2.0.0"); err != nil {
		t.Fatalf("git tag v2.0.0: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "codec/v9.9.9"); err != nil {
		t.Fatalf("git tag codec/v9.9.9: %v", err)
	}
	latestRelease, latestSemver, err := resolveSelectableLatestVersion(context.Background(), repo, "github.com/example/repo/v2", "v2.0.0")
	if err != nil {
		t.Fatalf("resolveSelectableLatestVersion: %v", err)
	}
	if latestRelease != "v2.0.0" {
		t.Fatalf("expected latest release v2.0.0, got %q", latestRelease)
	}
	if latestSemver != "v2.0.0" {
		t.Fatalf("expected latest semver v2.0.0, got %q", latestSemver)
	}
}

// TestResolveSelectableLatestVersion_NestedUsesArtifactScopedTags verifies nested artifacts default to matching module tags and suppress repo-wide releases.
func TestResolveSelectableLatestVersion_NestedUsesArtifactScopedTags(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	if _, err := runGit(context.Background(), repo, "tag", "v0.1.0"); err != nil {
		t.Fatalf("git tag v0.1.0: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "codec/v0.2.0"); err != nil {
		t.Fatalf("git tag codec/v0.2.0: %v", err)
	}
	latestRelease, latestSemver, err := resolveSelectableLatestVersion(context.Background(), repo, "github.com/example/repo/codec", "v0.1.0")
	if err != nil {
		t.Fatalf("resolveSelectableLatestVersion: %v", err)
	}
	if latestRelease != "" {
		t.Fatalf("expected nested latest release to be empty, got %q", latestRelease)
	}
	if latestSemver != "codec/v0.2.0" {
		t.Fatalf("expected nested latest semver codec/v0.2.0, got %q", latestSemver)
	}
	if got := defaultArtifactRef(latestRelease, latestSemver); got != "codec/v0.2.0" {
		t.Fatalf("expected nested default ref codec/v0.2.0, got %q", got)
	}
}

// TestResolveSelectableLatestVersion_LocalNestedModuleFallback verifies nested local module roots do not fall back to repo-root tags when ArtifactID is omitted.
func TestResolveSelectableLatestVersion_LocalNestedModuleFallback(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initNestedModuleGitRepo(t)
	if _, err := runGit(context.Background(), repo, "tag", "v0.1.0"); err != nil {
		t.Fatalf("git tag v0.1.0: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "codec/v0.2.0"); err != nil {
		t.Fatalf("git tag codec/v0.2.0: %v", err)
	}
	codecRoot := filepath.Join(repo, "codec")
	latestRelease, latestSemver, err := resolveSelectableLatestVersion(context.Background(), codecRoot, resolveSelectableArtifactID(codecRoot, "", ""), "v0.1.0")
	if err != nil {
		t.Fatalf("resolveSelectableLatestVersion: %v", err)
	}
	if latestRelease != "" {
		t.Fatalf("expected nested latest release to be empty, got %q", latestRelease)
	}
	if latestSemver != "codec/v0.2.0" {
		t.Fatalf("expected codec/v0.2.0, got %q", latestSemver)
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

// TestGitExactSemverTagForRepoID_RootIgnoresNested verifies root artifacts ignore exact nested tags.
func TestGitExactSemverTagForRepoID_RootIgnoresNested(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	commit, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "codec/v1.2.3"); err != nil {
		t.Fatalf("git tag: %v", err)
	}
	tag, err := gitExactSemverTagForRepoID(context.Background(), repo, "github.com/acme/project", commit)
	if err != nil {
		t.Fatalf("gitExactSemverTagForRepoID: %v", err)
	}
	if tag != "" {
		t.Fatalf("expected empty root tag, got %q", tag)
	}
}

// TestGitExactSemverTagForRepoID_NestedUsesMatchingPrefix verifies nested artifacts only see exact tags with matching prefixes.
func TestGitExactSemverTagForRepoID_NestedUsesMatchingPrefix(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	commit, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "codec/v1.2.3"); err != nil {
		t.Fatalf("git tag codec/v1.2.3: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "x/clock/v9.9.9"); err != nil {
		t.Fatalf("git tag x/clock/v9.9.9: %v", err)
	}
	tag, err := gitExactSemverTagForRepoID(context.Background(), repo, "github.com/acme/project/codec", commit)
	if err != nil {
		t.Fatalf("gitExactSemverTagForRepoID: %v", err)
	}
	if tag != "codec/v1.2.3" {
		t.Fatalf("expected codec/v1.2.3, got %q", tag)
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

// TestGitLatestSemverTagForRepoID_NestedUsesMatchingPrefix verifies repo-aware latest tag selection ignores root and sibling module tags.
func TestGitLatestSemverTagForRepoID_NestedUsesMatchingPrefix(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	if _, err := runGit(context.Background(), repo, "tag", "v1.2.3"); err != nil {
		t.Fatalf("git tag v1.2.3: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "codec/v0.0.9"); err != nil {
		t.Fatalf("git tag codec/v0.0.9: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "codec/v0.0.10"); err != nil {
		t.Fatalf("git tag codec/v0.0.10: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "x/clock/v9.9.9"); err != nil {
		t.Fatalf("git tag x/clock/v9.9.9: %v", err)
	}
	tag, err := gitLatestSemverTagForRepoID(context.Background(), repo, "github.com/acme/project/codec")
	if err != nil {
		t.Fatalf("gitLatestSemverTagForRepoID: %v", err)
	}
	if tag != "codec/v0.0.10" {
		t.Fatalf("expected codec/v0.0.10, got %q", tag)
	}
}

// TestLatestStableSemverTagForRepoIDFromList_IgnoresPrerelease verifies stable selection skips prerelease tags.
func TestLatestStableSemverTagForRepoIDFromList_IgnoresPrerelease(t *testing.T) {
	t.Parallel()
	got := latestStableSemverTagForRepoIDFromList([]string{
		"codec/v1.3.0-rc.1",
		"codec/v1.2.3",
	}, "github.com/acme/project/codec")
	if got != "codec/v1.2.3" {
		t.Fatalf("latestStableSemverTagForRepoIDFromList() = %q, want codec/v1.2.3", got)
	}
}

// TestLatestStableSemverTagForRepoIDFromList_IgnoresSiblingAndRootTags verifies stable nested-module selection ignores unrelated tag namespaces.
func TestLatestStableSemverTagForRepoIDFromList_IgnoresSiblingAndRootTags(t *testing.T) {
	t.Parallel()
	got := latestStableSemverTagForRepoIDFromList([]string{
		"v2.0.0",
		"clock/v9.9.9",
		"x/clock/v1.2.0",
	}, "github.com/acme/project/x/clock")
	if got != "x/clock/v1.2.0" {
		t.Fatalf("latestStableSemverTagForRepoIDFromList() = %q, want x/clock/v1.2.0", got)
	}
}

// TestLatestStableSemverTagForRepoIDFromList_NoStableMatch verifies stable nested-module selection does not fall back to unrelated tags.
func TestLatestStableSemverTagForRepoIDFromList_NoStableMatch(t *testing.T) {
	t.Parallel()
	got := latestStableSemverTagForRepoIDFromList([]string{
		"v2.0.0",
		"codec/v1.3.0-rc.1",
	}, "github.com/acme/project/codec")
	if got != "" {
		t.Fatalf("latestStableSemverTagForRepoIDFromList() = %q, want empty", got)
	}
}

// TestGitDescribeForRepoID_RootIgnoresNestedTags verifies root describe output ignores nested-module tags.
func TestGitDescribeForRepoID_RootIgnoresNestedTags(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	if _, err := runGit(context.Background(), repo, "tag", "codec/v1.2.3"); err != nil {
		t.Fatalf("git tag codec/v1.2.3: %v", err)
	}
	describe, err := gitDescribeForRepoID(context.Background(), repo, "github.com/acme/project")
	if err != nil {
		t.Fatalf("gitDescribeForRepoID: %v", err)
	}
	if describe == "codec/v1.2.3" {
		t.Fatalf("expected root describe to ignore nested tag, got %q", describe)
	}
}

// TestGitDescribeForRepoID_NestedUsesMatchingPrefix verifies nested describe output stays in the matching tag namespace.
func TestGitDescribeForRepoID_NestedUsesMatchingPrefix(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	commit, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "codec/v1.2.3", strings.TrimSpace(commit)); err != nil {
		t.Fatalf("git tag codec/v1.2.3: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "x/clock/v9.9.9", strings.TrimSpace(commit)); err != nil {
		t.Fatalf("git tag x/clock/v9.9.9: %v", err)
	}
	describe, err := gitDescribeForRepoID(context.Background(), repo, "github.com/acme/project/codec")
	if err != nil {
		t.Fatalf("gitDescribeForRepoID: %v", err)
	}
	if describe != "codec/v1.2.3" {
		t.Fatalf("expected codec/v1.2.3, got %q", describe)
	}
}

// TestModuleTagPrefix_GenericNestedModule verifies generic module paths keep the correct nested prefix.
func TestModuleTagPrefix_GenericNestedModule(t *testing.T) {
	t.Parallel()
	if got := moduleTagPrefix("example.com/project/x/clock"); got != "x/clock" {
		t.Fatalf("expected x/clock, got %q", got)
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
