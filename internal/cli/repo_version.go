// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"strconv"
	"strings"
	"time"

	"golang.org/x/mod/module"
	"golang.org/x/mod/semver"
)

// RepoVersionInfo captures version metadata for an ingested repo.
type RepoVersionInfo struct {
	Commit           string // Commit is the resolved git commit hash.
	CommitTimestamp  int64  // CommitTimestamp is the git committer UNIX timestamp for the commit.
	LatestTag        string // LatestTag is the latest reachable git tag.
	LatestRelease    string // LatestRelease is the latest GitHub release tag.
	GitDescribe      string // GitDescribe is the git describe string for the commit.
	ModuleVersion    string // ModuleVersion is the Go module version for the commit (0 when no semver tags exist).
	VersionSemverStr string // VersionSemverStr is the canonical semver string used for exact display/filter round-trip.
	VersionOrdinal   int64  // VersionOrdinal is the deterministic sortable semver ordinal used for interval filtering.
}

// resolveSelectableArtifactID derives the artifact identity used for local version selection.
func resolveSelectableArtifactID(repoRoot string, repoID string, detectedArtifactID string) string {
	repoID = strings.TrimSpace(repoID)
	if repoID != "" {
		return repoID
	}
	if detectedArtifactID = strings.TrimSpace(detectedArtifactID); detectedArtifactID != "" {
		return detectedArtifactID
	}
	modulePath, err := modulePathFromGoMod(strings.TrimSpace(repoRoot))
	if err != nil {
		return ""
	}
	return strings.TrimSpace(modulePath)
}

// buildRepoVersionInfo resolves version metadata for an ingested commit.
func buildRepoVersionInfo(ctx context.Context, repoRoot string, repoID string, commit string, latestTag string, latestRelease string) (RepoVersionInfo, error) {
	commit = strings.TrimSpace(commit)
	if commit == "" {
		return RepoVersionInfo{}, fmt.Errorf("commit is empty")
	}
	exactTag, err := gitExactSemverTagForRepoID(ctx, repoRoot, repoID, commit)
	if err != nil {
		return RepoVersionInfo{}, err
	}
	latestSemver, err := gitLatestSemverTagForRepoID(ctx, repoRoot, repoID)
	if err != nil {
		return RepoVersionInfo{}, err
	}
	describe, err := gitDescribeForRepoID(ctx, repoRoot, repoID)
	if err != nil {
		return RepoVersionInfo{}, err
	}
	commitTime, err := gitCommitTime(ctx, repoRoot, commit)
	if err != nil {
		return RepoVersionInfo{}, err
	}
	moduleVersion := exactTag
	if canonical, _, ok := semverCoreFromTag(moduleVersion); ok {
		moduleVersion = canonical
	}
	if moduleVersion == "" {
		if latestSemver == "" {
			moduleVersion = "0"
		} else {
			major := modulePathMajor(repoID)
			moduleVersion = pseudoVersion(latestSemver, major, commitTime, commit)
		}
	}
	versionSemverStr, versionOrdinal := normalizeVersionSelector(exactTag)
	normalizedLatestTag := normalizeLatestTagForRepoID(repoID, latestTag, latestSemver)
	normalizedLatestRelease := normalizeLatestReleaseForRepoID(repoID, latestRelease)
	return RepoVersionInfo{
		Commit:           commit,
		CommitTimestamp:  commitTime.UTC().Unix(),
		LatestTag:        normalizedLatestTag,
		LatestRelease:    normalizedLatestRelease,
		GitDescribe:      strings.TrimSpace(describe),
		ModuleVersion:    strings.TrimSpace(moduleVersion),
		VersionSemverStr: versionSemverStr,
		VersionOrdinal:   versionOrdinal,
	}, nil
}

// resolveSelectableLatestVersion returns the latest release/tag candidates for one optional artifact identity.
func resolveSelectableLatestVersion(ctx context.Context, repoRoot string, repoID string, latestRelease string) (string, string, error) {
	repoID = strings.TrimSpace(repoID)
	if repoID == "" {
		latestSemver, err := gitLatestSemverTag(ctx, repoRoot)
		if err != nil {
			return "", "", err
		}
		return strings.TrimSpace(latestRelease), latestSemver, nil
	}
	latestSemver, err := gitLatestSemverTagForRepoID(ctx, repoRoot, repoID)
	if err != nil {
		return "", "", err
	}
	return normalizeLatestReleaseForRepoID(repoID, latestRelease), latestSemver, nil
}

// gitDescribeForRepoID returns a git describe string scoped to one artifact identity.
func gitDescribeForRepoID(ctx context.Context, repoRoot string, repoID string) (string, error) {
	prefix := moduleTagPrefix(repoID)
	args := []string{"describe", "--tags", "--dirty", "--always"}
	if prefix == "" {
		args = append(args, "--match", "v[0-9]*", "--exclude", "*/*")
	} else {
		args = append(args, "--match", prefix+"/v[0-9]*")
	}
	return runGit(ctx, repoRoot, args...)
}

// gitExactSemverTag returns a semver tag pointing at a commit, if present.
func gitExactSemverTag(ctx context.Context, repoRoot string, commit string) (string, error) {
	tag, err := runGit(ctx, repoRoot, "describe", "--tags", "--exact-match", commit)
	if err != nil {
		return "", nil
	}
	tag = strings.TrimSpace(tag)
	if tag == "" {
		return "", nil
	}
	if _, ok := parseSemverTag(tag); !ok {
		return "", nil
	}
	return tag, nil
}

// gitExactSemverTagForRepoID returns an exact semver tag for one artifact identity.
func gitExactSemverTagForRepoID(ctx context.Context, repoRoot string, repoID string, commit string) (string, error) {
	listing, err := runGit(ctx, repoRoot, "tag", "--points-at", commit)
	if err != nil {
		return "", err
	}
	return latestSemverTagForRepoIDFromList(strings.Split(listing, "\n"), repoID), nil
}

// gitLatestSemverTag returns the latest semver tag reachable from the repo.
func gitLatestSemverTag(ctx context.Context, repoRoot string) (string, error) {
	listing, err := runGit(ctx, repoRoot, "tag", "--list")
	if err != nil {
		return "", err
	}
	return latestSemverTagFromList(strings.Split(listing, "\n")), nil
}

// gitLatestSemverTagForRepoID returns the latest semver tag matching one artifact identity.
func gitLatestSemverTagForRepoID(ctx context.Context, repoRoot string, repoID string) (string, error) {
	listing, err := runGit(ctx, repoRoot, "tag", "--list")
	if err != nil {
		return "", err
	}
	return latestSemverTagForRepoIDFromList(strings.Split(listing, "\n"), repoID), nil
}

// gitLatestStableSemverTagForRepoID returns the latest stable semver tag matching one artifact identity.
func gitLatestStableSemverTagForRepoID(ctx context.Context, repoRoot string, repoID string) (string, error) {
	listing, err := runGit(ctx, repoRoot, "tag", "--list")
	if err != nil {
		return "", err
	}
	return latestStableSemverTagForRepoIDFromList(strings.Split(listing, "\n"), repoID), nil
}

// gitCommitTime returns the commit timestamp in UTC.
func gitCommitTime(ctx context.Context, repoRoot string, commit string) (time.Time, error) {
	stamp, err := runGit(ctx, repoRoot, "show", "-s", "--format=%ct", commit)
	if err != nil {
		return time.Time{}, err
	}
	stamp = strings.TrimSpace(stamp)
	if stamp == "" {
		return time.Time{}, fmt.Errorf("commit time is empty")
	}
	seconds, err := strconv.ParseInt(stamp, 10, 64)
	if err != nil {
		return time.Time{}, fmt.Errorf("parse commit time: %w", err)
	}
	return time.Unix(seconds, 0).UTC(), nil
}

// latestSemverTagFromList selects the highest semver tag from a list.
func latestSemverTagFromList(tags []string) string {
	var best semverParts
	var found bool
	var foundUnprefixed bool
	for _, raw := range tags {
		raw = strings.TrimSpace(raw)
		if raw == "" {
			continue
		}
		parsed, ok := parseSemverTag(raw)
		if !ok {
			continue
		}
		if parsed.Prefix == "" {
			if !foundUnprefixed {
				best = parsed
				found = true
				foundUnprefixed = true
				continue
			}
			if semverCompare(parsed, best) > 0 || (semverCompare(parsed, best) == 0 && parsed.Raw > best.Raw) {
				best = parsed
			}
			continue
		}
		if foundUnprefixed {
			continue
		}
		if !found || semverCompare(parsed, best) > 0 || (semverCompare(parsed, best) == 0 && parsed.Raw > best.Raw) {
			best = parsed
			found = true
		}
	}
	if !found {
		return ""
	}
	return best.Raw
}

// latestSemverTagForRepoIDFromList selects the highest semver tag matching one artifact identity.
func latestSemverTagForRepoIDFromList(tags []string, repoID string) string {
	prefix := moduleTagPrefix(repoID)
	var best semverParts
	var found bool
	for _, raw := range tags {
		raw = strings.TrimSpace(raw)
		if raw == "" {
			continue
		}
		parsed, ok := parseSemverTag(raw)
		if !ok || !tagMatchesRepoID(parsed, prefix) {
			continue
		}
		if !found || semverCompare(parsed, best) > 0 || (semverCompare(parsed, best) == 0 && parsed.Raw > best.Raw) {
			best = parsed
			found = true
		}
	}
	if !found {
		return ""
	}
	return best.Raw
}

// latestStableSemverTagForRepoIDFromList selects the highest stable semver tag matching one artifact identity.
func latestStableSemverTagForRepoIDFromList(tags []string, repoID string) string {
	prefix := moduleTagPrefix(repoID)
	var best semverParts
	var found bool
	for _, raw := range tags {
		raw = strings.TrimSpace(raw)
		if raw == "" {
			continue
		}
		parsed, ok := parseSemverTag(raw)
		if !ok || !tagMatchesRepoID(parsed, prefix) || !isStableSemverParts(parsed) {
			continue
		}
		if !found || semverCompare(parsed, best) > 0 || (semverCompare(parsed, best) == 0 && parsed.Raw > best.Raw) {
			best = parsed
			found = true
		}
	}
	if !found {
		return ""
	}
	return best.Raw
}

// moduleTagPrefix derives the nested module tag prefix from one artifact identity.
func moduleTagPrefix(repoID string) string {
	repoID = strings.TrimSpace(repoID)
	if repoID == "" {
		return ""
	}
	parts := strings.Split(repoID, "/")
	if len(parts) < 3 {
		return ""
	}
	rootSegments := 2
	if hostedVCSDomain(parts[0]) && len(parts) >= 3 {
		rootSegments = 3
	}
	if len(parts) <= rootSegments {
		return ""
	}
	suffix := append([]string(nil), parts[rootSegments:]...)
	if len(suffix) > 0 && isSemanticImportVersionSegment(suffix[len(suffix)-1]) {
		suffix = suffix[:len(suffix)-1]
	}
	if len(suffix) == 0 {
		return ""
	}
	return strings.Join(suffix, "/")
}

// hostedVCSDomain reports whether host commonly uses owner/repo roots.
func hostedVCSDomain(host string) bool {
	switch strings.TrimSpace(host) {
	case "github.com", "gitlab.com", "bitbucket.org":
		return true
	default:
		return false
	}
}

// isSemanticImportVersionSegment reports whether one path segment is a Go semantic import major suffix.
func isSemanticImportVersionSegment(segment string) bool {
	segment = strings.TrimSpace(segment)
	if len(segment) < 2 || !strings.HasPrefix(segment, "v") {
		return false
	}
	major, err := strconv.Atoi(strings.TrimPrefix(segment, "v"))
	return err == nil && major >= 2
}

// tagMatchesRepoID reports whether one parsed semver tag applies to the target artifact identity.
func tagMatchesRepoID(tag semverParts, prefix string) bool {
	prefix = strings.TrimSpace(prefix)
	if prefix == "" {
		return strings.TrimSpace(tag.Prefix) == ""
	}
	return strings.TrimSpace(tag.Prefix) == prefix
}

// normalizeLatestTagForRepoID returns the latest tag only when it matches the artifact identity.
func normalizeLatestTagForRepoID(repoID string, latestTag string, latestSemver string) string {
	latestTag = strings.TrimSpace(latestTag)
	if latestTag != "" {
		if parsed, ok := parseSemverTag(latestTag); ok && tagMatchesRepoID(parsed, moduleTagPrefix(repoID)) {
			return latestTag
		}
	}
	return strings.TrimSpace(latestSemver)
}

// normalizeLatestReleaseForRepoID returns release metadata only for root artifacts.
func normalizeLatestReleaseForRepoID(repoID string, latestRelease string) string {
	if strings.TrimSpace(moduleTagPrefix(repoID)) != "" {
		return ""
	}
	latestRelease = strings.TrimSpace(latestRelease)
	if latestRelease == "" {
		return ""
	}
	parsed, ok := parseSemverTag(latestRelease)
	if !ok || !tagMatchesRepoID(parsed, moduleTagPrefix(repoID)) {
		return ""
	}
	return latestRelease
}

// modulePathMajor infers the module major version for pseudo versions.
func modulePathMajor(repoID string) string {
	repoID = strings.TrimSpace(repoID)
	if repoID == "" {
		return "v0"
	}
	parts := strings.Split(repoID, "/")
	last := parts[len(parts)-1]
	if strings.HasPrefix(last, "v") {
		if _, err := strconv.Atoi(strings.TrimPrefix(last, "v")); err == nil {
			return last
		}
	}
	return "v0"
}

// pseudoVersion builds a Go pseudo-version string for a commit.
func pseudoVersion(baseTag string, major string, commitTime time.Time, commit string) string {
	major = strings.TrimSpace(major)
	if major == "" {
		major = "v0"
	}
	stamp := commitTime.UTC().Format("20060102150405")
	hash := shortHash(commit)
	parsed, ok := parseSemverTag(baseTag)
	if !ok {
		return fmt.Sprintf("%s.0.0-%s-%s", major, stamp, hash)
	}
	if parsed.Pre != "" {
		return fmt.Sprintf("v%d.%d.%d-%s.0.%s-%s", parsed.Major, parsed.Minor, parsed.Patch, parsed.Pre, stamp, hash)
	}
	return fmt.Sprintf("v%d.%d.%d-0.%s-%s", parsed.Major, parsed.Minor, parsed.Patch+1, stamp, hash)
}

// semverParts holds parsed semver components.
type semverParts struct {
	Raw    string // Raw is the original tag string.
	Prefix string // Prefix is the optional module tag path (for example, "subdir").
	Major  int    // Major is the semver major.
	Minor  int    // Minor is the semver minor.
	Patch  int    // Patch is the semver patch.
	Pre    string // Pre holds the prerelease segment without leading '-'.
}

// parseSemverTag parses vMAJOR.MINOR.PATCH tags with optional module prefixes/prereleases.
func parseSemverTag(tag string) (semverParts, bool) {
	rawTag := strings.TrimSpace(tag)
	coreTag, prefix, ok := semverCoreFromTag(rawTag)
	if !ok {
		return semverParts{}, false
	}
	core := strings.TrimPrefix(coreTag, "v")
	core = strings.SplitN(core, "+", 2)[0]
	pre := ""
	if idx := strings.Index(core, "-"); idx >= 0 {
		pre = strings.TrimPrefix(core[idx:], "-")
		core = core[:idx]
	}
	parts := strings.Split(core, ".")
	if len(parts) != 3 {
		return semverParts{}, false
	}
	major, err := strconv.Atoi(parts[0])
	if err != nil {
		return semverParts{}, false
	}
	minor, err := strconv.Atoi(parts[1])
	if err != nil {
		return semverParts{}, false
	}
	patch, err := strconv.Atoi(parts[2])
	if err != nil {
		return semverParts{}, false
	}
	return semverParts{Raw: rawTag, Prefix: prefix, Major: major, Minor: minor, Patch: patch, Pre: pre}, true
}

// semverCoreFromTag returns the semver-looking segment and optional prefix from a tag.
func semverCoreFromTag(tag string) (core string, prefix string, ok bool) {
	tag = strings.TrimSpace(tag)
	if tag == "" {
		return "", "", false
	}
	if idx := strings.LastIndex(tag, "/"); idx >= 0 {
		prefix = strings.TrimSpace(tag[:idx])
		if !isValidTagPrefix(prefix) {
			return "", "", false
		}
		tag = strings.TrimSpace(tag[idx+1:])
	}
	if !strings.HasPrefix(tag, "v") {
		return "", "", false
	}
	return tag, prefix, true
}

// isValidTagPrefix reports whether a module prefix contains non-empty path segments.
func isValidTagPrefix(prefix string) bool {
	prefix = strings.TrimSpace(prefix)
	if prefix == "" || strings.HasPrefix(prefix, "/") || strings.HasSuffix(prefix, "/") {
		return false
	}
	for _, segment := range strings.Split(prefix, "/") {
		if strings.TrimSpace(segment) == "" {
			return false
		}
	}
	return true
}

// semverCompare compares two semver parts, returning 1 if a>b, -1 if a<b.
func semverCompare(a semverParts, b semverParts) int {
	left := canonicalSemverFromParts(a)
	right := canonicalSemverFromParts(b)
	if left != "" && right != "" {
		return semver.Compare(left, right)
	}
	if a.Major != b.Major {
		return compareInts(a.Major, b.Major)
	}
	if a.Minor != b.Minor {
		return compareInts(a.Minor, b.Minor)
	}
	if a.Patch != b.Patch {
		return compareInts(a.Patch, b.Patch)
	}
	return compareStrings(a.Pre, b.Pre)
}

// isStableSemverParts reports whether parsed semver parts describe a stable tag.
func isStableSemverParts(tag semverParts) bool {
	return strings.TrimSpace(tag.Pre) == ""
}

// compareInts compares integers, returning 1 if a>b, -1 if a<b.
func compareInts(a int, b int) int {
	switch {
	case a > b:
		return 1
	case a < b:
		return -1
	default:
		return 0
	}
}

// compareStrings compares strings, returning 1 if a>b, -1 if a<b.
func compareStrings(a string, b string) int {
	switch {
	case a > b:
		return 1
	case a < b:
		return -1
	default:
		return 0
	}
}

// shortHash returns the first 12 characters of a hash.
func shortHash(hash string) string {
	hash = strings.TrimSpace(hash)
	if len(hash) <= 12 {
		return hash
	}
	return hash[:12]
}

const (
	versionOrdinalMajorBits = 10
	versionOrdinalMinorBits = 10
	versionOrdinalPatchBits = 10
	versionOrdinalStageBits = 4
	versionOrdinalPreBits   = 8
	versionStageUnknown     = 1
	versionStageDev         = 2
	versionStageAlpha       = 4
	versionStageBeta        = 7
	versionStageRC          = 10
	versionStageStable      = 15
)

// normalizeVersionSelector returns one canonical semver selector string plus its sortable ordinal.
func normalizeVersionSelector(moduleVersion string) (string, int64) {
	moduleVersion = strings.TrimSpace(moduleVersion)
	if moduleVersion == "" || moduleVersion == "0" {
		return "", 0
	}
	if module.IsPseudoVersion(moduleVersion) {
		return moduleVersion, 0
	}
	canonical := moduleVersion
	if coreValue, _, ok := semverCoreFromTag(moduleVersion); ok {
		canonical = coreValue
	}
	if module.IsPseudoVersion(canonical) {
		return canonical, 0
	}
	ordinal, ok := semverOrdinal(canonical)
	if !ok {
		return canonical, 0
	}
	return canonical, ordinal
}

// semverOrdinal converts one canonical semver-ish selector into a sortable integer.
func semverOrdinal(version string) (int64, bool) {
	parsed, ok := parseSemverTag(version)
	if !ok {
		return 0, false
	}
	stage, preNum := semverStageOrdinal(parsed.Pre)
	maxMajor := int64((1 << versionOrdinalMajorBits) - 1)
	maxMinor := int64((1 << versionOrdinalMinorBits) - 1)
	maxPatch := int64((1 << versionOrdinalPatchBits) - 1)
	if int64(parsed.Major) > maxMajor || int64(parsed.Minor) > maxMinor || int64(parsed.Patch) > maxPatch {
		return 0, false
	}
	value := int64(parsed.Major)
	value = (value << versionOrdinalMinorBits) | int64(parsed.Minor)
	value = (value << versionOrdinalPatchBits) | int64(parsed.Patch)
	value = (value << versionOrdinalStageBits) | stage
	value = (value << versionOrdinalPreBits) | preNum
	return value, true
}

// semverStageOrdinal normalizes supported prerelease families into sortable ordinal parts.
func semverStageOrdinal(pre string) (int64, int64) {
	pre = strings.TrimSpace(pre)
	if pre == "" {
		return versionStageStable, 0
	}
	stageName, stageNumber, ok := parseKnownPrerelease(pre)
	if ok {
		switch stageName {
		case "dev":
			return versionStageDev, stageNumber
		case "alpha":
			return versionStageAlpha, stageNumber
		case "beta":
			return versionStageBeta, stageNumber
		case "rc":
			return versionStageRC, stageNumber
		}
	}
	return versionStageUnknown, 0
}

// canonicalSemverFromParts rebuilds one semver string in canonical compareable form.
func canonicalSemverFromParts(parts semverParts) string {
	if parts.Major < 0 || parts.Minor < 0 || parts.Patch < 0 {
		return ""
	}
	value := fmt.Sprintf("v%d.%d.%d", parts.Major, parts.Minor, parts.Patch)
	if strings.TrimSpace(parts.Pre) != "" {
		value += "-" + strings.TrimSpace(parts.Pre)
	}
	if !semver.IsValid(value) {
		return ""
	}
	return semver.Canonical(value)
}

// parseKnownPrerelease parses normalized prerelease families supported by the semver ordinal encoding.
func parseKnownPrerelease(pre string) (string, int64, bool) {
	pre = strings.TrimSpace(pre)
	if pre == "" {
		return "", 0, false
	}
	parts := strings.Split(pre, ".")
	if len(parts) == 0 {
		return "", 0, false
	}
	name := strings.ToLower(strings.TrimSpace(parts[0]))
	number := int64(0)
	if len(parts) > 1 {
		if parsed, err := strconv.ParseInt(strings.TrimSpace(parts[1]), 10, 64); err == nil && parsed > 0 {
			number = parsed
		}
	}
	switch name {
	case "dev", "alpha", "beta", "rc":
		return name, number, true
	default:
		return "", 0, false
	}
}
