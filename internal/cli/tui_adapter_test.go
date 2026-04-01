// Package cli wires CLI commands to application services.
package cli

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/adapters/observability/logger"
	"github.com/evanmschultz/hylla/internal/cli/tui"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/mark3labs/mcp-go/mcp"
)

// TestIsDgraphContainerRunning verifies status string detection.
func TestIsDgraphContainerRunning(t *testing.T) {
	if !isDgraphContainerRunning("Up 2 minutes") {
		t.Fatalf("expected running for Up status")
	}
	if isDgraphContainerRunning("Exited (0) 2 minutes ago") {
		t.Fatalf("expected not running for exited status")
	}
	if isDgraphContainerRunning("") {
		t.Fatalf("expected not running for empty status")
	}
}

// TestIsValidDgraphAddr verifies Dgraph address validation.
func TestIsValidDgraphAddr(t *testing.T) {
	cases := []struct {
		addr string
		want bool
	}{
		{addr: "localhost:9080", want: true},
		{addr: "dgraph://localhost:9080", want: true},
		{addr: "https://api.hylla.ai", want: false},
		{addr: "localhost", want: false},
		{addr: "", want: false},
	}
	for _, tc := range cases {
		if got := isValidDgraphAddr(tc.addr); got != tc.want {
			t.Fatalf("isValidDgraphAddr(%q) = %v, want %v", tc.addr, got, tc.want)
		}
	}
}

// TestTUIDgraphGraphOptions_RunningContainers verifies graph options use running Docker instances.
func TestTUIDgraphGraphOptions_RunningContainers(t *testing.T) {
	original := listDgraphContainersFn
	listDgraphContainersFn = func(_ context.Context) ([]dgraphContainerStatus, error) {
		return []dgraphContainerStatus{
			{
				Name:   "hylla-dgraph",
				Status: "Up 2 minutes",
				Ports:  "0.0.0.0:8080->8080/tcp, 0.0.0.0:9080->9080/tcp",
			},
			{
				Name:   "hylla-dgraph-alt",
				Status: "Up 1 minute",
				Ports:  "0.0.0.0:8180->8080/tcp, 0.0.0.0:9180->9080/tcp",
			},
			{
				Name:   "hylla-dgraph-off",
				Status: "Exited (0) 1 minute ago",
				Ports:  "0.0.0.0:8280->8080/tcp, 0.0.0.0:9280->9080/tcp",
			},
		}, nil
	}
	t.Cleanup(func() { listDgraphContainersFn = original })

	config := core.Config{
		Dgraph: core.DgraphConfig{Addr: "localhost:9080"},
		Graphs: core.GraphRegistry{
			"local": {Backend: "dgraph", Addr: "localhost:9080"},
			"alt":   {Backend: "dgraph", Addr: "localhost:9180"},
			"remote": {
				Backend: "hylla",
				BaseURL: "https://example.test",
			},
		},
	}
	service := newTUIService(&Runner{config: config})
	options, err := service.DgraphGraphOptions(context.Background())
	if err != nil {
		t.Fatalf("DgraphGraphOptions: %v", err)
	}
	if len(options) != 2 {
		t.Fatalf("options length = %d, want 2", len(options))
	}
	gotAddrs := map[string]struct{}{}
	gotNames := map[string]struct{}{}
	for _, option := range options {
		gotAddrs[option.Addr] = struct{}{}
		gotNames[option.Name] = struct{}{}
	}
	if _, ok := gotAddrs["localhost:9080"]; !ok {
		t.Fatalf("expected graph option for localhost:9080")
	}
	if _, ok := gotAddrs["localhost:9180"]; !ok {
		t.Fatalf("expected graph option for localhost:9180")
	}
	if _, ok := gotNames["local"]; !ok {
		t.Fatalf("expected canonical graph option name local")
	}
	if _, ok := gotNames["alt"]; !ok {
		t.Fatalf("expected canonical graph option name alt")
	}
	if len(service.session.graphAddrOverrides) != 2 {
		t.Fatalf("graph overrides = %d, want 2", len(service.session.graphAddrOverrides))
	}
}

// TestTUIDgraphGraphOptions_CanonicalizeContainerAlias verifies container-name aliases resolve to stable graph refs.
func TestTUIDgraphGraphOptions_CanonicalizeContainerAlias(t *testing.T) {
	original := listDgraphContainersFn
	listDgraphContainersFn = func(_ context.Context) ([]dgraphContainerStatus, error) {
		return []dgraphContainerStatus{
			{
				Name:   "hylla-dgraph",
				Status: "Up 2 minutes",
				Ports:  "0.0.0.0:8080->8080/tcp, 0.0.0.0:9080->9080/tcp",
			},
		}, nil
	}
	t.Cleanup(func() { listDgraphContainersFn = original })

	config := core.Config{
		Dgraph: core.DgraphConfig{Addr: "localhost:9080"},
		Graphs: core.GraphRegistry{
			"local":        {Backend: "dgraph", Addr: "localhost:9080"},
			"hylla-dgraph": {Backend: "dgraph", Addr: "localhost:9080"},
		},
	}
	service := newTUIService(&Runner{config: config})
	options, err := service.DgraphGraphOptions(context.Background())
	if err != nil {
		t.Fatalf("DgraphGraphOptions: %v", err)
	}
	if len(options) != 1 {
		t.Fatalf("options length = %d, want 1", len(options))
	}
	if got := options[0].Name; got != "local" {
		t.Fatalf("option name = %q, want %q", got, "local")
	}
	if got := service.session.graphAddrOverrides["local"]; got != "localhost:9080" {
		t.Fatalf("local override = %q, want %q", got, "localhost:9080")
	}
	if _, ok := service.session.graphAddrOverrides["hylla-dgraph"]; ok {
		t.Fatalf("unexpected hylla-dgraph override alias persisted")
	}
}

// TestTUIDgraphGraphOptions_IgnoreUnconfiguredContainers verifies strict address mapping ignores unrelated containers.
func TestTUIDgraphGraphOptions_IgnoreUnconfiguredContainers(t *testing.T) {
	original := listDgraphContainersFn
	listDgraphContainersFn = func(_ context.Context) ([]dgraphContainerStatus, error) {
		return []dgraphContainerStatus{
			{
				Name:   "hylla-dgraph",
				Status: "Up 9 hours",
				Ports:  "0.0.0.0:8080->8080/tcp, 0.0.0.0:9080->9080/tcp",
			},
			{
				Name:   "hylla-vhs-123",
				Status: "Up 1 minute",
				Ports:  "0.0.0.0:18080->8080/tcp, 0.0.0.0:19080->9080/tcp",
			},
		}, nil
	}
	t.Cleanup(func() { listDgraphContainersFn = original })

	config := core.Config{
		Dgraph: core.DgraphConfig{Addr: "localhost:19080"},
		Graphs: core.GraphRegistry{
			"local": {Backend: "dgraph", Addr: "localhost:19080"},
		},
	}
	service := newTUIService(&Runner{config: config})
	options, err := service.DgraphGraphOptions(context.Background())
	if err != nil {
		t.Fatalf("DgraphGraphOptions: %v", err)
	}
	if len(options) != 1 {
		t.Fatalf("options length = %d, want 1", len(options))
	}
	if got := options[0].Name; got != "local" {
		t.Fatalf("option name = %q, want %q", got, "local")
	}
	if got := options[0].Addr; got != "localhost:19080" {
		t.Fatalf("option addr = %q, want %q", got, "localhost:19080")
	}
	if _, ok := service.session.graphAddrOverrides["hylla-dgraph"]; ok {
		t.Fatalf("unexpected unrelated container override")
	}
}

// TestTUIService_Config verifies config passthrough from the runner.
func TestTUIService_Config(t *testing.T) {
	config := core.Config{CLI: core.CLIConfig{LogLevel: "info"}}
	service := newTUIService(&Runner{config: config})
	if got := service.Config().CLI.LogLevel; got != "info" {
		t.Fatalf("log level = %q, want %q", got, "info")
	}
}

// TestTUIService_Config_Uninitialized verifies empty config for nil services.
func TestTUIService_Config_Uninitialized(t *testing.T) {
	var service *tuiService
	config := service.Config()
	if config.Dgraph.Addr != "" {
		t.Fatalf("expected empty dgraph addr, got %q", config.Dgraph.Addr)
	}
}

// TestOwnerRepoFromRepoID verifies artifact_id normalization into owner/repo shorthand.
func TestOwnerRepoFromRepoID(t *testing.T) {
	input, ok := ownerRepoFromRepoID("github.com/acme/project")
	if !ok {
		t.Fatalf("expected github repo id to parse")
	}
	if input != "acme/project" {
		t.Fatalf("ownerRepoFromRepoID = %q, want %q", input, "acme/project")
	}
	branchInput, ok := ownerRepoFromRepoID("github.com/acme/project@release/v1")
	if !ok {
		t.Fatalf("expected github repo id with branch suffix to parse")
	}
	if branchInput != "acme/project" {
		t.Fatalf("ownerRepoFromRepoID with branch = %q, want %q", branchInput, "acme/project")
	}
	if _, ok := ownerRepoFromRepoID("gitlab.com/acme/project"); ok {
		t.Fatalf("expected non-github repo id to be skipped")
	}
}

// TestTUIService_KnownGitHubRepoInputs verifies known repo suggestions are deduped and normalized.
func TestTUIService_KnownGitHubRepoInputs(t *testing.T) {
	storage := &stubStorage{
		queryResponse: []byte(`{"data":{
			"indexes":[{"artifact_id":"github.com/acme/project","default_branch":"main"},{"artifact_id":"github.com/zed/tooling","default_branch":"main"}],
			"metadata":[{"artifact_id":"github.com/acme/project","branch":"release/v1"},{"artifact_id":"gitlab.com/acme/project","branch":"main"}]
		}}`),
	}
	service := newTUIService(&Runner{storage: storage})
	options, err := service.KnownGitHubRepoInputs(context.Background())
	if err != nil {
		t.Fatalf("KnownGitHubRepoInputs: %v", err)
	}
	if len(options) != 3 {
		t.Fatalf("options len = %d, want 3", len(options))
	}
	if options[0].Input != "acme/project" {
		t.Fatalf("option[0] input = %q, want acme/project", options[0].Input)
	}
	if options[1].Input != "gitlab.com/acme/project" {
		t.Fatalf("option[1] input = %q, want gitlab.com/acme/project", options[1].Input)
	}
	if options[2].Input != "zed/tooling" {
		t.Fatalf("option[2] input = %q, want zed/tooling", options[2].Input)
	}
	if !strings.Contains(options[1].Display, "non-GitHub artifact_id") {
		t.Fatalf("expected non-github display marker, got %q", options[1].Display)
	}
}

// TestTUIService_KnownGitHubRepoInputs_FallbackHasRepoID verifies has(artifact_id) fallback expands sparse type query results.
func TestTUIService_KnownGitHubRepoInputs_FallbackHasRepoID(t *testing.T) {
	storage := &stubStorage{
		queryResponses: [][]byte{
			[]byte(`{"data":{"indexes":[{"artifact_id":"github.com/acme/project","default_branch":"main"}],"metadata":[]}}`),
			[]byte(`{"data":{"refs":[{"artifact_id":"github.com/acme/project","branch":"main"},{"artifact_id":"github.com/zed/tooling","branch":"release/v2"},{"artifact_id":"gitlab.com/alt/repo","branch":"main"}]}}`),
		},
	}
	service := newTUIService(&Runner{storage: storage})
	options, err := service.KnownGitHubRepoInputs(context.Background())
	if err != nil {
		t.Fatalf("KnownGitHubRepoInputs: %v", err)
	}
	if len(options) < 3 {
		t.Fatalf("options len = %d, want at least 3", len(options))
	}
	foundGitHub := false
	foundNonGitHub := false
	for _, option := range options {
		switch option.Input {
		case "zed/tooling":
			foundGitHub = true
		case "gitlab.com/alt/repo":
			foundNonGitHub = true
		}
	}
	if !foundGitHub {
		t.Fatalf("expected fallback to include zed/tooling, got %#v", options)
	}
	if !foundNonGitHub {
		t.Fatalf("expected fallback to include non-github artifact_id row, got %#v", options)
	}
}

// TestTUIService_RepoDeleteOptions verifies repo delete rows include all repo IDs with branch counts.
func TestTUIService_RepoDeleteOptions(t *testing.T) {
	storage := &stubStorage{
		queryResponse: []byte(`{"data":{
			"indexes":[
				{"artifact_id":"github.com/acme/project","default_branch":"main","index_json":"{\"ArtifactID\":\"github.com/acme/project\",\"DefaultBranch\":\"main\",\"Branches\":[{\"ArtifactRef\":{\"ArtifactID\":\"github.com/acme/project\",\"Branch\":\"main\"}},{\"ArtifactRef\":{\"ArtifactID\":\"github.com/acme/project\",\"Branch\":\"release/v1\"}}]}"},
				{"artifact_id":"charm.land/fang/v2","default_branch":"main","index_json":"{\"ArtifactID\":\"charm.land/fang/v2\",\"DefaultBranch\":\"main\",\"Branches\":[{\"ArtifactRef\":{\"ArtifactID\":\"charm.land/fang/v2\",\"Branch\":\"main\"}}]}"}
			],
			"metadata":[
				{"artifact_id":"github.com/acme/project","branch":"release/v1"},
				{"artifact_id":"gitlab.com/acme/project","branch":"main"}
			]
		}}`),
	}
	service := newTUIService(&Runner{storage: storage})
	options, err := service.RepoDeleteOptions(context.Background())
	if err != nil {
		t.Fatalf("RepoDeleteOptions: %v", err)
	}
	if len(options) != 3 {
		t.Fatalf("options len = %d, want 3", len(options))
	}
	optionsByRepoID := make(map[string]tui.RepoDeleteOption, len(options))
	for _, option := range options {
		optionsByRepoID[option.ArtifactID] = option
	}
	githubOption, ok := optionsByRepoID["github.com/acme/project"]
	if !ok || githubOption.BranchCount != 2 {
		t.Fatalf("github option = %#v, want github.com/acme/project with 2 branches", githubOption)
	}
	if githubOption.Display != "acme/project" || githubOption.DefaultBranch != "main" {
		t.Fatalf("github option display/default = %#v, want acme/project main", githubOption)
	}
	gitlabOption, ok := optionsByRepoID["gitlab.com/acme/project"]
	if !ok || gitlabOption.BranchCount != 1 {
		t.Fatalf("gitlab option = %#v, want gitlab.com/acme/project with 1 branch", gitlabOption)
	}
	if gitlabOption.Display != "gitlab.com/acme/project" {
		t.Fatalf("gitlab option display = %q, want gitlab.com/acme/project", gitlabOption.Display)
	}
	fangOption, ok := optionsByRepoID["charm.land/fang/v2"]
	if !ok {
		t.Fatalf("expected charm.land/fang/v2 option in %#v", options)
	}
	if fangOption.DefaultBranch != "main" {
		t.Fatalf("fang option default branch = %q, want main", fangOption.DefaultBranch)
	}
}

// TestTUIService_RepoDeleteOptions_CountsLegacyLineages verifies mixed repos count legacy unscoped lineages in picker metadata.
func TestTUIService_RepoDeleteOptions_CountsLegacyLineages(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponse: []byte(`{"data":{
			"indexes":[
				{"artifact_id":"github.com/charmbracelet/x","default_branch":"main","index_json":"{\"ArtifactID\":\"github.com/charmbracelet/x\",\"DefaultBranch\":\"main\",\"Branches\":[{\"ArtifactRef\":{\"ArtifactID\":\"github.com/charmbracelet/x\",\"Branch\":\"main\"}},{\"ArtifactRef\":{\"ArtifactID\":\"github.com/charmbracelet/x\",\"Branch\":\"\"}}]}"}
			],
			"metadata":[]
		}}`),
	}
	service := newTUIService(&Runner{storage: storage})
	options, err := service.RepoDeleteOptions(context.Background())
	if err != nil {
		t.Fatalf("RepoDeleteOptions mixed legacy: %v", err)
	}
	if len(options) != 1 {
		t.Fatalf("options len = %d, want 1", len(options))
	}
	if options[0].BranchCount != 2 {
		t.Fatalf("BranchCount = %d, want 2", options[0].BranchCount)
	}
}

// TestTUIService_RepoDeleteOptions_FallbackHasRepoID verifies sparse repo rows still appear in the delete picker.
func TestTUIService_RepoDeleteOptions_FallbackHasRepoID(t *testing.T) {
	storage := &stubStorage{
		queryResponses: [][]byte{
			[]byte(`{"data":{"indexes":[{"artifact_id":"github.com/acme/project","default_branch":"main","index_json":"{\"ArtifactID\":\"github.com/acme/project\",\"DefaultBranch\":\"main\",\"Branches\":[{\"ArtifactRef\":{\"ArtifactID\":\"github.com/acme/project\",\"Branch\":\"main\"}}]}"}],"metadata":[]}}`),
			[]byte(`{"data":{"refs":[{"artifact_id":"github.com/acme/project","branch":"main","default_branch":"main"},{"artifact_id":"gitlab.com/acme/project","branch":"main","default_branch":"main"}]}}`),
		},
	}
	service := newTUIService(&Runner{storage: storage})
	options, err := service.RepoDeleteOptions(context.Background())
	if err != nil {
		t.Fatalf("RepoDeleteOptions fallback: %v", err)
	}
	if len(options) != 2 {
		t.Fatalf("options len = %d, want 2", len(options))
	}
	foundGitLab := false
	for _, option := range options {
		if option.ArtifactID == "gitlab.com/acme/project" {
			foundGitLab = true
			break
		}
	}
	if !foundGitLab {
		t.Fatalf("expected fallback option for gitlab.com/acme/project in %#v", options)
	}
}

// TestTUIService_RepoDeleteOptions_FallbackStillRunsWithMultipleIndexedRepos verifies sparse repos are not masked once more than one indexed repo exists.
func TestTUIService_RepoDeleteOptions_FallbackStillRunsWithMultipleIndexedRepos(t *testing.T) {
	storage := &stubStorage{
		queryResponses: [][]byte{
			[]byte(`{"data":{
				"indexes":[
					{"artifact_id":"github.com/acme/project","default_branch":"main","index_json":"{\"ArtifactID\":\"github.com/acme/project\",\"DefaultBranch\":\"main\",\"Branches\":[{\"ArtifactRef\":{\"ArtifactID\":\"github.com/acme/project\",\"Branch\":\"main\"}}]}"},
					{"artifact_id":"charm.land/fang/v2","default_branch":"main","index_json":"{\"ArtifactID\":\"charm.land/fang/v2\",\"DefaultBranch\":\"main\",\"Branches\":[{\"ArtifactRef\":{\"ArtifactID\":\"charm.land/fang/v2\",\"Branch\":\"main\"}}]}"}
				],
				"metadata":[]
			}}`),
			[]byte(`{"data":{"refs":[
				{"artifact_id":"github.com/acme/project","branch":"main","default_branch":"main"},
				{"artifact_id":"charm.land/fang/v2","branch":"main","default_branch":"main"},
				{"artifact_id":"gitlab.com/acme/project","branch":"main","default_branch":"main"}
			]}}`),
		},
	}
	service := newTUIService(&Runner{storage: storage})
	options, err := service.RepoDeleteOptions(context.Background())
	if err != nil {
		t.Fatalf("RepoDeleteOptions fallback with multiple indexed repos: %v", err)
	}
	if len(options) != 3 {
		t.Fatalf("options len = %d, want 3", len(options))
	}
	foundGitLab := false
	for _, option := range options {
		if option.ArtifactID == "gitlab.com/acme/project" {
			foundGitLab = true
			break
		}
	}
	if !foundGitLab {
		t.Fatalf("expected sparse gitlab.com/acme/project option in %#v", options)
	}
}

// TestTUIService_RepoDeletePreview verifies branch preview merges index and metadata branches.
func TestTUIService_RepoDeletePreview(t *testing.T) {
	storage := &stubStorage{
		loadRepoIndexByRepoID: map[string]stubRepoIndexRecord{
			"github.com/acme/project": {
				ok: true,
				index: core.ArtifactIndex{
					ArtifactID:    "github.com/acme/project",
					DefaultBranch: "main",
					Branches: []core.ArtifactIndexBranch{
						{ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"}, CurrentSnapshot: 7, LastProcessedCommit: "abc1234"},
					},
				},
			},
		},
		queryResponse: []byte(`{"data":{"metadata":[
			{"artifact_id":"github.com/acme/project","branch":"main"},
			{"artifact_id":"github.com/acme/project","branch":"release/v1"}
		]}}`),
	}
	service := newTUIService(&Runner{storage: storage})
	preview, err := service.RepoDeletePreview(context.Background(), "github.com/acme/project")
	if err != nil {
		t.Fatalf("RepoDeletePreview: %v", err)
	}
	if !preview.HasRepoIndex {
		t.Fatalf("expected repo index to be present")
	}
	if preview.DefaultBranch != "main" {
		t.Fatalf("DefaultBranch = %q, want main", preview.DefaultBranch)
	}
	if len(preview.Branches) != 2 {
		t.Fatalf("Branches len = %d, want 2", len(preview.Branches))
	}
	if preview.Branches[0].Name != "main" || preview.Branches[0].CurrentSnapshot != 7 {
		t.Fatalf("Branches[0] = %#v, want main snapshot 7", preview.Branches[0])
	}
	if preview.Branches[1].Name != "release/v1" {
		t.Fatalf("Branches[1] = %#v, want release/v1", preview.Branches[1])
	}
	if preview.Branches[0].Display != "main" {
		t.Fatalf("Branches[0] display = %q, want main", preview.Branches[0].Display)
	}
}

// TestTUIService_RepoDeletePreview_MetadataOnly verifies metadata-only repos still produce a delete preview.
func TestTUIService_RepoDeletePreview_MetadataOnly(t *testing.T) {
	storage := &stubStorage{
		queryResponse: []byte(`{"data":{"metadata":[
			{"artifact_id":"github.com/acme/project","branch":"feature/a"},
			{"artifact_id":"github.com/acme/project","branch":"main"}
		]}}`),
	}
	service := newTUIService(&Runner{storage: storage})
	preview, err := service.RepoDeletePreview(context.Background(), "github.com/acme/project")
	if err != nil {
		t.Fatalf("RepoDeletePreview metadata-only: %v", err)
	}
	if preview.HasRepoIndex {
		t.Fatalf("expected metadata-only preview without repo index")
	}
	if preview.DefaultBranch != "" {
		t.Fatalf("DefaultBranch = %q, want empty", preview.DefaultBranch)
	}
	if len(preview.Branches) != 2 {
		t.Fatalf("Branches len = %d, want 2", len(preview.Branches))
	}
	if preview.Branches[0].Name != "feature/a" {
		t.Fatalf("Branches[0] = %#v, want feature/a", preview.Branches[0])
	}
	if preview.Branches[1].Name != "main" {
		t.Fatalf("Branches[1] = %#v, want main", preview.Branches[1])
	}
}

// TestTUIService_RepoDeletePreview_LegacyUnscoped verifies empty-branch legacy metadata is exposed as a removable lineage.
func TestTUIService_RepoDeletePreview_LegacyUnscoped(t *testing.T) {
	storage := &stubStorage{
		queryResponse: []byte(`{"data":{"metadata":[
			{"artifact_id":"github.com/charmbracelet/x","branch":""}
		]}}`),
	}
	service := newTUIService(&Runner{storage: storage})
	preview, err := service.RepoDeletePreview(context.Background(), "github.com/charmbracelet/x")
	if err != nil {
		t.Fatalf("RepoDeletePreview legacy: %v", err)
	}
	if len(preview.Branches) != 1 {
		t.Fatalf("Branches len = %d, want 1", len(preview.Branches))
	}
	if preview.LegacyUnscopedCount != 1 {
		t.Fatalf("LegacyUnscopedCount = %d, want 1", preview.LegacyUnscopedCount)
	}
	if !preview.Branches[0].LegacyUnscoped {
		t.Fatalf("expected legacy unscoped branch, got %#v", preview.Branches[0])
	}
	if preview.Branches[0].Display != "(legacy unscoped artifact_ref)" {
		t.Fatalf("Display = %q, want legacy label", preview.Branches[0].Display)
	}
}

// TestTUIService_RepoDeletePreview_FallbackRefs verifies preview can still load sparse repos discovered through repo-id fallback rows.
func TestTUIService_RepoDeletePreview_FallbackRefs(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponses: [][]byte{
			[]byte(`{"data":{"metadata":[]}}`),
			[]byte(`{"data":{"refs":[{"artifact_id":"github.com/charmbracelet/x","branch":"","default_branch":"main"}]}}`),
		},
	}
	service := newTUIService(&Runner{storage: storage})
	preview, err := service.RepoDeletePreview(context.Background(), "github.com/charmbracelet/x")
	if err != nil {
		t.Fatalf("RepoDeletePreview fallback refs: %v", err)
	}
	if preview.DefaultBranch != "main" {
		t.Fatalf("DefaultBranch = %q, want main", preview.DefaultBranch)
	}
	if len(preview.Branches) != 1 || !preview.Branches[0].LegacyUnscoped {
		t.Fatalf("Branches = %#v, want one legacy unscoped lineage", preview.Branches)
	}
}

// TestTUIService_DeleteRepo verifies repo deletion removes each branch then the repo index.
func TestTUIService_DeleteRepo(t *testing.T) {
	storage := &stubStorage{
		loadRepoIndexByRepoID: map[string]stubRepoIndexRecord{
			"github.com/acme/project": {
				ok: true,
				index: core.ArtifactIndex{
					ArtifactID:    "github.com/acme/project",
					DefaultBranch: "main",
					Branches: []core.ArtifactIndexBranch{
						{ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"}},
						{ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "release/v1"}},
					},
				},
			},
		},
		queryResponse: []byte(`{"data":{"metadata":[
			{"artifact_id":"github.com/acme/project","branch":"main"},
			{"artifact_id":"github.com/acme/project","branch":"release/v1"}
		]}}`),
	}
	service := newTUIService(&Runner{
		storage: storage,
		logger:  &stubLogger{},
		config:  core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}},
	})
	if err := service.DeleteRepo(context.Background(), "github.com/acme/project"); err != nil {
		t.Fatalf("DeleteRepo: %v", err)
	}
	if len(storage.deleteBranchCalls) != 2 {
		t.Fatalf("deleteBranchCalls len = %d, want 2", len(storage.deleteBranchCalls))
	}
	if storage.deleteBranchCalls[0].String() != "github.com/acme/project@main" {
		t.Fatalf("deleteBranchCalls[0] = %s, want main", storage.deleteBranchCalls[0].String())
	}
	if storage.deleteBranchCalls[1].String() != "github.com/acme/project@release/v1" {
		t.Fatalf("deleteBranchCalls[1] = %s, want release/v1", storage.deleteBranchCalls[1].String())
	}
	if len(storage.deleteRepoIndexCalls) != 1 || storage.deleteRepoIndexCalls[0] != "github.com/acme/project" {
		t.Fatalf("deleteRepoIndexCalls = %#v, want github.com/acme/project", storage.deleteRepoIndexCalls)
	}
}

// TestTUIService_DeleteRepo_LogsAuditClean verifies successful deletes log the clean audit result.
func TestTUIService_DeleteRepo_LogsAuditClean(t *testing.T) {
	t.Parallel()
	logger := &recordingLogger{}
	storage := &stubStorage{
		loadRepoIndexByRepoID: map[string]stubRepoIndexRecord{
			"github.com/acme/project": {
				ok: true,
				index: core.ArtifactIndex{
					ArtifactID:    "github.com/acme/project",
					DefaultBranch: "main",
					Branches: []core.ArtifactIndexBranch{
						{ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"}},
					},
				},
			},
		},
		queryResponses: [][]byte{
			[]byte(`{"data":{"metadata":[{"artifact_id":"github.com/acme/project","branch":"main"}]}}`),
			[]byte(`{"data":{
				"repo_index":[{"count":0}],
				"repo_metadata":[{"count":0}],
				"code_projects":[{"count":0}],
				"code_packages":[{"count":0}],
				"code_blocks":[{"count":0}],
				"ingest_tasks":[{"count":0}],
				"unexpected_repo_ref":[{"count":0}],
				"unexpected_repo_id":[{"count":0}]
			}}`),
		},
	}
	service := newTUIService(&Runner{
		storage: storage,
		logger:  logger,
		config:  core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}},
	})
	if err := service.DeleteRepo(context.Background(), "github.com/acme/project"); err != nil {
		t.Fatalf("DeleteRepo: %v", err)
	}
	foundAuditClean := false
	for _, entry := range logger.entries {
		if entry.level == "info" && entry.message == "tui repo delete audit clean" {
			foundAuditClean = true
			break
		}
	}
	if !foundAuditClean {
		t.Fatalf("expected info log for clean delete audit, got %#v", logger.entries)
	}
}

// TestTUIService_DeleteRepo_AuditFailure verifies repo deletion fails when the cleanup audit finds leftovers.
func TestTUIService_DeleteRepo_AuditFailure(t *testing.T) {
	t.Parallel()
	logger := &recordingLogger{}
	storage := &stubStorage{
		loadRepoIndexByRepoID: map[string]stubRepoIndexRecord{
			"github.com/acme/project": {
				ok: true,
				index: core.ArtifactIndex{
					ArtifactID:    "github.com/acme/project",
					DefaultBranch: "main",
					Branches: []core.ArtifactIndexBranch{
						{ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"}},
					},
				},
			},
		},
		queryResponses: [][]byte{
			[]byte(`{"data":{"metadata":[{"artifact_id":"github.com/acme/project","branch":"main"}]}}`),
			[]byte(`{"data":{
				"repo_index":[{"count":0}],
				"repo_metadata":[{"count":0}],
				"code_projects":[{"count":0}],
				"code_packages":[{"count":0}],
				"code_blocks":[{"count":1}],
				"ingest_tasks":[{"count":0}],
				"unexpected_repo_ref":[{"count":0}],
				"unexpected_repo_id":[{"count":0}]
			}}`),
		},
	}
	service := newTUIService(&Runner{
		storage: storage,
		logger:  logger,
		config:  core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}},
	})
	err := service.DeleteRepo(context.Background(), "github.com/acme/project")
	if err == nil {
		t.Fatalf("expected audit failure")
	}
	var auditErr *tui.RepoDeleteAuditError
	if !errors.As(err, &auditErr) {
		t.Fatalf("expected RepoDeleteAuditError, got %T", err)
	}
	if auditErr.Report.RemainingCount != 1 {
		t.Fatalf("remaining count = %d, want 1", auditErr.Report.RemainingCount)
	}
	if logger.countLevel("warn") == 0 {
		t.Fatalf("expected warn log entry for failed delete audit, got %#v", logger.entries)
	}
}

// TestTUIService_DeleteRepo_FallbackRefs verifies repo deletion falls back to repo-scoped refs when metadata is absent.
func TestTUIService_DeleteRepo_FallbackRefs(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		queryResponses: [][]byte{
			[]byte(`{"data":{"metadata":[]}}`),
			[]byte(`{"data":{"refs":[{"artifact_id":"github.com/charmbracelet/x","branch":""}]}}`),
		},
	}
	service := newTUIService(&Runner{
		storage: storage,
		logger:  &stubLogger{},
		config:  core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}},
	})
	if err := service.DeleteRepo(context.Background(), "github.com/charmbracelet/x"); err != nil {
		t.Fatalf("DeleteRepo fallback refs: %v", err)
	}
	if len(storage.deleteBranchCalls) != 1 {
		t.Fatalf("deleteBranchCalls len = %d, want 1", len(storage.deleteBranchCalls))
	}
	if storage.deleteBranchCalls[0].String() != "github.com/charmbracelet/x" {
		t.Fatalf("deleteBranchCalls[0] = %s, want legacy unscoped repo ref", storage.deleteBranchCalls[0].String())
	}
}

// TestTUIService_DeleteRepoBranch verifies branch-only deletion removes one lineage.
func TestTUIService_DeleteRepoBranch(t *testing.T) {
	storage := &stubStorage{
		loadRepoIndexByRepoID: map[string]stubRepoIndexRecord{
			"github.com/acme/project": {
				ok: true,
				index: core.ArtifactIndex{
					ArtifactID:    "github.com/acme/project",
					DefaultBranch: "main",
					Branches: []core.ArtifactIndexBranch{
						{ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"}},
						{ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "release/v1"}},
					},
				},
			},
		},
		queryResponse: []byte(`{"data":{"metadata":[
			{"artifact_id":"github.com/acme/project","branch":"main"},
			{"artifact_id":"github.com/acme/project","branch":"release/v1"}
		]}}`),
	}
	service := newTUIService(&Runner{
		storage: storage,
		logger:  &stubLogger{},
		config:  core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}},
	})
	if err := service.DeleteRepoBranch(context.Background(), "github.com/acme/project", "release/v1"); err != nil {
		t.Fatalf("DeleteRepoBranch: %v", err)
	}
	if len(storage.deleteBranchCalls) != 1 {
		t.Fatalf("deleteBranchCalls len = %d, want 1", len(storage.deleteBranchCalls))
	}
	if storage.deleteBranchCalls[0].String() != "github.com/acme/project@release/v1" {
		t.Fatalf("deleteBranchCalls[0] = %s, want release/v1", storage.deleteBranchCalls[0].String())
	}
	if len(storage.deleteRepoIndexCalls) != 0 {
		t.Fatalf("deleteRepoIndexCalls = %#v, want none", storage.deleteRepoIndexCalls)
	}
}

// TestTUIService_DeleteRepoBranch_AuditFailure verifies branch deletion fails when the cleanup audit finds leftovers.
func TestTUIService_DeleteRepoBranch_AuditFailure(t *testing.T) {
	t.Parallel()
	logger := &recordingLogger{}
	storage := &stubStorage{
		loadRepoIndexByRepoID: map[string]stubRepoIndexRecord{
			"github.com/acme/project": {
				ok: true,
				index: core.ArtifactIndex{
					ArtifactID:    "github.com/acme/project",
					DefaultBranch: "main",
					Branches: []core.ArtifactIndexBranch{
						{ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"}},
						{ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "release/v1"}},
					},
				},
			},
		},
		queryResponses: [][]byte{
			[]byte(`{"data":{"metadata":[
				{"artifact_id":"github.com/acme/project","branch":"main"},
				{"artifact_id":"github.com/acme/project","branch":"release/v1"}
			]}}`),
			[]byte(`{"data":{
					"repo_index":[],
					"repo_metadata":[{"count":0}],
					"code_projects":[{"count":0}],
					"code_packages":[{"count":0}],
					"code_blocks":[{"count":0}],
					"ingest_tasks":[{"count":1}],
					"unexpected_repo_ref":[{"count":0}],
					"unexpected_repo_id":[{"count":0}]
				}}`),
		},
	}
	service := newTUIService(&Runner{
		storage: storage,
		logger:  logger,
		config:  core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}},
	})
	err := service.DeleteRepoBranch(context.Background(), "github.com/acme/project", "release/v1")
	if err == nil {
		t.Fatalf("expected branch audit failure")
	}
	var auditErr *tui.RepoDeleteAuditError
	if !errors.As(err, &auditErr) {
		t.Fatalf("expected RepoDeleteAuditError, got %T", err)
	}
	if auditErr.Report.ScopeLabel != "github.com/acme/project@release/v1" {
		t.Fatalf("scope label = %q, want github.com/acme/project@release/v1", auditErr.Report.ScopeLabel)
	}
	if auditErr.Report.RemainingCount != 1 {
		t.Fatalf("remaining count = %d, want 1", auditErr.Report.RemainingCount)
	}
	if len(auditErr.Report.AffectedChecks) != 1 || auditErr.Report.AffectedChecks[0].Label != "ingest.Task" {
		t.Fatalf("affected checks = %#v, want ingest.Task", auditErr.Report.AffectedChecks)
	}
	if !strings.Contains(storage.lastQuery, `eq(branch, "release/v1")`) {
		t.Fatalf("audit query = %q, want branch-scoped filter", storage.lastQuery)
	}
	if logger.countLevel("warn") == 0 {
		t.Fatalf("expected warn log entry for failed branch delete audit, got %#v", logger.entries)
	}
}

// TestTUIService_DeleteRepoBranch_LegacyUnscoped verifies branch-only deletion rejects the legacy empty-branch lineage.
func TestTUIService_DeleteRepoBranch_LegacyUnscoped(t *testing.T) {
	storage := &stubStorage{
		queryResponse: []byte(`{"data":{"metadata":[
			{"artifact_id":"github.com/charmbracelet/x","branch":""}
		]}}`),
	}
	service := newTUIService(&Runner{
		storage: storage,
		logger:  &stubLogger{},
		config:  core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}},
	})
	if err := service.DeleteRepoBranch(context.Background(), "github.com/charmbracelet/x", ""); err == nil {
		t.Fatalf("expected empty branch delete to be rejected")
	}
	if len(storage.deleteBranchCalls) != 0 {
		t.Fatalf("deleteBranchCalls = %#v, want none", storage.deleteBranchCalls)
	}
}

// TestTUIService_DeleteRepo_AllowsNilRunnerLogger verifies the adapter supplies a logger when the runner logger is absent.
func TestTUIService_DeleteRepo_AllowsNilRunnerLogger(t *testing.T) {
	storage := &stubStorage{
		loadRepoIndexByRepoID: map[string]stubRepoIndexRecord{
			"github.com/acme/project": {
				ok: true,
				index: core.ArtifactIndex{
					ArtifactID:    "github.com/acme/project",
					DefaultBranch: "main",
					Branches: []core.ArtifactIndexBranch{
						{ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"}},
					},
				},
			},
		},
		queryResponse: []byte(`{"data":{"metadata":[{"artifact_id":"github.com/acme/project","branch":"main"}]}}`),
	}
	service := newTUIService(&Runner{storage: storage, config: core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}}})
	if err := service.DeleteRepo(context.Background(), "github.com/acme/project"); err != nil {
		t.Fatalf("DeleteRepo nil logger: %v", err)
	}
	if len(storage.deleteBranchCalls) != 1 {
		t.Fatalf("deleteBranchCalls len = %d, want 1", len(storage.deleteBranchCalls))
	}
	if len(storage.deleteRepoIndexCalls) == 0 {
		t.Fatalf("expected repo index deletion call")
	}
}

// TestTUIService_LogHelpers verifies log helper methods are nil-safe.
func TestTUIService_LogHelpers(t *testing.T) {
	var nilService *tuiService
	nilService.logInfo("info message")
	nilService.logDebug("debug message")
	nilService.logWarn("warn message")
	nilService.Debug("debug message")
	nilService.Warn("warn message")

	service := newTUIService(&Runner{logger: &stubLogger{}})
	service.logInfo("info message")
	service.logDebug("debug message")
	service.logWarn("warn message")
	service.Debug("debug message")
	service.Warn("warn message")
}

// TestTUIService_ListDgraphContainers verifies container status formatting.
func TestTUIService_ListDgraphContainers(t *testing.T) {
	original := listDgraphContainersFn
	listDgraphContainersFn = func(_ context.Context) ([]dgraphContainerStatus, error) {
		return []dgraphContainerStatus{{
			Name:   "hylla-dgraph",
			Status: "Up 2 minutes",
			Ports:  "0.0.0.0:8080->8080/tcp, 0.0.0.0:9080->9080/tcp",
		}}, nil
	}
	t.Cleanup(func() { listDgraphContainersFn = original })

	service := newTUIService(&Runner{config: core.Config{}})
	containers, err := service.ListDgraphContainers(context.Background())
	if err != nil {
		t.Fatalf("ListDgraphContainers: %v", err)
	}
	if len(containers) != 1 {
		t.Fatalf("containers length = %d, want 1", len(containers))
	}
	if containers[0].Name != "hylla-dgraph" {
		t.Fatalf("container name = %q, want %q", containers[0].Name, "hylla-dgraph")
	}
	if containers[0].Ports == "" {
		t.Fatalf("expected formatted ports")
	}
}

// TestTUIService_ListDgraphContainers_StrictMapping verifies unrelated containers are filtered when config has explicit Dgraph addresses.
func TestTUIService_ListDgraphContainers_StrictMapping(t *testing.T) {
	original := listDgraphContainersFn
	listDgraphContainersFn = func(_ context.Context) ([]dgraphContainerStatus, error) {
		return []dgraphContainerStatus{
			{
				Name:   "hylla-dgraph",
				Status: "Up 9 hours",
				Ports:  "0.0.0.0:8080->8080/tcp, 0.0.0.0:9080->9080/tcp",
			},
			{
				Name:   "hylla-vhs-123",
				Status: "Up 1 minute",
				Ports:  "0.0.0.0:18080->8080/tcp, 0.0.0.0:19080->9080/tcp",
			},
		}, nil
	}
	t.Cleanup(func() { listDgraphContainersFn = original })

	service := newTUIService(&Runner{
		config: core.Config{
			Dgraph: core.DgraphConfig{Addr: "localhost:19080"},
			Graphs: core.GraphRegistry{
				"local": {Backend: "dgraph", Addr: "localhost:19080"},
			},
		},
	})
	containers, err := service.ListDgraphContainers(context.Background())
	if err != nil {
		t.Fatalf("ListDgraphContainers: %v", err)
	}
	if len(containers) != 1 {
		t.Fatalf("containers length = %d, want 1", len(containers))
	}
	if got := containers[0].Name; got != "hylla-vhs-123" {
		t.Fatalf("container name = %q, want %q", got, "hylla-vhs-123")
	}
}

// TestTUIService_DgraphDefaults verifies the default Docker values are surfaced.
func TestTUIService_DgraphDefaults(t *testing.T) {
	service := newTUIService(&Runner{config: core.Config{}})
	defaults := service.DgraphDefaults()
	if defaults.Name != defaultDgraphName {
		t.Fatalf("name = %q, want %q", defaults.Name, defaultDgraphName)
	}
	if defaults.GRPCPort != defaultDgraphGRPCPort {
		t.Fatalf("grpc port = %d, want %d", defaults.GRPCPort, defaultDgraphGRPCPort)
	}
	if defaults.HTTPPort != defaultDgraphHTTPPort {
		t.Fatalf("http port = %d, want %d", defaults.HTTPPort, defaultDgraphHTTPPort)
	}
}

// TestTUIService_MCPGraphOptions verifies MCP graph options reuse Dgraph options.
func TestTUIService_MCPGraphOptions(t *testing.T) {
	original := listDgraphContainersFn
	listDgraphContainersFn = func(_ context.Context) ([]dgraphContainerStatus, error) {
		return []dgraphContainerStatus{{
			Name:   "hylla-dgraph",
			Status: "Up 2 minutes",
			Ports:  "0.0.0.0:8080->8080/tcp, 0.0.0.0:9080->9080/tcp",
		}}, nil
	}
	t.Cleanup(func() { listDgraphContainersFn = original })

	config := core.Config{
		Dgraph: core.DgraphConfig{Addr: "localhost:9080"},
		Graphs: core.GraphRegistry{
			"local": {Backend: "dgraph", Addr: "localhost:9080"},
		},
	}
	service := newTUIService(&Runner{config: config})
	options, err := service.MCPGraphOptions(context.Background())
	if err != nil {
		t.Fatalf("MCPGraphOptions: %v", err)
	}
	if len(options) != 1 {
		t.Fatalf("options length = %d, want 1", len(options))
	}
	if options[0].Addr != "localhost:9080" {
		t.Fatalf("option addr = %q, want %q", options[0].Addr, "localhost:9080")
	}
}

// TestTUIService_EnvWrappers verifies env helper passthroughs.
func TestTUIService_EnvWrappers(t *testing.T) {
	dir := t.TempDir()
	t.Setenv(hyllaHomeEnv, dir)

	service := newTUIService(&Runner{config: core.Config{}})
	if err := service.UpsertEnvEntry("OPENAI_API_KEY", "token"); err != nil {
		t.Fatalf("UpsertEnvEntry: %v", err)
	}
	entries, err := service.ReadEnvFile()
	if err != nil {
		t.Fatalf("ReadEnvFile: %v", err)
	}
	if entries["OPENAI_API_KEY"] != "token" {
		t.Fatalf("env entry = %q, want %q", entries["OPENAI_API_KEY"], "token")
	}
}

// TestInspectOptionsFromPlan verifies repo dir precedence and advanced overrides.
func TestInspectOptionsFromPlan(t *testing.T) {
	plan := tui.InspectPlan{
		SourceDir:      "ignored",
		SourceURL:      "https://github.com/org/repo.git",
		GraphRef:       "local",
		DgraphAddr:     "localhost:9080",
		EnrichmentMode: core.EnrichmentModeFull,
		Ref:            "v0.1.0",
		Version:        "v0.1.0",
		RunID:          "run-01",
		AdvancedSet:    true,
		Advanced: tui.InspectAdvanced{
			ArtifactID:      "org/repo",
			Branch:          "main",
			Commit:          "deadbeef",
			SummaryProvider: "openai",
			SummaryModel:    "gpt-4o-mini",
			EmbeddingModel:  "text-embedding-3-small",
		},
	}
	options := inspectOptionsFromPlan(plan)
	if options.SourceDir != "" {
		t.Fatalf("repo dir = %q, want empty", options.SourceDir)
	}
	if options.SourceURL != "https://github.com/org/repo.git" {
		t.Fatalf("repo url = %q, want %q", options.SourceURL, "https://github.com/org/repo.git")
	}
	if options.ArtifactID != "org/repo" || options.Branch != "main" || options.Commit != "deadbeef" {
		t.Fatalf("advanced overrides not applied: %#v", options)
	}
}

// TestInspectOptionsFromPlan_Branch verifies top-level branch selection is propagated.
func TestInspectOptionsFromPlan_Branch(t *testing.T) {
	plan := tui.InspectPlan{
		SourceURL: "https://github.com/org/repo.git",
		Branch:    "release/v1",
	}
	options := inspectOptionsFromPlan(plan)
	if options.Branch != "release/v1" {
		t.Fatalf("branch = %q, want %q", options.Branch, "release/v1")
	}
}

// TestInspectOptionsFromPlan_SuppressesCompletionSummary verifies TUI-managed inspect runs do not emit non-TUI laslig completion output.
func TestInspectOptionsFromPlan_SuppressesCompletionSummary(t *testing.T) {
	plan := tui.InspectPlan{
		SourceURL: "https://github.com/org/repo.git",
	}
	options := inspectOptionsFromPlan(plan)
	if !options.SuppressCompletionSummary {
		t.Fatalf("SuppressCompletionSummary = false, want true")
	}
}

// TestMapDgraphUnavailable verifies error mapping for Dgraph connectivity.
func TestMapDgraphUnavailable(t *testing.T) {
	mapped := mapDgraphUnavailable(&dgraphUnavailableError{addr: "localhost:9080"})
	var tuiErr *tui.DgraphUnavailableError
	if !errors.As(mapped, &tuiErr) {
		t.Fatalf("expected tui dgraph unavailable error, got %T", mapped)
	}
	mapped = mapDgraphUnavailable(errors.New("missing dgraph addr"))
	if !errors.As(mapped, &tuiErr) {
		t.Fatalf("expected tui dgraph unavailable error for missing addr")
	}
}

// TestTUIService_LLMConfigReport verifies LLM report generation.
func TestTUIService_LLMConfigReport(t *testing.T) {
	config := core.Config{
		Providers: core.ProviderRegistry{
			"openai": {Type: "openai", APIKeyEnv: "OPENAI_API_KEY"},
		},
		Enrichment: core.EnrichmentConfig{
			ProviderRef: "openai",
			Model:       "gpt-4o-mini",
		},
		Embedding: core.EmbeddingConfig{
			ProviderRef: "openai",
			Model:       "text-embedding-3-small",
		},
	}
	service := newTUIService(&Runner{config: config})
	report, err := service.LLMConfigReport(context.Background())
	if err != nil {
		t.Fatalf("LLMConfigReport: %v", err)
	}
	if !strings.Contains(report, "LLM config") {
		t.Fatalf("unexpected report: %q", report)
	}
}

// TestTUIService_ReadEnvFile_NoFile verifies missing env files return empty maps.
func TestTUIService_ReadEnvFile_NoFile(t *testing.T) {
	dir := t.TempDir()
	t.Setenv(hyllaHomeEnv, dir)

	service := newTUIService(&Runner{config: core.Config{}})
	entries, err := service.ReadEnvFile()
	if err != nil {
		t.Fatalf("ReadEnvFile: %v", err)
	}
	if len(entries) != 0 {
		t.Fatalf("expected empty entries, got %#v", entries)
	}
}

// TestTUIService_MCPInstances verifies MCP instance snapshots are returned.
func TestTUIService_MCPInstances(t *testing.T) {
	service := newTUIService(&Runner{config: core.Config{}})
	service.session.mcpInstances = []*mcpInstance{{
		ID:         "mcp-01",
		ListenAddr: ":8090",
		Endpoint:   "/mcp",
		Logs:       newLogBuffer(10),
	}}
	instances := service.MCPInstances()
	if len(instances) != 1 {
		t.Fatalf("instances length = %d, want 1", len(instances))
	}
	if instances[0].ID != "mcp-01" {
		t.Fatalf("instance id = %q, want %q", instances[0].ID, "mcp-01")
	}
}

// TestNewTUIService_DoesNotAttachWorkspaceLogMirrors verifies the TUI no longer exposes raw workspace logs as a process row.
func TestNewTUIService_DoesNotAttachWorkspaceLogMirrors(t *testing.T) {
	logPath := filepath.Join(t.TempDir(), "hylla.log")
	if err := os.WriteFile(logPath, []byte("interactive tui starting\n"), 0o600); err != nil {
		t.Fatalf("write startup log: %v", err)
	}
	runner := &Runner{
		config: core.Config{
			CLI: core.CLIConfig{
				LogFile:  logPath,
				LogLevel: "debug",
			},
		},
		logger: logger.New(io.Discard),
	}
	service := newTUIService(runner)
	if runner.logger == nil {
		t.Fatalf("expected runner logger to remain configured")
	}
	if got := len(service.InspectInstances()); got != 0 {
		t.Fatalf("InspectInstances length = %d, want 0", got)
	}
	if got := len(service.MCPInstances()); got != 0 {
		t.Fatalf("MCPInstances length = %d, want 0", got)
	}
}

// TestTUIService_ProcessInstancesIncludeLogFilePaths verifies process snapshots expose the persisted log file path.
func TestTUIService_ProcessInstancesIncludeLogFilePaths(t *testing.T) {
	logPath := filepath.Join(t.TempDir(), "hylla.log")
	service := newTUIService(&Runner{
		config: core.Config{
			CLI: core.CLIConfig{LogFile: logPath},
		},
	})
	service.session.mcpInstances = []*mcpInstance{{
		ID:         "mcp-01",
		ListenAddr: ":8090",
		Endpoint:   "/mcp",
		Managed:    true,
		Logs:       newLogBuffer(10),
	}}
	service.session.inspectRuns = []*inspectInstance{{
		ID:    "inspect-01",
		Title: "Inspect",
		Logs:  newLogBuffer(10),
		Done:  make(chan error, 1),
	}}

	mcpInstances := service.MCPInstances()
	if len(mcpInstances) != 1 {
		t.Fatalf("mcp instances length = %d, want 1", len(mcpInstances))
	}
	wantMCPPath, err := resolveProcessLogFilePath(logPath, "mcp-01")
	if err != nil {
		t.Fatalf("resolveProcessLogFilePath(mcp): %v", err)
	}
	if mcpInstances[0].LogFilePath != wantMCPPath {
		t.Fatalf("mcp log file path = %q, want %q", mcpInstances[0].LogFilePath, wantMCPPath)
	}

	inspectInstances := service.InspectInstances()
	if len(inspectInstances) != 1 {
		t.Fatalf("inspect instances length = %d, want 1", len(inspectInstances))
	}
	wantInspectPath, err := resolveProcessLogFilePath(logPath, "inspect-01")
	if err != nil {
		t.Fatalf("resolveProcessLogFilePath(inspect): %v", err)
	}
	if inspectInstances[0].LogFilePath != wantInspectPath {
		t.Fatalf("inspect log file path = %q, want %q", inspectInstances[0].LogFilePath, wantInspectPath)
	}
}

// TestTUIService_StopMCP verifies MCP shutdown is dispatched by ID.
func TestTUIService_StopMCP(t *testing.T) {
	service := newTUIService(&Runner{config: core.Config{}})
	instance := &mcpInstance{ID: "mcp-02"}
	service.session.mcpInstances = []*mcpInstance{instance}
	if err := service.StopMCP(context.Background(), "mcp-02"); err != nil {
		t.Fatalf("StopMCP: %v", err)
	}
	if !instance.stopOnce {
		t.Fatalf("expected instance to be marked stopped")
	}
}

// TestTUIService_DismissMCP_TerminalRemovesInstance verifies dismiss removes terminal MCP rows.
func TestTUIService_DismissMCP_TerminalRemovesInstance(t *testing.T) {
	service := newTUIService(&Runner{config: core.Config{}})
	service.session.mcpInstances = []*mcpInstance{{
		ID:       "mcp-02",
		stopOnce: true,
	}}
	if err := service.DismissMCP(context.Background(), "mcp-02"); err != nil {
		t.Fatalf("DismissMCP: %v", err)
	}
	if len(service.session.mcpInstances) != 0 {
		t.Fatalf("expected dismissed MCP instance to be removed, got %d rows", len(service.session.mcpInstances))
	}
}

// TestTUIService_DismissMCP_ActiveRejected verifies dismiss refuses active MCP instances.
func TestTUIService_DismissMCP_ActiveRejected(t *testing.T) {
	service := newTUIService(&Runner{config: core.Config{}})
	service.session.mcpInstances = []*mcpInstance{{
		ID: "mcp-02",
	}}
	if err := service.DismissMCP(context.Background(), "mcp-02"); err == nil {
		t.Fatalf("expected active dismiss error")
	}
	if len(service.session.mcpInstances) != 1 {
		t.Fatalf("expected active MCP instance to remain, got %d rows", len(service.session.mcpInstances))
	}
}

// TestTUIService_InspectInstances verifies inspect instance snapshots are returned.
func TestTUIService_InspectInstances(t *testing.T) {
	service := newTUIService(&Runner{config: core.Config{}})
	done := make(chan error, 1)
	service.session.inspectRuns = []*inspectInstance{{
		ID:    "inspect-01",
		Title: "Ingest v0.1.0",
		Logs:  newLogBuffer(10),
		Done:  done,
	}}
	instances := service.InspectInstances()
	if len(instances) != 1 {
		t.Fatalf("instances length = %d, want 1", len(instances))
	}
	if instances[0].ID != "inspect-01" {
		t.Fatalf("instance id = %q, want %q", instances[0].ID, "inspect-01")
	}
	if instances[0].Title != "Ingest v0.1.0" {
		t.Fatalf("instance title = %q, want %q", instances[0].Title, "Ingest v0.1.0")
	}
}

// TestInspectInstance_TitleValue_BatchProgress verifies synthetic batch parents expose aggregate progress in their title.
func TestInspectInstance_TitleValue_BatchProgress(t *testing.T) {
	t.Parallel()
	instance := &inspectInstance{
		ID: "inspect-01",
		batch: &inspectBatchState{
			repoLabel: "charmbracelet/x",
			total:     19,
			running:   7,
			completed: 11,
			failed:    1,
			stopped:   0,
		},
	}
	if got := instance.titleValue(); got != "Batch ingest charmbracelet/x (11/19 finished, 1 failed, 0 stopped, 7 running)" {
		t.Fatalf("titleValue = %q", got)
	}
}

// TestInspectProcessTitle_ModuleRepoLabel verifies module ingests include the
// derived repo/module label in the process title.
func TestInspectProcessTitle_ModuleRepoLabel(t *testing.T) {
	t.Parallel()

	got := inspectProcessTitle(tui.InspectPlan{
		SourceURL: "https://github.com/charmbracelet/x.git",
		Version:   "ansi/v0.11.6",
		Advanced:  tui.InspectAdvanced{},
	})
	want := "Ingest ansi/v0.11.6 (github.com/charmbracelet/x/ansi)"
	if got != want {
		t.Fatalf("inspectProcessTitle = %q, want %q", got, want)
	}
}

// TestExpandInspectBatchPlans verifies the adapter batch expander produces unique child plans.
func TestExpandInspectBatchPlans(t *testing.T) {
	t.Parallel()
	plans, err := expandInspectBatchPlans(tui.InspectPlan{
		SourceURL:     "https://github.com/charmbracelet/x.git",
		RunID:         "inspect-123",
		BatchVersions: []string{"input/v0.3.7", "term/v0.2.2", "input/v0.3.7"},
	})
	if err != nil {
		t.Fatalf("expandInspectBatchPlans: %v", err)
	}
	if len(plans) != 2 {
		t.Fatalf("plans len = %d, want 2", len(plans))
	}
	if plans[0].RunID != "inspect-123-input-v0-3-7-1" || plans[1].RunID != "inspect-123-term-v0-2-2-2" {
		t.Fatalf("unexpected run ids: %#v", plans)
	}
	if len(plans[0].BatchVersions) != 0 || len(plans[1].BatchVersions) != 0 {
		t.Fatalf("expected child plans to clear BatchVersions, got %#v", plans)
	}
}

// TestTUIService_RecordBatchLifecycle verifies parent batch counters and logs update across child start and completion events.
func TestTUIService_RecordBatchLifecycle(t *testing.T) {
	t.Parallel()
	service := newTUIService(&Runner{config: core.Config{}})
	parent := &inspectInstance{
		ID: "inspect-batch-01",
		batch: &inspectBatchState{
			repoLabel: "charmbracelet/x",
			total:     2,
		},
		status: "running",
	}
	buffer := &bytes.Buffer{}
	log := logger.New(buffer)
	service.recordBatchChildLaunch(parent, "inspect-01", "input/v0.3.7", "github.com/charmbracelet/x/input", nil, log)
	service.recordBatchChildCompletion(parent, "inspect-01", "input/v0.3.7", "github.com/charmbracelet/x/input", "completed", nil, log)
	if got := parent.titleValue(); got != "Batch ingest charmbracelet/x (1/2 finished, 0 failed, 0 stopped, 0 running)" {
		t.Fatalf("titleValue = %q", got)
	}
	text := buffer.String()
	if !strings.Contains(text, "batch ingest progress") {
		t.Fatalf("expected progress log, got %q", text)
	}
	if strings.Contains(text, "batch child started") || strings.Contains(text, "batch child completed") {
		t.Fatalf("expected child lifecycle logs to stay out of info-level parent output, got %q", text)
	}
}

// TestTUIService_RecordBatchLifecycle_StoppedChild verifies stopped child runs are surfaced distinctly from successful completion.
func TestTUIService_RecordBatchLifecycle_StoppedChild(t *testing.T) {
	t.Parallel()
	service := newTUIService(&Runner{config: core.Config{}})
	parent := &inspectInstance{
		ID: "inspect-batch-01",
		batch: &inspectBatchState{
			repoLabel: "charmbracelet/x",
			total:     1,
			running:   1,
		},
		status: "running",
	}
	buffer := &bytes.Buffer{}
	log := logger.New(buffer)
	service.recordBatchChildCompletion(parent, "inspect-01", "input/v0.3.7", "github.com/charmbracelet/x/input", "stopped", nil, log)
	if got := parent.titleValue(); got != "Batch ingest charmbracelet/x (1/1 finished, 0 failed, 1 stopped, 0 running)" {
		t.Fatalf("titleValue = %q", got)
	}
	text := buffer.String()
	if !strings.Contains(text, "batch child stopped") {
		t.Fatalf("expected stopped-child log, got %q", text)
	}
}

// TestTUIService_RecordBatchLifecycle_CanceledLaunch verifies cancellation-driven launch skips are counted as stopped rather than failed.
func TestTUIService_RecordBatchLifecycle_CanceledLaunch(t *testing.T) {
	t.Parallel()
	service := newTUIService(&Runner{config: core.Config{}})
	parent := &inspectInstance{
		ID: "inspect-batch-01",
		batch: &inspectBatchState{
			repoLabel: "charmbracelet/x",
			total:     2,
		},
		status: "stopping",
	}
	buffer := &bytes.Buffer{}
	log := logger.New(buffer)
	service.recordBatchChildLaunch(parent, "", "input/v0.3.7", "github.com/charmbracelet/x/input", context.Canceled, log)
	if got := parent.titleValue(); got != "Batch ingest charmbracelet/x (0/2 finished, 0 failed, 1 stopped, 0 running)" {
		t.Fatalf("titleValue = %q", got)
	}
	text := buffer.String()
	if !strings.Contains(text, "batch child launch canceled") {
		t.Fatalf("expected canceled-launch log, got %q", text)
	}
	if strings.Contains(text, "batch child launch failed") {
		t.Fatalf("expected canceled launch to avoid failure log, got %q", text)
	}
}

// TestTUIService_FinishBatchInspect_Failure verifies aggregate failures leave the batch parent in an error state.
func TestTUIService_FinishBatchInspect_Failure(t *testing.T) {
	t.Parallel()
	service := newTUIService(&Runner{config: core.Config{}})
	parent := &inspectInstance{
		ID: "inspect-batch-01",
		batch: &inspectBatchState{
			repoLabel: "charmbracelet/x",
			total:     3,
			completed: 2,
			failed:    1,
		},
		status: "running",
	}
	buffer := &bytes.Buffer{}
	log := logger.New(buffer)
	err := service.finishBatchInspect(parent, log, 0)
	if err == nil {
		t.Fatalf("expected finishBatchInspect to fail")
	}
	if got := parent.statusValue(); got != "error" {
		t.Fatalf("status = %q, want error", got)
	}
	if !strings.Contains(buffer.String(), "batch ingest completed with failures") {
		t.Fatalf("expected failure log, got %q", buffer.String())
	}
}

// TestTUIService_ResolveInspectRepoSelection_PreservesExplicitRef verifies explicit refs bypass preflight resolution.
func TestTUIService_ResolveInspectRepoSelection_PreservesExplicitRef(t *testing.T) {
	originalResolveRepoVersion := resolveRepoVersionForInspectStart
	resolveRepoVersionForInspectStart = func(_ *tuiService, _ context.Context, _, _, _ string) (tui.RepoVersionOptions, error) {
		t.Fatalf("resolveRepoVersionForInspectStart should not be called when ref is already set")
		return tui.RepoVersionOptions{}, nil
	}
	t.Cleanup(func() { resolveRepoVersionForInspectStart = originalResolveRepoVersion })

	service := newTUIService(&Runner{config: core.Config{}})
	options := inspectOptions{
		SourceURL: "https://github.com/example/project.git",
		RunID:     "inspect-abc",
		Ref:       "deadbeef",
	}
	resolved, err := service.resolveInspectRepoSelection(context.Background(), options)
	if err != nil {
		t.Fatalf("resolveInspectRepoSelection: %v", err)
	}
	if resolved.Ref != options.Ref {
		t.Fatalf("resolved ref = %q, want %q", resolved.Ref, options.Ref)
	}
	if resolved.RunID != options.RunID {
		t.Fatalf("resolved run id = %q, want %q", resolved.RunID, options.RunID)
	}
}

// TestTUIService_ResolveInspectRepoSelection_UnversionedAutoPinsCommit verifies non-versioned repos pin to a concrete commit hash.
func TestTUIService_ResolveInspectRepoSelection_UnversionedAutoPinsCommit(t *testing.T) {
	originalResolveRepoVersion := resolveRepoVersionForInspectStart
	originalResolveRepoSource := resolveRepoSourceForInspectStart
	originalResolveCommitHash := resolveCommitHashForInspectStart
	originalGitMetadata := gitMetadataForInspectStart
	t.Cleanup(func() {
		resolveRepoVersionForInspectStart = originalResolveRepoVersion
		resolveRepoSourceForInspectStart = originalResolveRepoSource
		resolveCommitHashForInspectStart = originalResolveCommitHash
		gitMetadataForInspectStart = originalGitMetadata
	})

	resolveRepoVersionForInspectStart = func(_ *tuiService, _ context.Context, repoURL, runID, branch string) (tui.RepoVersionOptions, error) {
		if repoURL != "https://github.com/example/project.git" {
			t.Fatalf("repoURL = %q, want %q", repoURL, "https://github.com/example/project.git")
		}
		if runID != "" {
			t.Fatalf("runID = %q, want empty", runID)
		}
		if branch != "" {
			t.Fatalf("branch = %q, want empty", branch)
		}
		return tui.RepoVersionOptions{RunID: "inspect-123", Versioned: false, DefaultBranch: "main"}, nil
	}
	resolveRepoSourceForInspectStart = func(options repoSourceOptions) (repoSource, error) {
		if options.RunID != "inspect-123" {
			t.Fatalf("repoSource runID = %q, want %q", options.RunID, "inspect-123")
		}
		return repoSource{RepoRoot: "/tmp/repo"}, nil
	}
	resolveCommitHashForInspectStart = func(_ context.Context, repoRoot string, commitish string) (string, error) {
		if repoRoot != "/tmp/repo" {
			t.Fatalf("repoRoot = %q, want %q", repoRoot, "/tmp/repo")
		}
		if commitish != "main" {
			t.Fatalf("commitish = %q, want %q", commitish, "main")
		}
		return "abcdef1234567890", nil
	}
	gitMetadataForInspectStart = func(context.Context, string) (string, string, error) {
		t.Fatalf("gitMetadataForInspectStart should not run when a default branch was resolved")
		return "", "", nil
	}

	service := newTUIService(&Runner{config: core.Config{}})
	resolved, err := service.resolveInspectRepoSelection(context.Background(), inspectOptions{
		SourceURL: "https://github.com/example/project.git",
	})
	if err != nil {
		t.Fatalf("resolveInspectRepoSelection: %v", err)
	}
	if resolved.RunID != "inspect-123" {
		t.Fatalf("resolved run id = %q, want %q", resolved.RunID, "inspect-123")
	}
	if resolved.Branch != "main" {
		t.Fatalf("resolved branch = %q, want %q", resolved.Branch, "main")
	}
	if resolved.Ref != "abcdef1234567890" {
		t.Fatalf("resolved ref = %q, want %q", resolved.Ref, "abcdef1234567890")
	}
	if resolved.Version != "" {
		t.Fatalf("resolved version = %q, want empty", resolved.Version)
	}
}

// TestTUIService_ResolveInspectRepoSelection_UnversionedPinsSelectedBranchCommit verifies explicit branch preflight pins the selected branch commit instead of clone HEAD.
func TestTUIService_ResolveInspectRepoSelection_UnversionedPinsSelectedBranchCommit(t *testing.T) {
	originalResolveRepoVersion := resolveRepoVersionForInspectStart
	originalResolveRepoSource := resolveRepoSourceForInspectStart
	originalResolveCommitHash := resolveCommitHashForInspectStart
	originalGitMetadata := gitMetadataForInspectStart
	t.Cleanup(func() {
		resolveRepoVersionForInspectStart = originalResolveRepoVersion
		resolveRepoSourceForInspectStart = originalResolveRepoSource
		resolveCommitHashForInspectStart = originalResolveCommitHash
		gitMetadataForInspectStart = originalGitMetadata
	})

	resolveRepoVersionForInspectStart = func(_ *tuiService, _ context.Context, repoURL, runID, branch string) (tui.RepoVersionOptions, error) {
		if repoURL != "https://github.com/example/project.git" {
			t.Fatalf("repoURL = %q, want %q", repoURL, "https://github.com/example/project.git")
		}
		if runID != "" {
			t.Fatalf("runID = %q, want empty", runID)
		}
		if branch != "release/v1" {
			t.Fatalf("branch = %q, want %q", branch, "release/v1")
		}
		return tui.RepoVersionOptions{RunID: "inspect-123", Versioned: false, DefaultBranch: "main"}, nil
	}
	resolveRepoSourceForInspectStart = func(options repoSourceOptions) (repoSource, error) {
		if options.RunID != "inspect-123" {
			t.Fatalf("repoSource runID = %q, want %q", options.RunID, "inspect-123")
		}
		return repoSource{RepoRoot: "/tmp/repo"}, nil
	}
	resolveCommitHashForInspectStart = func(_ context.Context, repoRoot string, commitish string) (string, error) {
		if repoRoot != "/tmp/repo" {
			t.Fatalf("repoRoot = %q, want %q", repoRoot, "/tmp/repo")
		}
		if commitish != "release/v1" {
			t.Fatalf("commitish = %q, want %q", commitish, "release/v1")
		}
		return "feedface12345678", nil
	}
	gitMetadataForInspectStart = func(context.Context, string) (string, string, error) {
		t.Fatalf("gitMetadataForInspectStart should not run when an explicit branch is selected")
		return "", "", nil
	}

	service := newTUIService(&Runner{config: core.Config{}})
	resolved, err := service.resolveInspectRepoSelection(context.Background(), inspectOptions{
		SourceURL: "https://github.com/example/project.git",
		Branch:    "release/v1",
	})
	if err != nil {
		t.Fatalf("resolveInspectRepoSelection: %v", err)
	}
	if resolved.RunID != "inspect-123" {
		t.Fatalf("resolved run id = %q, want %q", resolved.RunID, "inspect-123")
	}
	if resolved.Branch != "release/v1" {
		t.Fatalf("resolved branch = %q, want %q", resolved.Branch, "release/v1")
	}
	if resolved.Ref != "feedface12345678" {
		t.Fatalf("resolved ref = %q, want %q", resolved.Ref, "feedface12345678")
	}
	if resolved.Version != "" {
		t.Fatalf("resolved version = %q, want empty", resolved.Version)
	}
}

// TestTUIService_ResolveInspectRepoSelection_VersionedPreservesEmptyRef verifies versioned repos keep unresolved refs for inspect defaults.
func TestTUIService_ResolveInspectRepoSelection_VersionedPreservesEmptyRef(t *testing.T) {
	originalResolveRepoVersion := resolveRepoVersionForInspectStart
	originalResolveRepoSource := resolveRepoSourceForInspectStart
	t.Cleanup(func() {
		resolveRepoVersionForInspectStart = originalResolveRepoVersion
		resolveRepoSourceForInspectStart = originalResolveRepoSource
	})

	resolveRepoVersionForInspectStart = func(_ *tuiService, _ context.Context, _, _, _ string) (tui.RepoVersionOptions, error) {
		return tui.RepoVersionOptions{
			RunID:         "inspect-456",
			Versioned:     true,
			LatestRelease: "v1.2.3",
		}, nil
	}
	resolveRepoSourceForInspectStart = func(options repoSourceOptions) (repoSource, error) {
		t.Fatalf("resolveRepoSourceForInspectStart should not be called for versioned repo: %#v", options)
		return repoSource{}, nil
	}

	service := newTUIService(&Runner{config: core.Config{}})
	resolved, err := service.resolveInspectRepoSelection(context.Background(), inspectOptions{
		SourceURL: "https://github.com/example/project.git",
	})
	if err != nil {
		t.Fatalf("resolveInspectRepoSelection: %v", err)
	}
	if resolved.RunID != "inspect-456" {
		t.Fatalf("resolved run id = %q, want %q", resolved.RunID, "inspect-456")
	}
	if resolved.Ref != "" {
		t.Fatalf("resolved ref = %q, want empty", resolved.Ref)
	}
	if resolved.Branch != "" {
		t.Fatalf("resolved branch = %q, want empty", resolved.Branch)
	}
}

// TestTUIService_StartInspectBatch_Guards verifies batch startup keeps the same nil-context and uninitialized-service guardrails as single inspect startup.
func TestTUIService_StartInspectBatch_Guards(t *testing.T) {
	t.Parallel()

	var uninitialized *tuiService
	if _, err := uninitialized.StartInspectBatch(context.Background(), tui.InspectPlan{BatchVersions: []string{"input/v0.3.7"}}); err == nil {
		t.Fatalf("expected uninitialized service error")
	}

	service := newTUIService(&Runner{config: core.Config{}})
	canceledCtx, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := service.StartInspectBatch(canceledCtx, tui.InspectPlan{BatchVersions: []string{"input/v0.3.7"}}); !errors.Is(err, context.Canceled) {
		t.Fatalf("StartInspectBatch canceled context err = %v, want %v", err, context.Canceled)
	}
}

// TestBatchInspectChildConcurrency verifies batch parents keep only a bounded number of child ingests active at once.
func TestBatchInspectChildConcurrency(t *testing.T) {
	originalStartInspectRunForBatch := startInspectRunForBatch
	t.Cleanup(func() {
		startInspectRunForBatch = originalStartInspectRunForBatch
	})

	service := newTUIService(&Runner{config: core.Config{}})
	plan := tui.InspectPlan{
		SourceURL:     "https://github.com/charmbracelet/x.git",
		RunID:         "inspect-batch-test",
		BatchVersions: []string{"v0.1.0", "ansi/v0.11.6", "cellbuf/v0.0.15", "conpty/v0.2.0", "editor/v0.2.0", "etag/v0.2.0"},
	}

	var (
		mu       sync.Mutex
		started  []*inspectInstance
		startSeq int
	)
	startInspectRunForBatch = func(_ *tuiService, _ context.Context, _ tui.InspectPlan, _ string, _ bool, _ io.Writer) (*inspectInstance, error) {
		mu.Lock()
		defer mu.Unlock()
		startSeq++
		instance := &inspectInstance{
			ID:     fmt.Sprintf("inspect-%02d", startSeq),
			Done:   make(chan error, 1),
			status: "running",
		}
		started = append(started, instance)
		return instance, nil
	}

	parent, err := service.StartInspectBatch(context.Background(), plan)
	if err != nil {
		t.Fatalf("StartInspectBatch: %v", err)
	}

	waitForStarted := func(want int) []*inspectInstance {
		t.Helper()
		deadline := time.Now().Add(2 * time.Second)
		for time.Now().Before(deadline) {
			mu.Lock()
			if len(started) >= want {
				snapshot := append([]*inspectInstance(nil), started...)
				mu.Unlock()
				return snapshot
			}
			mu.Unlock()
			time.Sleep(10 * time.Millisecond)
		}
		mu.Lock()
		defer mu.Unlock()
		t.Fatalf("started len = %d, want at least %d", len(started), want)
		return nil
	}

	firstWave := waitForStarted(defaultBatchChildConcurrency)
	time.Sleep(50 * time.Millisecond)
	mu.Lock()
	gotInitial := len(started)
	mu.Unlock()
	if gotInitial != defaultBatchChildConcurrency {
		t.Fatalf("initial started = %d, want %d", gotInitial, defaultBatchChildConcurrency)
	}

	firstWave[0].setStatus("completed")
	firstWave[0].Done <- nil
	waitForStarted(defaultBatchChildConcurrency + 1)

	mu.Lock()
	current := append([]*inspectInstance(nil), started...)
	mu.Unlock()
	for _, instance := range current[1:] {
		instance.setStatus("completed")
		instance.Done <- nil
	}
	waitForStarted(len(plan.BatchVersions))
	mu.Lock()
	finalWave := append([]*inspectInstance(nil), started...)
	mu.Unlock()
	for _, instance := range finalWave[defaultBatchChildConcurrency+1:] {
		instance.setStatus("completed")
		instance.Done <- nil
	}
	if err := <-parent.Done; err != nil {
		t.Fatalf("batch parent err = %v", err)
	}
}

// TestNewInspectProcessLogger_BatchAggregate verifies child process logs fan out
// to both the child buffer and the batch aggregate buffer while preserving file capture.
func TestNewInspectProcessLogger_BatchAggregate(t *testing.T) {
	t.Parallel()

	logPath := filepath.Join(t.TempDir(), "logs", "hylla.log")
	service := newTUIService(&Runner{config: core.Config{
		CLI: core.CLIConfig{
			LogFile:  logPath,
			LogLevel: "debug",
		},
	}})
	parentBuffer := newLogBuffer(2000)
	parentMirror, parentMirrorCloser, err := CombineInteractiveProcessMirrorOutput(parentBuffer, logPath, "inspect-01")
	if err != nil {
		t.Fatalf("CombineInteractiveProcessMirrorOutput: %v", err)
	}
	t.Cleanup(func() {
		if parentMirrorCloser != nil {
			_ = parentMirrorCloser.Close()
		}
	})
	logs, log, closer, err := service.newInspectProcessLogger("inspect-02", parentMirror, true)
	if err != nil {
		t.Fatalf("newInspectProcessLogger: %v", err)
	}
	t.Cleanup(func() {
		if closer != nil {
			_ = closer.Close()
		}
	})

	log.Info("node enriched", "completed", 3, "total", 19)
	if !strings.Contains(logs.String(), "node enriched") {
		t.Fatalf("expected child buffer content, got %q", logs.String())
	}
	if !strings.Contains(parentBuffer.String(), "node enriched") {
		t.Fatalf("expected aggregate buffer content, got %q", parentBuffer.String())
	}

	aggregateContent, err := os.ReadFile(logPath)
	if err != nil {
		t.Fatalf("read aggregate log: %v", err)
	}
	if !strings.Contains(string(aggregateContent), "node enriched") {
		t.Fatalf("expected aggregate file content, got %q", string(aggregateContent))
	}
	processLogPath, err := resolveProcessLogFilePath(logPath, "inspect-02")
	if err != nil {
		t.Fatalf("resolveProcessLogFilePath: %v", err)
	}
	processContent, err := os.ReadFile(processLogPath)
	if err != nil {
		t.Fatalf("read process log: %v", err)
	}
	if !strings.Contains(string(processContent), "node enriched") {
		t.Fatalf("expected process file content, got %q", string(processContent))
	}
	parentProcessLogPath, err := resolveProcessLogFilePath(logPath, "inspect-01")
	if err != nil {
		t.Fatalf("resolveProcessLogFilePath parent: %v", err)
	}
	parentProcessContent, err := os.ReadFile(parentProcessLogPath)
	if err != nil {
		t.Fatalf("read parent process log: %v", err)
	}
	if !strings.Contains(string(parentProcessContent), "node enriched") {
		t.Fatalf("expected parent process file content, got %q", string(parentProcessContent))
	}
}

// TestTUIService_StopInspect_RunningSetsStopping verifies active inspect instances transition to stopping on cancel.
func TestTUIService_StopInspect_RunningSetsStopping(t *testing.T) {
	service := newTUIService(&Runner{config: core.Config{}})
	canceled := false
	instance := &inspectInstance{
		ID:     "inspect-01",
		Cancel: func() { canceled = true },
		status: "running",
	}
	service.session.inspectRuns = []*inspectInstance{instance}

	if err := service.StopInspect(context.Background(), "inspect-01"); err != nil {
		t.Fatalf("StopInspect: %v", err)
	}
	if !canceled {
		t.Fatalf("expected cancel callback to run")
	}
	if got := instance.statusValue(); got != "stopping" {
		t.Fatalf("status = %q, want %q", got, "stopping")
	}
}

// TestTUIService_StopInspect_TerminalNoop verifies terminal inspect states are not overwritten during stop.
func TestTUIService_StopInspect_TerminalNoop(t *testing.T) {
	service := newTUIService(&Runner{config: core.Config{}})
	canceled := false
	instance := &inspectInstance{
		ID:     "inspect-01",
		Cancel: func() { canceled = true },
		status: "error",
	}
	service.session.inspectRuns = []*inspectInstance{instance}

	if err := service.StopInspect(context.Background(), "inspect-01"); err != nil {
		t.Fatalf("StopInspect: %v", err)
	}
	if canceled {
		t.Fatalf("did not expect cancel callback for terminal state")
	}
	if got := instance.statusValue(); got != "error" {
		t.Fatalf("status = %q, want %q", got, "error")
	}
}

// TestTUIService_DismissInspect_TerminalRemovesInstance verifies dismiss removes terminal ingest rows.
func TestTUIService_DismissInspect_TerminalRemovesInstance(t *testing.T) {
	service := newTUIService(&Runner{config: core.Config{}})
	service.session.inspectRuns = []*inspectInstance{{
		ID:     "inspect-01",
		status: "completed",
	}}
	if err := service.DismissInspect(context.Background(), "inspect-01"); err != nil {
		t.Fatalf("DismissInspect: %v", err)
	}
	if len(service.session.inspectRuns) != 0 {
		t.Fatalf("expected dismissed ingest instance to be removed, got %d rows", len(service.session.inspectRuns))
	}
}

// TestTUIService_DismissInspect_ActiveRejected verifies dismiss refuses active ingest instances.
func TestTUIService_DismissInspect_ActiveRejected(t *testing.T) {
	service := newTUIService(&Runner{config: core.Config{}})
	service.session.inspectRuns = []*inspectInstance{{
		ID:     "inspect-01",
		status: "running",
	}}
	if err := service.DismissInspect(context.Background(), "inspect-01"); err == nil {
		t.Fatalf("expected active dismiss error")
	}
	if len(service.session.inspectRuns) != 1 {
		t.Fatalf("expected active ingest instance to remain, got %d rows", len(service.session.inspectRuns))
	}
}

// TestTUIService_StopInspect_CancelsPreflightVersionResolution verifies stop cancels inspect before repo version preflight completes.
func TestTUIService_StopInspect_CancelsPreflightVersionResolution(t *testing.T) {
	originalResolveRepoVersion := resolveRepoVersionForInspectStart
	originalResolveRepoSource := resolveRepoSourceForInspectStart
	t.Cleanup(func() {
		resolveRepoVersionForInspectStart = originalResolveRepoVersion
		resolveRepoSourceForInspectStart = originalResolveRepoSource
	})

	versionStarted := make(chan struct{})
	resolveRepoVersionForInspectStart = func(_ *tuiService, ctx context.Context, _, _, _ string) (tui.RepoVersionOptions, error) {
		close(versionStarted)
		<-ctx.Done()
		return tui.RepoVersionOptions{}, ctx.Err()
	}
	resolveRepoSourceForInspectStart = func(options repoSourceOptions) (repoSource, error) {
		t.Fatalf("resolveRepoSourceForInspectStart should not run: %#v", options)
		return repoSource{}, nil
	}

	service := newTUIService(&Runner{config: core.DefaultConfig()})
	instance, err := service.StartInspect(context.Background(), tui.InspectPlan{
		SourceURL: "https://github.com/example/project.git",
	})
	if err != nil {
		t.Fatalf("StartInspect: %v", err)
	}

	select {
	case <-versionStarted:
	case <-time.After(2 * time.Second):
		t.Fatalf("timed out waiting for version preflight start")
	}
	if err := service.StopInspect(context.Background(), instance.ID); err != nil {
		t.Fatalf("StopInspect: %v", err)
	}

	select {
	case runErr := <-instance.Done:
		if runErr != nil {
			t.Fatalf("expected canceled preflight to complete cleanly, got %v", runErr)
		}
	case <-time.After(2 * time.Second):
		t.Fatalf("timed out waiting for inspect cancellation")
	}
	if got := service.session.inspectRuns[0].statusValue(); got != "stopped" {
		t.Fatalf("status = %q, want %q", got, "stopped")
	}
}

// TestTUIService_StopInspect_CancelsPreflightClone verifies stop cancels inspect before clone preflight begins.
func TestTUIService_StopInspect_CancelsPreflightClone(t *testing.T) {
	originalResolveRepoVersion := resolveRepoVersionForInspectStart
	originalResolveRepoSource := resolveRepoSourceForInspectStart
	originalGitMetadata := gitMetadataForInspectStart
	t.Cleanup(func() {
		resolveRepoVersionForInspectStart = originalResolveRepoVersion
		resolveRepoSourceForInspectStart = originalResolveRepoSource
		gitMetadataForInspectStart = originalGitMetadata
	})

	versionStarted := make(chan struct{})
	resolveRepoVersionForInspectStart = func(_ *tuiService, ctx context.Context, _, _, _ string) (tui.RepoVersionOptions, error) {
		close(versionStarted)
		<-ctx.Done()
		return tui.RepoVersionOptions{}, ctx.Err()
	}
	resolveRepoSourceForInspectStart = func(options repoSourceOptions) (repoSource, error) {
		t.Fatalf("resolveRepoSourceForInspectStart should not run before cancellation: %#v", options)
		return repoSource{}, nil
	}
	gitMetadataForInspectStart = func(context.Context, string) (string, string, error) {
		t.Fatalf("gitMetadataForInspectStart should not run before cancellation")
		return "", "", nil
	}

	service := newTUIService(&Runner{config: core.DefaultConfig()})
	instance, err := service.StartInspect(context.Background(), tui.InspectPlan{
		SourceURL: "https://github.com/example/project.git",
	})
	if err != nil {
		t.Fatalf("StartInspect: %v", err)
	}

	select {
	case <-versionStarted:
	case <-time.After(2 * time.Second):
		t.Fatalf("timed out waiting for version preflight start")
	}
	if err := service.StopInspect(context.Background(), instance.ID); err != nil {
		t.Fatalf("StopInspect: %v", err)
	}

	select {
	case runErr := <-instance.Done:
		if runErr != nil {
			t.Fatalf("expected canceled clone preflight to complete cleanly, got %v", runErr)
		}
	case <-time.After(2 * time.Second):
		t.Fatalf("timed out waiting for inspect cancellation")
	}
	if got := service.session.inspectRuns[0].statusValue(); got != "stopped" {
		t.Fatalf("status = %q, want %q", got, "stopped")
	}
}

// TestTUIService_StartDgraph_Uninitialized verifies guardrail errors for missing services.
func TestTUIService_StartDgraph_Uninitialized(t *testing.T) {
	var service *tuiService
	if err := service.StartDgraph(context.Background(), tui.DgraphStartOptions{}); err == nil {
		t.Fatalf("expected start dgraph error")
	}
}

// TestTUIService_StartMCP_Uninitialized verifies guardrail errors for missing services.
func TestTUIService_StartMCP_Uninitialized(t *testing.T) {
	var service *tuiService
	if _, err := service.StartMCP(context.Background(), tui.MCPOptions{}); err == nil {
		t.Fatalf("expected start mcp error")
	}
}

// TestTUIService_StartMCP_DuplicateEndpoint verifies duplicate in-session MCP starts are rejected.
func TestTUIService_StartMCP_DuplicateEndpoint(t *testing.T) {
	service := newTUIService(&Runner{config: core.Config{}})
	service.session.mcpInstances = []*mcpInstance{{
		ID:         "mcp-01",
		ListenAddr: ":8090",
		Endpoint:   "/mcp",
		errCh:      make(chan error, 1),
	}}
	_, err := service.StartMCP(context.Background(), tui.MCPOptions{
		ListenAddr: ":8090",
		Endpoint:   "/mcp",
	})
	if err == nil {
		t.Fatalf("expected duplicate endpoint error")
	}
	if !strings.Contains(err.Error(), "already running") {
		t.Fatalf("unexpected error: %v", err)
	}
}

// TestTUIService_ResolveRepoVersion_Uninitialized verifies guardrail errors for missing services.
func TestTUIService_ResolveRepoVersion_Uninitialized(t *testing.T) {
	var service *tuiService
	if _, err := service.ResolveRepoVersion(context.Background(), "https://github.com/charmbracelet/fang.git", "", ""); err == nil {
		t.Fatalf("expected resolve repo version error")
	}
}

// TestTUIService_ResolveSourceVersion_LocalNonGit verifies plain local directories skip Git selection metadata.
func TestTUIService_ResolveSourceVersion_LocalNonGit(t *testing.T) {
	repoRoot := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), []byte("module example.com/non-git\n\ngo 1.26.0\n"), 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n\nfunc main() {}\n"), 0o644); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	service := newTUIService(&Runner{config: core.Config{}})

	options, err := service.ResolveSourceVersion(context.Background(), tui.InspectPlan{
		SourceDir: repoRoot,
	})
	if err != nil {
		t.Fatalf("ResolveSourceVersion: %v", err)
	}
	if options.GitRepo {
		t.Fatalf("GitRepo = true, want false")
	}
	if options.RunID == "" {
		t.Fatalf("RunID is empty")
	}
}

// TestTUIService_ResolveSourceVersion_LocalGit verifies local Git sources expose branch/tag selection metadata without switching transport to remote.
func TestTUIService_ResolveSourceVersion_LocalGit(t *testing.T) {
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}

	repoRoot := t.TempDir()
	if _, err := runGit(context.Background(), repoRoot, "init", "-b", "main"); err != nil {
		t.Fatalf("git init: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "remote", "add", "origin", "https://github.com/charmbracelet/fang.git"); err != nil {
		t.Fatalf("git remote add origin: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), []byte("module github.com/charmbracelet/fang\n\ngo 1.26.0\n"), 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n\nfunc main() {}\n"), 0o644); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "go.mod", "main.go"); err != nil {
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "tag", "v0.1.0"); err != nil {
		t.Fatalf("git tag: %v", err)
	}

	service := newTUIService(&Runner{config: core.Config{}})
	options, err := service.ResolveSourceVersion(context.Background(), tui.InspectPlan{
		SourceDir: repoRoot,
	})
	if err != nil {
		t.Fatalf("ResolveSourceVersion: %v", err)
	}
	if !options.GitRepo {
		t.Fatalf("GitRepo = false, want true")
	}
	if options.DefaultBranch != "main" {
		t.Fatalf("DefaultBranch = %q, want %q", options.DefaultBranch, "main")
	}
	if !options.Versioned {
		t.Fatalf("Versioned = false, want true")
	}
	if len(options.BranchOptions) == 0 {
		t.Fatalf("expected branch options")
	}
}

// TestListRepoVersionOptions_ModulePrefixed verifies module-prefixed semver tags appear in version picker options.
func TestListRepoVersionOptions_ModulePrefixed(t *testing.T) {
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
	options, err := listRepoVersionOptions(context.Background(), repo, 10)
	if err != nil {
		t.Fatalf("listRepoVersionOptions: %v", err)
	}
	if len(options) < 2 {
		t.Fatalf("options len = %d, want at least 2", len(options))
	}
	if options[0].Version != "sub/v0.0.10" {
		t.Fatalf("option[0].Version = %q, want %q", options[0].Version, "sub/v0.0.10")
	}
	if options[1].Version != "sub/v0.0.9" {
		t.Fatalf("option[1].Version = %q, want %q", options[1].Version, "sub/v0.0.9")
	}
	if options[0].Hash == "" || options[0].Description == "" || options[0].Display == "" {
		t.Fatalf("expected populated option metadata, got %#v", options[0])
	}
	seen := map[string]struct{}{}
	for _, option := range options {
		seen[option.Version] = struct{}{}
	}
	if _, ok := seen["sub/v0.0.9"]; !ok {
		t.Fatalf("expected sub/v0.0.9 in options, got %#v", options)
	}
	if _, ok := seen["sub/v0.0.10"]; !ok {
		t.Fatalf("expected sub/v0.0.10 in options, got %#v", options)
	}
}

// TestListRepoVersionOptionsForRef_BranchScoped verifies branch-scoped version options only include tags reachable from that branch.
func TestListRepoVersionOptionsForRef_BranchScoped(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}

	repo := initGitRepo(t)
	if _, err := runGit(context.Background(), repo, "branch", "-M", "main"); err != nil {
		t.Fatalf("git branch -M main: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "v0.1.0"); err != nil {
		t.Fatalf("git tag v0.1.0: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "checkout", "-b", "feature"); err != nil {
		t.Fatalf("git checkout -b feature: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repo, "feature.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write feature.go: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "add", "feature.go"); err != nil {
		t.Fatalf("git add feature.go: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "commit", "-m", "feature"); err != nil {
		t.Fatalf("git commit feature: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "v0.2.0"); err != nil {
		t.Fatalf("git tag v0.2.0: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "checkout", "main"); err != nil {
		t.Fatalf("git checkout main: %v", err)
	}

	options, err := listRepoVersionOptionsForRef(context.Background(), repo, "main", 10)
	if err != nil {
		t.Fatalf("listRepoVersionOptionsForRef: %v", err)
	}
	if len(options) != 1 {
		t.Fatalf("options len = %d, want 1", len(options))
	}
	if options[0].Version != "v0.1.0" {
		t.Fatalf("option[0].Version = %q, want %q", options[0].Version, "v0.1.0")
	}
}

// TestListRepoCommitOptionsForRef_BranchScoped verifies branch-scoped commit options exclude commits from other branches.
func TestListRepoCommitOptionsForRef_BranchScoped(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}

	repo := initGitRepo(t)
	if _, err := runGit(context.Background(), repo, "branch", "-M", "main"); err != nil {
		t.Fatalf("git branch -M main: %v", err)
	}
	mainHead, err := runGit(context.Background(), repo, "rev-parse", "--short", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse main HEAD: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "checkout", "-b", "feature"); err != nil {
		t.Fatalf("git checkout -b feature: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repo, "feature.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write feature.go: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "add", "feature.go"); err != nil {
		t.Fatalf("git add feature.go: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "commit", "-m", "feature"); err != nil {
		t.Fatalf("git commit feature: %v", err)
	}
	featureHead, err := runGit(context.Background(), repo, "rev-parse", "--short", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse feature HEAD: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "checkout", "main"); err != nil {
		t.Fatalf("git checkout main: %v", err)
	}

	options, err := listRepoCommitOptionsForRef(context.Background(), repo, "main", 10)
	if err != nil {
		t.Fatalf("listRepoCommitOptionsForRef: %v", err)
	}
	if len(options) == 0 {
		t.Fatalf("expected at least one commit option")
	}
	if got := options[0].Hash; got != strings.TrimSpace(mainHead) {
		t.Fatalf("option[0].Hash = %q, want %q", got, strings.TrimSpace(mainHead))
	}
	for _, option := range options {
		if option.Hash == strings.TrimSpace(featureHead) {
			t.Fatalf("unexpected feature-branch commit %q in main-scoped options: %#v", featureHead, options)
		}
	}
}

// TestListRepoVersionOptionsForRef_RemoteBranchScoped verifies remote branch refs constrain reachable tags.
func TestListRepoVersionOptionsForRef_RemoteBranchScoped(t *testing.T) {
	t.Parallel()
	repoRoot := testRepoWithRemoteBranches(t)
	ctx := context.Background()
	mainHash, err := runGit(ctx, repoRoot, "rev-parse", "origin/main")
	if err != nil {
		t.Fatalf("git rev-parse origin/main: %v", err)
	}
	releaseHash, err := runGit(ctx, repoRoot, "rev-parse", "origin/release/v1")
	if err != nil {
		t.Fatalf("git rev-parse origin/release/v1: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "tag", "v0.1.0", strings.TrimSpace(mainHash)); err != nil {
		t.Fatalf("git tag v0.1.0: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "tag", "v0.2.0", strings.TrimSpace(releaseHash)); err != nil {
		t.Fatalf("git tag v0.2.0: %v", err)
	}

	mainOptions, err := listRepoVersionOptionsForRef(ctx, repoRoot, "main", 10)
	if err != nil {
		t.Fatalf("listRepoVersionOptionsForRef main: %v", err)
	}
	if len(mainOptions) != 1 || mainOptions[0].Version != "v0.1.0" {
		t.Fatalf("main options = %#v, want only v0.1.0", mainOptions)
	}

	releaseOptions, err := listRepoVersionOptionsForRef(ctx, repoRoot, "release/v1", 10)
	if err != nil {
		t.Fatalf("listRepoVersionOptionsForRef release/v1: %v", err)
	}
	if len(releaseOptions) != 2 {
		t.Fatalf("release options len = %d, want 2", len(releaseOptions))
	}
	if releaseOptions[0].Version != "v0.2.0" || releaseOptions[1].Version != "v0.1.0" {
		t.Fatalf("release options = %#v, want v0.2.0 then v0.1.0", releaseOptions)
	}
}

// TestListRepoCommitOptionsForRef_RemoteBranchScoped verifies remote branch refs constrain commit history.
func TestListRepoCommitOptionsForRef_RemoteBranchScoped(t *testing.T) {
	t.Parallel()
	repoRoot := testRepoWithRemoteBranches(t)
	ctx := context.Background()

	mainOptions, err := listRepoCommitOptionsForRef(ctx, repoRoot, "main", 10)
	if err != nil {
		t.Fatalf("listRepoCommitOptionsForRef main: %v", err)
	}
	if len(mainOptions) == 0 {
		t.Fatalf("expected main commit options")
	}
	if !strings.Contains(mainOptions[0].Display, "main commit") {
		t.Fatalf("main first display = %q, want main commit", mainOptions[0].Display)
	}
	for _, option := range mainOptions {
		if strings.Contains(option.Display, "release commit") {
			t.Fatalf("main options should not include release commit: %#v", mainOptions)
		}
	}

	releaseOptions, err := listRepoCommitOptionsForRef(ctx, repoRoot, "release/v1", 10)
	if err != nil {
		t.Fatalf("listRepoCommitOptionsForRef release/v1: %v", err)
	}
	if len(releaseOptions) < 2 {
		t.Fatalf("expected release branch to include branch tip and base commit, got %#v", releaseOptions)
	}
	if !strings.Contains(releaseOptions[0].Display, "release commit") {
		t.Fatalf("release first display = %q, want release commit", releaseOptions[0].Display)
	}
}

// TestBuildRepoModuleLatestOptions_Grouped verifies the latest semver tag is retained per module prefix.
func TestBuildRepoModuleLatestOptions_Grouped(t *testing.T) {
	t.Parallel()

	options := buildRepoModuleLatestOptions([]tui.RepoVersionOption{
		{
			Version:     "sub/v0.1.0",
			Hash:        "bbbbbbb",
			Description: "sub stable",
		},
		{
			Version:     "tools/v2.0.0",
			Hash:        "ccccccc",
			Description: "tools stable",
		},
		{
			Version:     "v1.2.3",
			Hash:        "aaaaaaa",
			Description: "root stable",
		},
		{
			Version:     "sub/v0.0.9",
			Hash:        "ddddddd",
			Description: "sub old",
		},
	})
	if len(options) != 3 {
		t.Fatalf("options len = %d, want 3", len(options))
	}
	if options[0].Module != "" || options[0].Version != "v1.2.3" {
		t.Fatalf("options[0] = %#v, want root v1.2.3", options[0])
	}
	if options[1].Module != "sub" || options[1].Version != "sub/v0.1.0" {
		t.Fatalf("options[1] = %#v, want sub/v0.1.0", options[1])
	}
	if options[2].Module != "tools" || options[2].Version != "tools/v2.0.0" {
		t.Fatalf("options[2] = %#v, want tools/v2.0.0", options[2])
	}
	for _, option := range options {
		if strings.TrimSpace(option.Display) == "" {
			t.Fatalf("expected populated display for %#v", option)
		}
	}
}

// TestTUIService_ResolveRepoVersion_ModuleLatestOptions verifies grouped module latest tags and versioned state for module-only repos.
func TestTUIService_ResolveRepoVersion_ModuleLatestOptions(t *testing.T) {
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}

	restore := stubHTTPTransport(t, http.StatusNotFound, "")
	defer restore()

	runID := "inspect-module-latest"
	tempBase := t.TempDir()
	repoRoot := filepath.Join(tempBase, "ingest", runID, "repo")
	if err := os.MkdirAll(repoRoot, 0o755); err != nil {
		t.Fatalf("mkdir repo root: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "init"); err != nil {
		t.Fatalf("git init: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "main.go"); err != nil {
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "branch", "-M", "master"); err != nil {
		t.Fatalf("git branch -M master: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "tag", "sub/v0.0.9"); err != nil {
		t.Fatalf("git tag sub/v0.0.9: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "tag", "sub/v0.1.0"); err != nil {
		t.Fatalf("git tag sub/v0.1.0: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "tag", "tools/v2.0.0"); err != nil {
		t.Fatalf("git tag tools/v2.0.0: %v", err)
	}
	state := tempRepoState{
		SourceURL:  "https://github.com/acme/project.git",
		ArtifactID: "github.com/acme/project",
		UpdatedAt:  time.Now().UTC(),
	}
	if err := writeTempRepoState(filepath.Join(tempBase, "ingest", runID, "state.json"), state); err != nil {
		t.Fatalf("write temp repo state: %v", err)
	}

	service := newTUIService(&Runner{
		config: core.Config{
			Ingest: core.IngestConfig{TempDir: tempBase},
		},
	})
	options, err := service.ResolveRepoVersion(context.Background(), "acme/project", runID, "")
	if err != nil {
		t.Fatalf("ResolveRepoVersion: %v", err)
	}
	if !options.Versioned {
		t.Fatalf("expected module-prefixed tags to enable versioned selection")
	}
	if options.DefaultBranch != "" {
		t.Fatalf("DefaultBranch = %q, want empty when no branch ref resolves", options.DefaultBranch)
	}
	if options.CurrentPackageVersion != "" {
		t.Fatalf("CurrentPackageVersion = %q, want empty for module-only repo", options.CurrentPackageVersion)
	}
	if options.LatestSemver != "tools/v2.0.0" {
		t.Fatalf("LatestSemver = %q, want %q", options.LatestSemver, "tools/v2.0.0")
	}
	if len(options.ModuleLatestOptions) != 2 {
		t.Fatalf("ModuleLatestOptions len = %d, want 2", len(options.ModuleLatestOptions))
	}
	if options.ModuleLatestOptions[0].Module != "sub" || options.ModuleLatestOptions[0].Version != "sub/v0.1.0" {
		t.Fatalf("ModuleLatestOptions[0] = %#v, want sub/v0.1.0", options.ModuleLatestOptions[0])
	}
	if options.ModuleLatestOptions[1].Module != "tools" || options.ModuleLatestOptions[1].Version != "tools/v2.0.0" {
		t.Fatalf("ModuleLatestOptions[1] = %#v, want tools/v2.0.0", options.ModuleLatestOptions[1])
	}
}

// TestTUIService_ResolveRepoVersion_CurrentPackageVersionAheadOfBranchHead verifies the picker exposes current-package-version semantics for root v2 modules.
func TestTUIService_ResolveRepoVersion_CurrentPackageVersionAheadOfBranchHead(t *testing.T) {
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}

	restore := stubHTTPTransport(t, http.StatusNotFound, "")
	defer restore()

	runID := "inspect-current-package-version"
	tempBase := t.TempDir()
	repoRoot := filepath.Join(tempBase, "ingest", runID, "repo")
	if err := os.MkdirAll(repoRoot, 0o755); err != nil {
		t.Fatalf("mkdir repo root: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "init", "-b", "main"); err != nil {
		t.Fatalf("git init: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), []byte("module charm.land/project/v2\n\ngo 1.26.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "go.mod", "main.go"); err != nil {
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "tag", "v2.0.0"); err != nil {
		t.Fatalf("git tag v2.0.0: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n\nconst dev = true\n"), 0o600); err != nil {
		t.Fatalf("rewrite main.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "main.go"); err != nil {
		t.Fatalf("git add updated main.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "dev"); err != nil {
		t.Fatalf("git commit dev: %v", err)
	}
	state := tempRepoState{
		SourceURL:  "https://github.com/acme/project.git",
		ArtifactID: "github.com/acme/project",
		UpdatedAt:  time.Now().UTC(),
	}
	if err := writeTempRepoState(filepath.Join(tempBase, "ingest", runID, "state.json"), state); err != nil {
		t.Fatalf("write temp repo state: %v", err)
	}

	service := newTUIService(&Runner{
		config: core.Config{
			Ingest: core.IngestConfig{TempDir: tempBase},
		},
	})
	options, err := service.ResolveRepoVersion(context.Background(), "acme/project", runID, "main")
	if err != nil {
		t.Fatalf("ResolveRepoVersion: %v", err)
	}
	if options.CurrentPackageVersion != "v2.0.0" {
		t.Fatalf("CurrentPackageVersion = %q, want v2.0.0", options.CurrentPackageVersion)
	}
	if options.BranchHeadRelation != tui.RepoVersionHeadRelationAhead {
		t.Fatalf("BranchHeadRelation = %q, want %q", options.BranchHeadRelation, tui.RepoVersionHeadRelationAhead)
	}
	if options.BranchHeadAhead != 1 {
		t.Fatalf("BranchHeadAhead = %d, want 1", options.BranchHeadAhead)
	}
	if options.BranchHeadBehind != 0 {
		t.Fatalf("BranchHeadBehind = %d, want 0", options.BranchHeadBehind)
	}
	if len(options.VersionOptions) == 0 || options.VersionOptions[0].Version != "v2.0.0" {
		t.Fatalf("expected v2.0.0 in version options, got %#v", options.VersionOptions)
	}
}

// TestTUIService_ResolveRepoVersion_ExplicitMissingBranch verifies explicit branch lookups stay strict when the branch is absent.
func TestTUIService_ResolveRepoVersion_ExplicitMissingBranch(t *testing.T) {
	t.Parallel()
	tempBase := t.TempDir()
	runID := "inspect-branch-missing"
	repoRoot := filepath.Join(tempBase, "ingest", runID, "repo")
	if _, err := runGit(context.Background(), tempBase, "init", repoRoot); err != nil {
		t.Fatalf("git init: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "main.go"); err != nil {
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit: %v", err)
	}
	state := tempRepoState{
		SourceURL:  "https://github.com/acme/project.git",
		ArtifactID: "github.com/acme/project",
		UpdatedAt:  time.Now().UTC(),
	}
	if err := writeTempRepoState(filepath.Join(tempBase, "ingest", runID, "state.json"), state); err != nil {
		t.Fatalf("write temp repo state: %v", err)
	}
	service := newTUIService(&Runner{
		config: core.Config{
			Ingest: core.IngestConfig{TempDir: tempBase},
		},
	})
	if _, err := service.ResolveRepoVersion(context.Background(), "acme/project", runID, "release/does-not-exist"); err == nil {
		t.Fatalf("expected explicit missing branch to fail")
	}
}

// TestTUIService_SearchContext_Uninitialized verifies guardrail errors for missing services.
func TestTUIService_SearchContext_Uninitialized(t *testing.T) {
	var service *tuiService
	cases := []struct {
		name string
		run  func() error
	}{
		{
			name: "graph_list",
			run: func() error {
				_, err := service.GraphList(context.Background())
				return err
			},
		},
		{
			name: "search_graph",
			run: func() error {
				_, err := service.SearchGraph(context.Background(), tui.SearchRequest{})
				return err
			},
		},
		{
			name: "artifact_list",
			run: func() error {
				_, err := service.ArtifactList(context.Background(), tui.ArtifactListRequest{})
				return err
			},
		},
		{
			name: "artifact_overview",
			run: func() error {
				_, err := service.ArtifactOverview(context.Background(), tui.ArtifactOverviewRequest{})
				return err
			},
		},
		{
			name: "node_full",
			run: func() error {
				_, err := service.NodeFull(context.Background(), tui.NodeFullRequest{})
				return err
			},
		},
		{
			name: "refs_find",
			run: func() error {
				_, err := service.RefsFind(context.Background(), tui.RefsFindRequest{})
				return err
			},
		},
		{
			name: "graph_nav",
			run: func() error {
				_, err := service.GraphNav(context.Background(), tui.GraphNavRequest{})
				return err
			},
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if err := tc.run(); err == nil {
				t.Fatalf("expected %s error", tc.name)
			}
		})
	}
	if _, err := service.SearchContext(context.Background(), tui.SearchRequest{}); err == nil {
		t.Fatalf("expected search context error")
	}
}

// TestArtifactListItemsToTUI_PreservesEnrichmentMode verifies artifact list rows keep enrichment mode for explorer rendering.
func TestArtifactListItemsToTUI_PreservesEnrichmentMode(t *testing.T) {
	t.Parallel()

	rows := artifactListItemsToTUI("local", []repoListItem{{
		ArtifactRef:      "github.com/acme/project@main",
		Branch:           "main",
		LatestTag:        "v1.2.3",
		LatestRelease:    "v1.2.4",
		EnrichmentMode:   core.EnrichmentModeEmbeddingsOnly,
		EnrichmentStatus: string(core.EnrichmentStatusComplete),
		SummaryAvailable: false,
		ProcessedAt:      "2026-03-27T20:00:00Z",
		Source:           "artifact.Metadata",
	}})
	if len(rows) != 1 {
		t.Fatalf("len(rows) = %d, want 1", len(rows))
	}
	if rows[0].EnrichmentMode != core.EnrichmentModeEmbeddingsOnly {
		t.Fatalf("EnrichmentMode = %q, want embeddings_only", rows[0].EnrichmentMode)
	}
	if rows[0].EnrichmentStatus != string(core.EnrichmentStatusComplete) {
		t.Fatalf("EnrichmentStatus = %q, want complete", rows[0].EnrichmentStatus)
	}
}

// TestTUIService_ChatCompletion_Uninitialized verifies guardrail errors for missing services.
func TestTUIService_ChatCompletion_Uninitialized(t *testing.T) {
	var service *tuiService
	if _, err := service.ChatCompletion(context.Background(), tui.ChatRequest{}); err == nil {
		t.Fatalf("expected chat completion error")
	}
}

// TestTUIService_MCPChatCompletion_Uninitialized verifies guardrail errors for missing services.
func TestTUIService_MCPChatCompletion_Uninitialized(t *testing.T) {
	var service *tuiService
	if _, err := service.MCPChatCompletion(context.Background(), tui.MCPChatRequest{}); err == nil {
		t.Fatalf("expected mcp chat completion error")
	}
}

// TestTUIService_StartInspect_Uninitialized verifies guardrail errors for missing services.
func TestTUIService_StartInspect_Uninitialized(t *testing.T) {
	var service *tuiService
	if _, err := service.StartInspect(context.Background(), tui.InspectPlan{}); err == nil {
		t.Fatalf("expected start inspect error")
	}
}

// TestTruncateForLog verifies preview truncation semantics.
func TestTruncateForLog(t *testing.T) {
	value := truncateForLog("line one\nline two", 64)
	if !strings.Contains(value, "\\n") {
		t.Fatalf("expected newline escape, got %q", value)
	}
	truncated := truncateForLog("line one\nline two", 8)
	if !strings.HasSuffix(truncated, "...") {
		t.Fatalf("expected ellipsis suffix, got %q", truncated)
	}
}

// TestTruncateMCPToolOutput_TokenBudget verifies MCP tool output truncation respects token limits.
func TestTruncateMCPToolOutput_TokenBudget(t *testing.T) {
	full := strings.TrimSpace(strings.Repeat("alpha beta gamma delta epsilon zeta eta theta iota kappa ", 80))
	fullTokens, err := mcpToolTokenCounter.countTokens(full)
	if err != nil {
		t.Skipf("token counter unavailable: %v", err)
	}
	if fullTokens <= 64 {
		t.Fatalf("test fixture unexpectedly small (%d tokens)", fullTokens)
	}
	truncated := truncateMCPToolOutput(full, 64)
	if truncated == full {
		t.Fatalf("expected truncation for oversized payload")
	}
	if !strings.HasSuffix(truncated, "…") {
		t.Fatalf("expected ellipsis suffix, got %q", truncated)
	}
	truncatedTokens, err := mcpToolTokenCounter.countTokens(truncated)
	if err != nil {
		t.Fatalf("count truncated tokens: %v", err)
	}
	if truncatedTokens > 64 {
		t.Fatalf("truncated token count = %d, want <= 64", truncatedTokens)
	}
}

// TestTruncateMCPToolOutput_NoBudget verifies non-positive budgets keep trimmed payload text.
func TestTruncateMCPToolOutput_NoBudget(t *testing.T) {
	if got := truncateMCPToolOutput("  hello  ", 0); got != "hello" {
		t.Fatalf("truncateMCPToolOutput no budget = %q, want %q", got, "hello")
	}
}

// TestMCPBaseURL verifies MCP endpoint URL normalization.
func TestMCPBaseURL(t *testing.T) {
	if got := mcpBaseURL(":8090", "/mcp"); got != "http://127.0.0.1:8090/mcp" {
		t.Fatalf("mcpBaseURL = %q", got)
	}
	if got := mcpBaseURL("localhost:8090", "mcp"); got != "http://localhost:8090/mcp" {
		t.Fatalf("mcpBaseURL = %q", got)
	}
}

// TestNewTUIService_AttachesReachableRuntimeMCPInstances verifies startup attaches runtime MCP entries that pass readiness probes.
func TestNewTUIService_AttachesReachableRuntimeMCPInstances(t *testing.T) {
	projectRoot := t.TempDir()
	logPath := filepath.Join(projectRoot, ".hylla", "logs", "hylla.log")
	config := core.Config{
		CLI: core.CLIConfig{
			LogFile: logPath,
		},
		Meta: core.ConfigMeta{
			ConfigPath: filepath.Join(projectRoot, ".hylla", "config.toml"),
		},
	}
	if err := os.MkdirAll(filepath.Dir(logPath), 0o755); err != nil {
		t.Fatalf("mkdir log path: %v", err)
	}
	if err := os.WriteFile(logPath, []byte("aggregate log line\n"), 0o600); err != nil {
		t.Fatalf("write aggregate log file: %v", err)
	}
	processLogPath, err := resolveProcessLogFilePath(logPath, "mcp-09")
	if err != nil {
		t.Fatalf("resolveProcessLogFilePath: %v", err)
	}
	if err := os.MkdirAll(filepath.Dir(processLogPath), 0o755); err != nil {
		t.Fatalf("mkdir process log path: %v", err)
	}
	registryPath, err := mcpRuntimeRegistryPathForConfig(config)
	if err != nil {
		t.Fatalf("mcpRuntimeRegistryPathForConfig: %v", err)
	}
	startedAt := nowForTest(t).Add(-5 * time.Minute)
	entry := mcpRuntimeRegistryInstance{
		ID:         "mcp-09",
		PID:        4242,
		ListenAddr: ":8090",
		Endpoint:   "/mcp",
		GraphRefs:  []string{"local", "alt", "local"},
		Status:     "running",
		StartedAt:  startedAt,
		UpdatedAt:  startedAt,
	}
	registry := mcpRuntimeRegistry{
		Version:   mcpRuntimeRegistryVersion,
		UpdatedAt: startedAt,
		Instances: map[string]mcpRuntimeRegistryInstance{
			mcpRuntimeRegistryKey(entry.ListenAddr, entry.Endpoint): entry,
		},
	}
	if err := writeMCPRuntimeRegistry(registryPath, registry); err != nil {
		t.Fatalf("writeMCPRuntimeRegistry: %v", err)
	}

	originalFactory := newMCPToolClient
	t.Cleanup(func() { newMCPToolClient = originalFactory })
	probedURLs := []string{}
	newMCPToolClient = func(baseURL string) (mcpToolClient, error) {
		probedURLs = append(probedURLs, baseURL)
		return &stubMCPClient{
			initResult:      &mcp.InitializeResult{},
			listToolsResult: &mcp.ListToolsResult{},
		}, nil
	}

	service := newTUIService(&Runner{config: config})
	if len(probedURLs) == 0 {
		t.Fatalf("expected at least one readiness probe")
	}
	for _, probedURL := range probedURLs {
		if probedURL != "http://127.0.0.1:8090/mcp" {
			t.Fatalf("probed URL = %q, want %q", probedURL, "http://127.0.0.1:8090/mcp")
		}
	}
	if len(service.session.mcpInstances) != 1 {
		t.Fatalf("mcpInstances length = %d, want 1", len(service.session.mcpInstances))
	}
	instance := service.session.mcpInstances[0]
	if instance == nil {
		t.Fatalf("expected attached instance")
	}
	if instance.Managed {
		t.Fatalf("expected attached instance to be externally managed")
	}
	if instance.ID != "mcp-09" {
		t.Fatalf("instance ID = %q, want %q", instance.ID, "mcp-09")
	}
	if instance.PID != 4242 {
		t.Fatalf("instance PID = %d, want %d", instance.PID, 4242)
	}
	if instance.ListenAddr != ":8090" {
		t.Fatalf("listen addr = %q, want %q", instance.ListenAddr, ":8090")
	}
	if instance.Endpoint != "/mcp" {
		t.Fatalf("endpoint = %q, want %q", instance.Endpoint, "/mcp")
	}
	if instance.StatusHint != "running" {
		t.Fatalf("status hint = %q, want %q", instance.StatusHint, "running")
	}
	if got := strings.Join(instance.Options.GraphRefs, ","); got != "local,alt" {
		t.Fatalf("graph refs = %q, want %q", got, "local,alt")
	}
	if instance.Logs == nil {
		t.Fatalf("expected attached instance logs buffer")
	}
	if !strings.Contains(instance.Logs.String(), "aggregate log line") {
		t.Fatalf("expected attached logs to bootstrap from aggregate log content, got %q", instance.Logs.String())
	}
	if !instance.Logs.ConsumeChanged() {
		t.Fatalf("expected initial aggregate-backed log load to report a change")
	}
	if err := os.MkdirAll(filepath.Dir(processLogPath), 0o755); err != nil {
		t.Fatalf("mkdir process log path: %v", err)
	}
	if err := os.WriteFile(processLogPath, []byte("attach test log line\nsecond runtime line\n"), 0o600); err != nil {
		t.Fatalf("write process log file: %v", err)
	}
	if !instance.Logs.ConsumeChanged() {
		t.Fatalf("expected file-backed attached logs to refresh after process log file appears")
	}
	if !strings.Contains(instance.Logs.String(), "attach test log line") {
		t.Fatalf("expected attached logs to include file-backed content, got %q", instance.Logs.String())
	}
	if !strings.Contains(instance.Logs.String(), "second runtime line") {
		t.Fatalf("expected attached logs to include refreshed content, got %q", instance.Logs.String())
	}
	mcpInstances := service.MCPInstances()
	if len(mcpInstances) != 1 {
		t.Fatalf("MCPInstances length = %d, want 1", len(mcpInstances))
	}
	if mcpInstances[0].LogFilePath != processLogPath {
		t.Fatalf("attached mcp log file path = %q, want %q", mcpInstances[0].LogFilePath, processLogPath)
	}
	if service.session.nextMCPID != 9 {
		t.Fatalf("nextMCPID = %d, want %d", service.session.nextMCPID, 9)
	}
}

// TestNewTUIService_AttachesRuntimeMCPTaskProgress verifies attached external MCP instances update external ingest rows from task notifications.
func TestNewTUIService_AttachesRuntimeMCPTaskProgress(t *testing.T) {
	projectRoot := t.TempDir()
	logPath := filepath.Join(projectRoot, ".hylla", "logs", "hylla.log")
	config := core.Config{
		CLI: core.CLIConfig{
			LogFile: logPath,
		},
		Meta: core.ConfigMeta{
			ConfigPath: filepath.Join(projectRoot, ".hylla", "config.toml"),
		},
	}
	if err := os.MkdirAll(filepath.Dir(logPath), 0o755); err != nil {
		t.Fatalf("mkdir log path: %v", err)
	}
	registryPath, err := mcpRuntimeRegistryPathForConfig(config)
	if err != nil {
		t.Fatalf("mcpRuntimeRegistryPathForConfig: %v", err)
	}
	startedAt := nowForTest(t).Add(-5 * time.Minute)
	mcpEntry := mcpRuntimeRegistryInstance{
		ID:         "mcp-09",
		PID:        4242,
		ListenAddr: ":8090",
		Endpoint:   "/mcp",
		GraphRefs:  []string{"local"},
		Status:     "running",
		StartedAt:  startedAt,
		UpdatedAt:  startedAt,
	}
	mcpRegistry := mcpRuntimeRegistry{
		Version:   mcpRuntimeRegistryVersion,
		UpdatedAt: startedAt,
		Instances: map[string]mcpRuntimeRegistryInstance{
			mcpRuntimeRegistryKey(mcpEntry.ListenAddr, mcpEntry.Endpoint): mcpEntry,
		},
	}
	if err := writeMCPRuntimeRegistry(registryPath, mcpRegistry); err != nil {
		t.Fatalf("writeMCPRuntimeRegistry: %v", err)
	}
	inspectRegistryPath, err := inspectRuntimeRegistryPathForConfig(config)
	if err != nil {
		t.Fatalf("inspectRuntimeRegistryPathForConfig: %v", err)
	}
	inspectEntry := inspectRuntimeRegistryInstance{
		ID:        "inspect-task-01",
		PID:       5150,
		Kind:      "inspect",
		Title:     "Ingest github.com/evanmschultz/hylla",
		Status:    "running",
		RunID:     "inspect-update-1",
		TaskID:    "task-123",
		StartedAt: startedAt,
	}
	inspectRegistry := inspectRuntimeRegistry{
		Version:   inspectRuntimeRegistryVersion,
		UpdatedAt: startedAt,
		Instances: map[string]inspectRuntimeRegistryInstance{
			inspectEntry.ID: inspectEntry,
		},
	}
	if err := writeInspectRuntimeRegistry(inspectRegistryPath, inspectRegistry); err != nil {
		t.Fatalf("writeInspectRuntimeRegistry: %v", err)
	}

	originalFactory := newMCPToolClient
	t.Cleanup(func() { newMCPToolClient = originalFactory })
	newMCPToolClient = func(baseURL string) (mcpToolClient, error) {
		return &stubMCPClient{
			initResult:      &mcp.InitializeResult{},
			listToolsResult: &mcp.ListToolsResult{},
		}, nil
	}

	notifyFactory := newMCPNotificationClient
	t.Cleanup(func() { newMCPNotificationClient = notifyFactory })
	notificationClient := &stubMCPClient{}
	newMCPNotificationClient = func(_ string) (mcpNotificationClient, error) {
		return notificationClient, nil
	}

	service := newTUIService(&Runner{config: config})
	if notificationClient.notifyHandler == nil {
		t.Fatalf("expected notification handler to be registered")
	}
	payload := map[string]any{
		"task_id":  "task-123",
		"status":   "running",
		"progress": 7,
		"total":    10,
		"message":  "embeddings 7/10",
	}
	raw, err := json.Marshal(payload)
	if err != nil {
		t.Fatalf("Marshal: %v", err)
	}
	var params mcp.NotificationParams
	if err := json.Unmarshal(raw, &params); err != nil {
		t.Fatalf("Unmarshal notification params: %v", err)
	}
	notificationClient.notifyHandler(mcp.JSONRPCNotification{
		JSONRPC: mcp.JSONRPC_VERSION,
		Notification: mcp.Notification{
			Method: "hylla.task.progress",
			Params: params,
		},
	})
	instances := service.InspectInstances()
	if len(instances) != 1 {
		t.Fatalf("InspectInstances length = %d, want 1", len(instances))
	}
	if instances[0].Status != "running • 7/10 • embeddings 7/10" {
		t.Fatalf("row status = %q, want %q", instances[0].Status, "running • 7/10 • embeddings 7/10")
	}
}

// TestNewTUIService_AttachSkipsUnreachableRuntimeMCPInstances verifies unreachable runtime MCP entries are not attached at startup.
func TestNewTUIService_AttachSkipsUnreachableRuntimeMCPInstances(t *testing.T) {
	projectRoot := t.TempDir()
	config := core.Config{
		Meta: core.ConfigMeta{
			ConfigPath: filepath.Join(projectRoot, ".hylla", "config.toml"),
		},
	}
	registryPath, err := mcpRuntimeRegistryPathForConfig(config)
	if err != nil {
		t.Fatalf("mcpRuntimeRegistryPathForConfig: %v", err)
	}
	startedAt := nowForTest(t).Add(-5 * time.Minute)
	entry := mcpRuntimeRegistryInstance{
		ID:         "mcp-11",
		PID:        1111,
		ListenAddr: ":8091",
		Endpoint:   "/mcp",
		GraphRefs:  []string{"local"},
		Status:     "running",
		StartedAt:  startedAt,
		UpdatedAt:  startedAt,
	}
	registry := mcpRuntimeRegistry{
		Version:   mcpRuntimeRegistryVersion,
		UpdatedAt: startedAt,
		Instances: map[string]mcpRuntimeRegistryInstance{
			mcpRuntimeRegistryKey(entry.ListenAddr, entry.Endpoint): entry,
		},
	}
	if err := writeMCPRuntimeRegistry(registryPath, registry); err != nil {
		t.Fatalf("writeMCPRuntimeRegistry: %v", err)
	}

	originalReachable := isRuntimeMCPBaseURLReachable
	originalAlive := isRuntimeProcessAlive
	t.Cleanup(func() {
		isRuntimeMCPBaseURLReachable = originalReachable
		isRuntimeProcessAlive = originalAlive
	})
	isRuntimeMCPBaseURLReachable = func(string) bool { return false }
	isRuntimeProcessAlive = func(int) bool { return false }

	service := newTUIService(&Runner{config: config})
	if len(service.session.mcpInstances) != 0 {
		t.Fatalf("mcpInstances length = %d, want 0", len(service.session.mcpInstances))
	}
	if service.session.nextMCPID != 0 {
		t.Fatalf("nextMCPID = %d, want %d", service.session.nextMCPID, 0)
	}
	registry, err = loadMCPRuntimeRegistry(registryPath)
	if err != nil {
		t.Fatalf("loadMCPRuntimeRegistry after attach: %v", err)
	}
	if len(registry.Instances) != 0 {
		t.Fatalf("runtime registry still has %d entries, want 0", len(registry.Instances))
	}
}

// TestSeedLogBufferFromFileTail verifies attached log bootstrap reads trailing file bytes.
func TestSeedLogBufferFromFileTail(t *testing.T) {
	dir := t.TempDir()
	logPath := filepath.Join(dir, "hylla.log")
	content := strings.Repeat("0123456789", 20)
	if err := os.WriteFile(logPath, []byte(content), 0o600); err != nil {
		t.Fatalf("write log file: %v", err)
	}
	buffer := newLogBuffer(2000)
	if err := seedLogBufferFromFileTail(buffer, logPath, 25); err != nil {
		t.Fatalf("seedLogBufferFromFileTail: %v", err)
	}
	got := buffer.String()
	want := content[len(content)-25:]
	if got != want {
		t.Fatalf("tail bootstrap = %q, want %q", got, want)
	}
}

// TestFlattenMCPToolResult verifies text extraction from tool results.
func TestFlattenMCPToolResult(t *testing.T) {
	result := &mcp.CallToolResult{
		Content: []mcp.Content{
			mcp.NewTextContent("hello"),
		},
	}
	got := flattenMCPToolResult(result)
	if got != "hello" {
		t.Fatalf("flattenMCPToolResult = %q, want %q", got, "hello")
	}
}

// TestNormalizedGraphRefs verifies graph fallback selection behavior.
func TestNormalizedGraphRefs(t *testing.T) {
	got := normalizedGraphRefs([]string{"local", "local", "alt"}, "fallback")
	if strings.Join(got, ",") != "local,alt" {
		t.Fatalf("normalizedGraphRefs = %#v", got)
	}
	got = normalizedGraphRefs(nil, "fallback")
	if len(got) != 1 || got[0] != "fallback" {
		t.Fatalf("normalizedGraphRefs fallback = %#v", got)
	}
}

// TestCanonicalDgraphAddrKey verifies loopback aliases resolve to a stable address key.
func TestCanonicalDgraphAddrKey(t *testing.T) {
	localhost := canonicalDgraphAddrKey("localhost:9080")
	if localhost == "" {
		t.Fatalf("expected canonical key for localhost")
	}
	if got := canonicalDgraphAddrKey("127.0.0.1:9080"); got != localhost {
		t.Fatalf("canonical loopback key mismatch: %q vs %q", got, localhost)
	}
	if got := canonicalDgraphAddrKey("dgraph://0.0.0.0:9080"); got != localhost {
		t.Fatalf("canonical docker host key mismatch: %q vs %q", got, localhost)
	}
	if got := canonicalDgraphAddrKey("not-an-addr"); got != "" {
		t.Fatalf("expected empty key for invalid addr, got %q", got)
	}
}

// TestPreferredDgraphGraphRefForAddr verifies canonical graph-ref preference ordering by address.
func TestPreferredDgraphGraphRefForAddr(t *testing.T) {
	config := core.Config{
		Dgraph: core.DgraphConfig{Addr: "localhost:9080"},
		MCP:    core.MCPConfig{DefaultGraph: "local"},
		Graphs: core.GraphRegistry{
			"local":        {Backend: "dgraph", Addr: "localhost:9080"},
			"hylla-dgraph": {Backend: "dgraph", Addr: "localhost:9080"},
			"alt":          {Backend: "dgraph", Addr: "localhost:9180"},
		},
	}
	if got := preferredDgraphGraphRefForAddr(config, "127.0.0.1:9080", "hylla-dgraph"); got != "local" {
		t.Fatalf("preferred graph ref = %q, want %q", got, "local")
	}
	if got := preferredDgraphGraphRefForAddr(config, "localhost:9180", "hylla-dgraph-alt"); got != "alt" {
		t.Fatalf("preferred graph ref = %q, want %q", got, "alt")
	}
	if got := preferredDgraphGraphRefForAddr(config, "localhost:9999", "hylla-dgraph-extra"); got != "hylla-dgraph-extra" {
		t.Fatalf("preferred fallback graph ref = %q, want %q", got, "hylla-dgraph-extra")
	}
	if got := preferredDgraphGraphRefForAddr(config, "localhost:9999", ""); got != "" {
		t.Fatalf("preferred graph ref with empty fallback = %q, want empty", got)
	}
}

// TestHasConfiguredDgraphAddr verifies configured Dgraph-address detection.
func TestHasConfiguredDgraphAddr(t *testing.T) {
	if !hasConfiguredDgraphAddr(core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}}) {
		t.Fatalf("expected configured address for dgraph.addr")
	}
	if hasConfiguredDgraphAddr(core.Config{Dgraph: core.DgraphConfig{Addr: ""}}) {
		t.Fatalf("expected no configured address for empty config")
	}
}

// TestCanonicalMCPGraphRefs verifies selected MCP graph refs are normalized to stable keys.
func TestCanonicalMCPGraphRefs(t *testing.T) {
	service := newTUIService(&Runner{
		config: core.Config{
			Dgraph: core.DgraphConfig{Addr: "localhost:9080"},
			Graphs: core.GraphRegistry{
				"local":        {Backend: "dgraph", Addr: "localhost:9080"},
				"hylla-dgraph": {Backend: "dgraph", Addr: "localhost:9080"},
				"alt":          {Backend: "dgraph", Addr: "localhost:9180"},
			},
		},
	})
	got := service.canonicalMCPGraphRefs([]string{"hylla-dgraph", "alt", "local"})
	if strings.Join(got, ",") != "local,alt" {
		t.Fatalf("canonicalMCPGraphRefs = %#v", got)
	}
}

// TestDedupeStringList verifies value deduplication and trimming.
func TestDedupeStringList(t *testing.T) {
	got := dedupeStringList([]string{" a ", "a", "b", ""})
	if strings.Join(got, ",") != "a,b" {
		t.Fatalf("dedupeStringList = %#v", got)
	}
}

// TestInitializeMCPClient_Nil verifies nil client guardrails.
func TestInitializeMCPClient_Nil(t *testing.T) {
	if err := initializeMCPClient(context.Background(), nil); err == nil {
		t.Fatalf("expected nil client error")
	}
}

// TestWaitForMCPServerReady_RetriesUntilReady verifies startup readiness probes retry transient handshake failures.
func TestWaitForMCPServerReady_RetriesUntilReady(t *testing.T) {
	originalFactory := newMCPToolClient
	t.Cleanup(func() { newMCPToolClient = originalFactory })
	attempts := 0
	newMCPToolClient = func(_ string) (mcpToolClient, error) {
		attempts++
		if attempts < 3 {
			return &stubMCPClient{initErr: fmt.Errorf("not ready")}, nil
		}
		return &stubMCPClient{
			initResult: &mcp.InitializeResult{},
			listToolsResult: &mcp.ListToolsResult{
				Tools: []mcp.Tool{{Name: "hylla.graph.list"}},
			},
		}, nil
	}
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	if err := waitForMCPServerReady(ctx, "mcp-01", "http://127.0.0.1:8090/mcp", make(chan error, 1)); err != nil {
		t.Fatalf("waitForMCPServerReady: %v", err)
	}
	if attempts < 3 {
		t.Fatalf("expected readiness retries, got %d attempt(s)", attempts)
	}
}

// TestWaitForMCPServerReady_ServerExit verifies readiness probing reports early server exit.
func TestWaitForMCPServerReady_ServerExit(t *testing.T) {
	originalFactory := newMCPToolClient
	t.Cleanup(func() { newMCPToolClient = originalFactory })
	newMCPToolClient = func(_ string) (mcpToolClient, error) {
		return &stubMCPClient{initErr: fmt.Errorf("not ready")}, nil
	}
	errCh := make(chan error, 1)
	errCh <- fmt.Errorf("synthetic exit")
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	err := waitForMCPServerReady(ctx, "mcp-01", "http://127.0.0.1:8090/mcp", errCh)
	if err == nil {
		t.Fatalf("expected readiness error")
	}
	if !strings.Contains(strings.ToLower(err.Error()), "exited before readiness") {
		t.Fatalf("unexpected readiness error: %v", err)
	}
}

// TestOpenMCPToolSessions_RetryHandshake verifies chat MCP session discovery retries transient initialize failures.
func TestOpenMCPToolSessions_RetryHandshake(t *testing.T) {
	service := newTUIService(&Runner{config: core.DefaultConfig()})
	service.session.mcpInstances = []*mcpInstance{
		{
			ID:         "mcp-01",
			ListenAddr: ":8090",
			Endpoint:   "/mcp",
			errCh:      make(chan error, 1),
		},
	}
	originalFactory := newMCPToolClient
	t.Cleanup(func() { newMCPToolClient = originalFactory })
	attempts := 0
	newMCPToolClient = func(_ string) (mcpToolClient, error) {
		attempts++
		if attempts == 1 {
			return &stubMCPClient{initErr: fmt.Errorf("warming up")}, nil
		}
		return &stubMCPClient{
			initResult: &mcp.InitializeResult{},
			listToolsResult: &mcp.ListToolsResult{
				Tools: []mcp.Tool{{Name: "hylla.graph.list"}},
			},
		}, nil
	}
	ctx, cancel := context.WithTimeout(context.Background(), 4*time.Second)
	defer cancel()
	sessions, err := service.openMCPToolSessions(ctx, []string{"mcp-01"})
	if err != nil {
		t.Fatalf("openMCPToolSessions: %v", err)
	}
	t.Cleanup(func() { closeMCPToolSessions(sessions) })
	if attempts < 2 {
		t.Fatalf("expected retry attempts, got %d", attempts)
	}
	session := sessions["mcp-01"]
	if session == nil {
		t.Fatalf("expected mcp-01 session")
	}
	if _, ok := session.Tools["hylla.graph.list"]; !ok {
		t.Fatalf("expected discovered hylla.graph.list tool")
	}
}

// TestCollectMCPToolContext_Success verifies MCP keyword and follow-up context aggregation.
func TestCollectMCPToolContext_Success(t *testing.T) {
	service := newTUIService(&Runner{
		config: core.Config{
			MCP: core.MCPConfig{DefaultGraph: "local"},
		},
	})
	service.session = &tuiSession{
		runner: service.runner,
		mcpInstances: []*mcpInstance{
			{
				ID:         "mcp-01",
				ListenAddr: ":8090",
				Endpoint:   "/mcp",
				Options: mcpOptions{
					GraphRefs: []string{"local"},
				},
				errCh: make(chan error, 1),
			},
		},
	}
	stub := &stubMCPClient{
		initResult: &mcp.InitializeResult{},
		callResults: []*mcp.CallToolResult{
			{
				Content: []mcp.Content{
					mcp.NewTextContent(`{"graph_ref":"local","results":[{"id":"github.com/example/repo/Foo","artifact_ref":"github.com/example/repo@main","file_path":"main.go","node_type":"block"}]}`),
				},
			},
			{
				Content: []mcp.Content{
					mcp.NewTextContent(`{"graph_ref":"local","response":{"node":{"id":"github.com/example/repo/Foo"}}}`),
				},
			},
			{
				Content: []mcp.Content{
					mcp.NewTextContent(`{"graph_ref":"local","response":{"repo":"github.com/example/repo@main"}}`),
				},
			},
		},
	}
	originalFactory := newMCPToolClient
	newMCPToolClient = func(_ string) (mcpToolClient, error) {
		return stub, nil
	}
	t.Cleanup(func() { newMCPToolClient = originalFactory })

	contextText, err := service.collectMCPToolContext(context.Background(), []string{"mcp-01"}, "hello")
	if err != nil {
		t.Fatalf("collectMCPToolContext: %v", err)
	}
	if !strings.Contains(contextText, "MCP mcp-01") {
		t.Fatalf("expected instance label in context: %q", contextText)
	}
	if !strings.Contains(contextText, "main.go") {
		t.Fatalf("expected tool result content in context: %q", contextText)
	}
	if !strings.Contains(contextText, "tool=hylla.search.keyword") {
		t.Fatalf("expected keyword section in context: %q", contextText)
	}
	if !strings.Contains(contextText, "tool=hylla.node.full") {
		t.Fatalf("expected node.full section in context: %q", contextText)
	}
	if !strings.Contains(contextText, "tool=hylla.artifact.overview") {
		t.Fatalf("expected repo.overview section in context: %q", contextText)
	}
	if len(stub.calls) != 3 {
		t.Fatalf("call count = %d, want 3", len(stub.calls))
	}
	if got := stub.calls[0].Params.Name; got != "hylla.search.keyword" {
		t.Fatalf("first tool call = %q, want %q", got, "hylla.search.keyword")
	}
	if got := stub.calls[1].Params.Name; got != "hylla.node.full" {
		t.Fatalf("second tool call = %q, want %q", got, "hylla.node.full")
	}
	if got := stub.calls[2].Params.Name; got != "hylla.artifact.overview" {
		t.Fatalf("third tool call = %q, want %q", got, "hylla.artifact.overview")
	}
}

// TestCollectMCPToolContext_StoppedInstance verifies selection errors for stopped instances.
func TestCollectMCPToolContext_StoppedInstance(t *testing.T) {
	service := newTUIService(&Runner{config: core.Config{}})
	service.session = &tuiSession{
		runner: service.runner,
		mcpInstances: []*mcpInstance{
			{
				ID:       "mcp-02",
				stopOnce: true,
				errCh:    make(chan error, 1),
			},
		},
	}
	if _, err := service.collectMCPToolContext(context.Background(), []string{"mcp-02"}, "hello"); err == nil {
		t.Fatalf("expected stopped instance error")
	}
}

// TestMCPChatCompletion_NoInstanceIDs verifies request validation.
func TestMCPChatCompletion_NoInstanceIDs(t *testing.T) {
	service := newTUIService(&Runner{config: core.Config{}})
	service.session = &tuiSession{runner: service.runner}
	_, err := service.MCPChatCompletion(context.Background(), tui.MCPChatRequest{
		Query: "hello",
	})
	if err == nil {
		t.Fatalf("expected validation error")
	}
}

// TestRunPlannerCompletion_StructuredRetry verifies planner fallback to plain-text completion.
func TestRunPlannerCompletion_StructuredRetry(t *testing.T) {
	service := &tuiService{}
	original := tuiChatCompletion
	t.Cleanup(func() { tuiChatCompletion = original })

	callCount := 0
	tuiChatCompletion = func(_ *tuiService, _ context.Context, req tui.ChatRequest) (string, error) {
		callCount++
		if callCount == 1 {
			if req.Schema == nil {
				t.Fatalf("expected structured schema on first call")
			}
			return "", fmt.Errorf("failed to parse object: no tool call generated")
		}
		if req.Schema != nil {
			t.Fatalf("expected plain-text retry without schema")
		}
		return `{"action":"final","response":"ok","tool_calls":[],"step":{"index":1,"total":1,"title":"final","done":true}}`, nil
	}

	schema := mcpToolPlannerSchema()
	response, err := service.runPlannerCompletion(
		context.Background(),
		tui.MCPChatRequest{ProviderRef: "openai", Model: "gpt-5-mini"},
		"planner prompt",
		120,
		&schema,
		false,
	)
	if err != nil {
		t.Fatalf("runPlannerCompletion: %v", err)
	}
	if response != `{"action":"final","response":"ok","tool_calls":[],"step":{"index":1,"total":1,"title":"final","done":true}}` {
		t.Fatalf("response = %q", response)
	}
	if callCount != 2 {
		t.Fatalf("call count = %d, want 2", callCount)
	}
}

// TestRunMCPToolLoop_CapsPlannerCompletionMaxTokens verifies planner calls clamp large max_token requests.
func TestRunMCPToolLoop_CapsPlannerCompletionMaxTokens(t *testing.T) {
	service := newTUIService(&Runner{config: core.DefaultConfig()})
	service.session.mcpInstances = []*mcpInstance{
		{
			ID:         "mcp-01",
			ListenAddr: ":8090",
			Endpoint:   "/mcp",
			errCh:      make(chan error, 1),
		},
	}

	clientFactory := newMCPToolClient
	newMCPToolClient = func(_ string) (mcpToolClient, error) {
		return &stubMCPClient{
			initResult: &mcp.InitializeResult{},
			listToolsResult: &mcp.ListToolsResult{
				Tools: []mcp.Tool{
					{Name: "hylla.graph.list"},
				},
			},
		}, nil
	}
	t.Cleanup(func() { newMCPToolClient = clientFactory })

	chatFn := tuiChatCompletion
	t.Cleanup(func() { tuiChatCompletion = chatFn })
	requestedMaxTokens := 0
	tuiChatCompletion = func(_ *tuiService, _ context.Context, req tui.ChatRequest) (string, error) {
		requestedMaxTokens = req.MaxTokens
		return `{"action":"final","response":"ok","tool_calls":[],"step":{"index":1,"total":1,"title":"final","done":true}}`, nil
	}

	response, err := service.runMCPToolLoop(
		context.Background(),
		tui.MCPChatRequest{
			ProviderRef: "openai",
			Model:       "gpt-5-mini",
			MaxTokens:   64000,
		},
		[]string{"mcp-01"},
		"list tools",
	)
	if err != nil {
		t.Fatalf("runMCPToolLoop: %v", err)
	}
	if response != "ok" {
		t.Fatalf("response = %q, want %q", response, "ok")
	}
	if requestedMaxTokens != tuiMCPChatPlannerCompletionTokenCap {
		t.Fatalf("requested max tokens = %d, want %d", requestedMaxTokens, tuiMCPChatPlannerCompletionTokenCap)
	}
}

// TestRunMCPToolLoop_RetriesPlaceholderFinal verifies placeholder planner finals are rejected and retried.
func TestRunMCPToolLoop_RetriesPlaceholderFinal(t *testing.T) {
	service := newTUIService(&Runner{config: core.DefaultConfig()})
	service.session.mcpInstances = []*mcpInstance{
		{
			ID:         "mcp-01",
			ListenAddr: ":8090",
			Endpoint:   "/mcp",
			errCh:      make(chan error, 1),
		},
	}

	clientFactory := newMCPToolClient
	newMCPToolClient = func(_ string) (mcpToolClient, error) {
		return &stubMCPClient{
			initResult: &mcp.InitializeResult{},
			listToolsResult: &mcp.ListToolsResult{
				Tools: []mcp.Tool{
					{Name: "hylla.graph.list"},
				},
			},
		}, nil
	}
	t.Cleanup(func() { newMCPToolClient = clientFactory })

	chatFn := tuiChatCompletion
	t.Cleanup(func() { tuiChatCompletion = chatFn })
	callCount := 0
	prompts := make([]string, 0, 2)
	tuiChatCompletion = func(_ *tuiService, _ context.Context, req tui.ChatRequest) (string, error) {
		callCount++
		prompts = append(prompts, req.Prompt)
		if callCount == 1 {
			return `{"action":"final","response":"I'll return the available MCP tools and explain how to use hylla.graph.list to list graphs.","tool_calls":[],"step":{"index":1,"total":2,"title":"draft final","done":true}}`, nil
		}
		return `{"action":"final","response":"Available MCP tools: hylla.graph.list.","tool_calls":[],"step":{"index":2,"total":2,"title":"final","done":true}}`, nil
	}

	response, err := service.runMCPToolLoop(
		context.Background(),
		tui.MCPChatRequest{
			ProviderRef: "openai",
			Model:       "gpt-5-mini",
			MaxTokens:   1024,
		},
		[]string{"mcp-01"},
		"what mcp tools do you have?",
	)
	if err != nil {
		t.Fatalf("runMCPToolLoop: %v", err)
	}
	if !strings.Contains(response, "hylla.graph.list") {
		t.Fatalf("response = %q", response)
	}
	if callCount != 2 {
		t.Fatalf("call count = %d, want 2", callCount)
	}
	if len(prompts) < 2 {
		t.Fatalf("prompt count = %d, want >= 2", len(prompts))
	}
	if !strings.Contains(prompts[1], "planner_feedback:") {
		t.Fatalf("expected planner feedback in second prompt")
	}
}

// TestRunMCPToolLoop_ExtendsBudgetAfterHintedSingleStepPlaceholder verifies one-step hints still allow retry after placeholder finals.
func TestRunMCPToolLoop_ExtendsBudgetAfterHintedSingleStepPlaceholder(t *testing.T) {
	service := newTUIService(&Runner{config: core.DefaultConfig()})
	service.session.mcpInstances = []*mcpInstance{
		{
			ID:         "mcp-01",
			ListenAddr: ":8090",
			Endpoint:   "/mcp",
			errCh:      make(chan error, 1),
		},
	}

	clientFactory := newMCPToolClient
	newMCPToolClient = func(_ string) (mcpToolClient, error) {
		return &stubMCPClient{
			initResult: &mcp.InitializeResult{},
			listToolsResult: &mcp.ListToolsResult{
				Tools: []mcp.Tool{
					{Name: "hylla.graph.list"},
				},
			},
		}, nil
	}
	t.Cleanup(func() { newMCPToolClient = clientFactory })

	chatFn := tuiChatCompletion
	t.Cleanup(func() { tuiChatCompletion = chatFn })
	callCount := 0
	tuiChatCompletion = func(_ *tuiService, _ context.Context, req tui.ChatRequest) (string, error) {
		callCount++
		if callCount == 1 {
			return `{"action":"final","response":"I can do that now.","tool_calls":[],"step":{"index":1,"total":1,"title":"draft final","done":true}}`, nil
		}
		return `{"action":"final","response":"Final grounded answer.","tool_calls":[],"step":{"index":2,"total":2,"title":"final","done":true}}`, nil
	}

	response, err := service.runMCPToolLoop(
		context.Background(),
		tui.MCPChatRequest{
			ProviderRef: "openai",
			Model:       "gpt-5-mini",
		},
		[]string{"mcp-01"},
		"summarize the graph",
	)
	if err != nil {
		t.Fatalf("runMCPToolLoop: %v", err)
	}
	if !strings.Contains(response, "Final grounded answer.") {
		t.Fatalf("response = %q", response)
	}
	if callCount != 2 {
		t.Fatalf("call count = %d, want 2", callCount)
	}
}

// TestRunMCPToolLoop_FinalRequiresDoneAndRetries verifies final actions with step.done=false are rejected and retried.
func TestRunMCPToolLoop_FinalRequiresDoneAndRetries(t *testing.T) {
	service := newTUIService(&Runner{config: core.DefaultConfig()})
	service.session.mcpInstances = []*mcpInstance{
		{
			ID:         "mcp-01",
			ListenAddr: ":8090",
			Endpoint:   "/mcp",
			errCh:      make(chan error, 1),
		},
	}

	clientFactory := newMCPToolClient
	newMCPToolClient = func(_ string) (mcpToolClient, error) {
		return &stubMCPClient{
			initResult: &mcp.InitializeResult{},
			listToolsResult: &mcp.ListToolsResult{
				Tools: []mcp.Tool{
					{Name: "hylla.graph.list"},
				},
			},
		}, nil
	}
	t.Cleanup(func() { newMCPToolClient = clientFactory })

	chatFn := tuiChatCompletion
	t.Cleanup(func() { tuiChatCompletion = chatFn })
	callCount := 0
	tuiChatCompletion = func(_ *tuiService, _ context.Context, req tui.ChatRequest) (string, error) {
		callCount++
		if callCount == 1 {
			if req.Schema == nil {
				t.Fatalf("expected structured planner call on first completion")
			}
			return `{"action":"final","response":"still drafting","tool_calls":[],"step":{"index":1,"total":2,"title":"draft final","done":false}}`, nil
		}
		return `{"action":"final","response":"Grounded final answer.","tool_calls":[],"step":{"index":2,"total":2,"title":"final","done":true}}`, nil
	}

	response, err := service.runMCPToolLoop(
		context.Background(),
		tui.MCPChatRequest{
			ProviderRef: "openai",
			Model:       "gpt-5-mini",
			MaxTokens:   1024,
		},
		[]string{"mcp-01"},
		"summarize this graph",
	)
	if err != nil {
		t.Fatalf("runMCPToolLoop: %v", err)
	}
	if !strings.Contains(response, "Grounded final answer.") {
		t.Fatalf("response = %q", response)
	}
	if callCount != 2 {
		t.Fatalf("call count = %d, want 2", callCount)
	}
}

// TestRunPlannerCompletion_UsesStructuredModeForToolObjectMode verifies planner schema mode still runs for tool object_mode.
func TestRunPlannerCompletion_UsesStructuredModeForToolObjectMode(t *testing.T) {
	config := core.DefaultConfig()
	config.Chat.ProviderRef = "openai"
	config.Providers = core.ProviderRegistry{
		"openai": {
			ObjectMode: "tool",
		},
	}
	service := newTUIService(&Runner{config: config})

	chatFn := tuiChatCompletion
	t.Cleanup(func() { tuiChatCompletion = chatFn })
	calls := 0
	usedSchema := false
	tuiChatCompletion = func(_ *tuiService, _ context.Context, req tui.ChatRequest) (string, error) {
		calls++
		if req.Schema != nil {
			usedSchema = true
		}
		return `{"action":"final","response":"ok","tool_calls":[],"step":{"index":1,"total":1,"title":"final","done":true}}`, nil
	}

	schema := mcpToolPlannerSchema()
	response, err := service.runPlannerCompletion(
		context.Background(),
		tui.MCPChatRequest{ProviderRef: "openai", Model: "gpt-5-mini"},
		"planner prompt",
		1024,
		&schema,
		false,
	)
	if err != nil {
		t.Fatalf("runPlannerCompletion: %v", err)
	}
	if response == "" {
		t.Fatalf("expected non-empty response")
	}
	if calls != 1 {
		t.Fatalf("call count = %d, want %d", calls, 1)
	}
	if !usedSchema {
		t.Fatalf("expected schema mode to be used for object_mode=tool")
	}
}

// TestRunMCPToolLoop_SynthesizesFinalAfterRepeatedToolCalls verifies loop fallback final synthesis.
func TestRunMCPToolLoop_SynthesizesFinalAfterRepeatedToolCalls(t *testing.T) {
	config := core.DefaultConfig()
	config.Chat.PlannerMaxSteps = 4
	config.Chat.PlannerNoProgressLimit = 2
	service := newTUIService(&Runner{config: config})
	service.session.mcpInstances = []*mcpInstance{
		{
			ID:         "mcp-01",
			ListenAddr: ":8090",
			Endpoint:   "/mcp",
			errCh:      make(chan error, 1),
		},
	}

	clientFactory := newMCPToolClient
	newMCPToolClient = func(_ string) (mcpToolClient, error) {
		return &stubMCPClient{
			initResult: &mcp.InitializeResult{},
			listToolsResult: &mcp.ListToolsResult{
				Tools: []mcp.Tool{
					{Name: "hylla.graph.list"},
				},
			},
		}, nil
	}
	t.Cleanup(func() { newMCPToolClient = clientFactory })

	chatFn := tuiChatCompletion
	t.Cleanup(func() { tuiChatCompletion = chatFn })
	sawSynthesis := false
	tuiChatCompletion = func(_ *tuiService, _ context.Context, req tui.ChatRequest) (string, error) {
		if strings.Contains(req.Prompt, "synthesis_reason:") {
			sawSynthesis = true
			return "Final answer from synthesized MCP output.", nil
		}
		return `{"action":"tool_calls","response":"","tool_calls":[{"instance_id":"mcp-01","tool_name":"hylla.graph.list","arguments":{"graph_ref":"local"}}],"step":{"index":1,"total":2,"title":"list graphs","done":false}}`, nil
	}

	response, err := service.runMCPToolLoop(
		context.Background(),
		tui.MCPChatRequest{
			ProviderRef: "openai",
			Model:       "gpt-5-mini",
			MaxTokens:   2048,
		},
		[]string{"mcp-01"},
		"list all tools and repos",
	)
	if err != nil {
		t.Fatalf("runMCPToolLoop: %v", err)
	}
	if !sawSynthesis {
		t.Fatalf("expected final synthesis prompt to be used")
	}
	if !strings.Contains(response, "Final answer from synthesized MCP output.") {
		t.Fatalf("response = %q", response)
	}
}

// TestRunMCPToolLoop_RepoListIntentUsesPlannerLoop verifies repo-list requests run through planner JSON decisions.
func TestRunMCPToolLoop_RepoListIntentUsesPlannerLoop(t *testing.T) {
	service := newTUIService(&Runner{config: core.DefaultConfig()})
	service.session.mcpInstances = []*mcpInstance{
		{
			ID:         "mcp-01",
			ListenAddr: ":8090",
			Endpoint:   "/mcp",
			Options:    mcpOptions{GraphRefs: []string{"local"}},
			errCh:      make(chan error, 1),
		},
	}

	stub := &stubMCPClient{
		initResult: &mcp.InitializeResult{},
		listToolsResult: &mcp.ListToolsResult{
			Tools: []mcp.Tool{
				{Name: "hylla.artifact.list"},
			},
		},
		callResults: []*mcp.CallToolResult{
			{
				Content: []mcp.Content{
					mcp.NewTextContent(`{"graph_ref":"local","artifacts":[{"artifact_ref":"github.com/charmbracelet/fang@main","source":"artifact.Metadata"}],"count":1}`),
				},
			},
		},
	}
	clientFactory := newMCPToolClient
	newMCPToolClient = func(_ string) (mcpToolClient, error) {
		return stub, nil
	}
	t.Cleanup(func() { newMCPToolClient = clientFactory })

	chatFn := tuiChatCompletion
	t.Cleanup(func() { tuiChatCompletion = chatFn })
	plannerCalls := 0
	tuiChatCompletion = func(_ *tuiService, _ context.Context, _ tui.ChatRequest) (string, error) {
		plannerCalls++
		if plannerCalls == 1 {
			return `{"action":"tool_calls","response":"","tool_calls":[{"instance_id":"mcp-01","tool_name":"hylla.artifact.list","arguments":{"graph_ref":"local"}}],"step":{"index":1,"total":2,"title":"list repos","done":false}}`, nil
		}
		return `{"action":"final","response":"Repos in the graph: github.com/charmbracelet/fang@main.","tool_calls":[],"step":{"index":2,"total":2,"title":"final","done":true}}`, nil
	}

	response, err := service.runMCPToolLoop(
		context.Background(),
		tui.MCPChatRequest{
			Query:       "simply list the repos in the db!",
			ProviderRef: "openai",
			Model:       "gpt-5-mini",
			MaxTokens:   2048,
		},
		[]string{"mcp-01"},
		"User: simply list the repos in the db!",
	)
	if err != nil {
		t.Fatalf("runMCPToolLoop: %v", err)
	}
	if !strings.Contains(response, "github.com/charmbracelet/fang@main") {
		t.Fatalf("response = %q", response)
	}
	if plannerCalls != 2 {
		t.Fatalf("planner call count = %d, want 2", plannerCalls)
	}
	if len(stub.calls) != 1 {
		t.Fatalf("call count = %d, want 1", len(stub.calls))
	}
	if got := stub.calls[0].Params.Name; got != "hylla.artifact.list" {
		t.Fatalf("tool call = %q, want %q", got, "hylla.artifact.list")
	}
}

// TestRunMCPToolLoop_RepoOverviewAutoRecoversMissingRepoRef verifies repo.overview planning can auto-hydrate artifact_ref via repo.list.
func TestRunMCPToolLoop_RepoOverviewAutoRecoversMissingRepoRef(t *testing.T) {
	service := newTUIService(&Runner{config: core.DefaultConfig()})
	service.session.mcpInstances = []*mcpInstance{
		{
			ID:         "mcp-01",
			ListenAddr: ":8090",
			Endpoint:   "/mcp",
			Options:    mcpOptions{GraphRefs: []string{"local"}},
			errCh:      make(chan error, 1),
		},
	}

	stub := &stubMCPClient{
		initResult: &mcp.InitializeResult{},
		listToolsResult: &mcp.ListToolsResult{
			Tools: []mcp.Tool{
				{Name: "hylla.artifact.list"},
				{Name: "hylla.artifact.overview"},
			},
		},
		callResults: []*mcp.CallToolResult{
			{
				Content: []mcp.Content{
					mcp.NewTextContent(`{"graph_ref":"local","artifacts":[{"artifact_ref":"github.com/charmbracelet/fang@v0.4.3"}],"count":1}`),
				},
			},
			{
				Content: []mcp.Content{
					mcp.NewTextContent(`{"graph_ref":"local","response":{"metadata":[{"artifact_ref":"github.com/charmbracelet/fang@v0.4.3"}]}}`),
				},
			},
		},
	}
	clientFactory := newMCPToolClient
	newMCPToolClient = func(_ string) (mcpToolClient, error) {
		return stub, nil
	}
	t.Cleanup(func() { newMCPToolClient = clientFactory })

	chatFn := tuiChatCompletion
	t.Cleanup(func() { tuiChatCompletion = chatFn })
	callCount := 0
	tuiChatCompletion = func(_ *tuiService, _ context.Context, _ tui.ChatRequest) (string, error) {
		callCount++
		if callCount == 1 {
			return `{"action":"tool_calls","response":"","tool_calls":[{"instance_id":"mcp-01","tool_name":"hylla.artifact.overview","arguments":{}}],"step":{"index":1,"total":1,"title":"run repo overview","done":false},"step_budget_hint":1}`, nil
		}
		return `{"action":"final","response":"Fang is a CLI framework for Go apps.","tool_calls":[],"step":{"index":2,"total":2,"title":"final","done":true}}`, nil
	}

	response, err := service.runMCPToolLoop(
		context.Background(),
		tui.MCPChatRequest{
			ProviderRef: "openai",
			Model:       "gpt-5-mini",
			MaxTokens:   2048,
		},
		[]string{"mcp-01"},
		"what does github.com/charmbracelet/fang do?",
	)
	if err != nil {
		t.Fatalf("runMCPToolLoop: %v", err)
	}
	if !strings.Contains(response, "Fang is a CLI framework") {
		t.Fatalf("response = %q", response)
	}
	if callCount != 2 {
		t.Fatalf("planner call count = %d, want 2", callCount)
	}
	if len(stub.calls) != 2 {
		t.Fatalf("tool calls = %d, want 2", len(stub.calls))
	}
	if got := stub.calls[0].Params.Name; got != "hylla.artifact.list" {
		t.Fatalf("first tool call = %q, want %q", got, "hylla.artifact.list")
	}
	if got := stub.calls[1].Params.Name; got != "hylla.artifact.overview" {
		t.Fatalf("second tool call = %q, want %q", got, "hylla.artifact.overview")
	}
	secondArgs, _ := stub.calls[1].Params.Arguments.(map[string]any)
	if got := strings.TrimSpace(mcpToolArgString(secondArgs, "artifact_ref")); got != "github.com/charmbracelet/fang@v0.4.3" {
		t.Fatalf("artifact_ref = %q, want %q", got, "github.com/charmbracelet/fang@v0.4.3")
	}
}

// TestRunMCPToolLoop_PersistentPlaceholderSynthesisReturnsFallback verifies planner loops return a deterministic fallback instead of hard-failing.
func TestRunMCPToolLoop_PersistentPlaceholderSynthesisReturnsFallback(t *testing.T) {
	config := core.DefaultConfig()
	config.Chat.PlannerNoProgressLimit = 1
	service := newTUIService(&Runner{config: config})
	service.session.mcpInstances = []*mcpInstance{
		{
			ID:         "mcp-01",
			ListenAddr: ":8090",
			Endpoint:   "/mcp",
			errCh:      make(chan error, 1),
		},
	}

	clientFactory := newMCPToolClient
	newMCPToolClient = func(_ string) (mcpToolClient, error) {
		return &stubMCPClient{
			initResult: &mcp.InitializeResult{},
			listToolsResult: &mcp.ListToolsResult{
				Tools: []mcp.Tool{
					{Name: "hylla.graph.list"},
				},
			},
		}, nil
	}
	t.Cleanup(func() { newMCPToolClient = clientFactory })

	chatFn := tuiChatCompletion
	t.Cleanup(func() { tuiChatCompletion = chatFn })
	callCount := 0
	tuiChatCompletion = func(_ *tuiService, _ context.Context, req tui.ChatRequest) (string, error) {
		callCount++
		if strings.Contains(req.Prompt, "synthesis_reason:") {
			return "I don't have tool output yet (tool_execution_history is empty).", nil
		}
		return `{"action":"final","response":"I can do that now.","tool_calls":[],"step":{"index":1,"total":1,"title":"draft final","done":true}}`, nil
	}

	response, err := service.runMCPToolLoop(
		context.Background(),
		tui.MCPChatRequest{
			ProviderRef: "openai",
			Model:       "gpt-5-mini",
		},
		[]string{"mcp-01"},
		"describe this graph",
	)
	if err != nil {
		t.Fatalf("runMCPToolLoop: %v", err)
	}
	if !strings.Contains(response, "No usable MCP tool results were produced in this turn.") {
		t.Fatalf("response = %q", response)
	}
	if callCount != 3 {
		t.Fatalf("call count = %d, want 3", callCount)
	}
}

// TestRunMCPToolLoop_DoesNotReuseSessionHistoryAcrossTurns verifies planner history stays turn-scoped.
func TestRunMCPToolLoop_DoesNotReuseSessionHistoryAcrossTurns(t *testing.T) {
	service := newTUIService(&Runner{config: core.DefaultConfig()})
	service.session.mcpInstances = []*mcpInstance{
		{
			ID:         "mcp-01",
			ListenAddr: ":8090",
			Endpoint:   "/mcp",
			errCh:      make(chan error, 1),
		},
	}

	stub := &stubMCPClient{
		initResult: &mcp.InitializeResult{},
		listToolsResult: &mcp.ListToolsResult{
			Tools: []mcp.Tool{
				{Name: "hylla.graph.list"},
			},
		},
	}
	clientFactory := newMCPToolClient
	newMCPToolClient = func(_ string) (mcpToolClient, error) {
		return stub, nil
	}
	t.Cleanup(func() { newMCPToolClient = clientFactory })

	chatFn := tuiChatCompletion
	t.Cleanup(func() { tuiChatCompletion = chatFn })
	callCount := 0
	secondTurnPrompt := ""
	tuiChatCompletion = func(_ *tuiService, _ context.Context, req tui.ChatRequest) (string, error) {
		callCount++
		switch callCount {
		case 1:
			return `{"action":"tool_calls","response":"","tool_calls":[{"instance_id":"mcp-01","tool_name":"hylla.graph.list","arguments":{"graph_ref":"local"}}],"step":{"index":1,"total":2,"title":"list graphs","done":false}}`, nil
		case 2:
			return `{"action":"final","response":"graphs listed","tool_calls":[],"step":{"index":2,"total":2,"title":"final","done":true}}`, nil
		default:
			secondTurnPrompt = req.Prompt
			return `{"action":"final","response":"fresh turn","tool_calls":[],"step":{"index":1,"total":1,"title":"final","done":true}}`, nil
		}
	}

	_, err := service.runMCPToolLoop(
		context.Background(),
		tui.MCPChatRequest{
			SessionID:   "chat-01",
			Query:       "list graphs",
			ProviderRef: "openai",
			Model:       "gpt-5-mini",
			MaxTokens:   2048,
		},
		[]string{"mcp-01"},
		"User: list graphs",
	)
	if err != nil {
		t.Fatalf("first runMCPToolLoop: %v", err)
	}
	_, err = service.runMCPToolLoop(
		context.Background(),
		tui.MCPChatRequest{
			SessionID:   "chat-01",
			Query:       "what did you find?",
			ProviderRef: "openai",
			Model:       "gpt-5-mini",
			MaxTokens:   2048,
		},
		[]string{"mcp-01"},
		"User: what did you find?",
	)
	if err != nil {
		t.Fatalf("second runMCPToolLoop: %v", err)
	}
	if !strings.Contains(secondTurnPrompt, "tool_execution_history:\n[]") {
		t.Fatalf("second turn prompt should have empty turn-local tool history: %q", secondTurnPrompt)
	}
}

// TestRunMCPToolLoop_ProgressStepNumbersIncrease verifies progress labels use monotonic step numbers.
func TestRunMCPToolLoop_ProgressStepNumbersIncrease(t *testing.T) {
	service := newTUIService(&Runner{config: core.DefaultConfig()})
	service.session.mcpInstances = []*mcpInstance{
		{
			ID:         "mcp-01",
			ListenAddr: ":8090",
			Endpoint:   "/mcp",
			errCh:      make(chan error, 1),
		},
	}

	stub := &stubMCPClient{
		initResult: &mcp.InitializeResult{},
		listToolsResult: &mcp.ListToolsResult{
			Tools: []mcp.Tool{
				{Name: "hylla.graph.list"},
			},
		},
	}
	clientFactory := newMCPToolClient
	newMCPToolClient = func(_ string) (mcpToolClient, error) {
		return stub, nil
	}
	t.Cleanup(func() { newMCPToolClient = clientFactory })

	chatFn := tuiChatCompletion
	t.Cleanup(func() { tuiChatCompletion = chatFn })
	callCount := 0
	tuiChatCompletion = func(_ *tuiService, _ context.Context, _ tui.ChatRequest) (string, error) {
		callCount++
		if callCount == 1 {
			return `{"action":"tool_calls","response":"","tool_calls":[{"instance_id":"mcp-01","tool_name":"hylla.graph.list","arguments":{"graph_ref":"local"}}],"step":{"index":1,"total":2,"title":"list graphs","done":false}}`, nil
		}
		return `{"action":"final","response":"done","tool_calls":[],"step":{"index":2,"total":2,"title":"final","done":true}}`, nil
	}

	progress := make([]string, 0, 8)
	_, err := service.runMCPToolLoop(
		context.Background(),
		tui.MCPChatRequest{
			Query:       "list graphs",
			ProviderRef: "openai",
			Model:       "gpt-5-mini",
			MaxTokens:   2048,
			Progress: func(update tui.MCPChatProgress) {
				progress = append(progress, strings.TrimSpace(update.Detail))
			},
		},
		[]string{"mcp-01"},
		"User: list graphs",
	)
	if err != nil {
		t.Fatalf("runMCPToolLoop: %v", err)
	}
	if len(progress) == 0 {
		t.Fatalf("expected progress updates")
	}
	for idx, line := range progress {
		var step int
		if _, err := fmt.Sscanf(line, "Step %d:", &step); err != nil {
			t.Fatalf("progress line %d missing step prefix: %q", idx, line)
		}
		if step != idx+1 {
			t.Fatalf("progress step at index %d = %d, want %d (line=%q)", idx, step, idx+1, line)
		}
	}
}

// TestPlannerFinalResponseNeedsRetry verifies placeholder final response detection.
func TestPlannerFinalResponseNeedsRetry(t *testing.T) {
	cases := []struct {
		name     string
		response string
		want     bool
	}{
		{
			name:     "placeholder promise",
			response: "I'll return the available MCP tools.",
			want:     true,
		},
		{
			name:     "placeholder gerund",
			response: "Returning available MCP tools now.",
			want:     true,
		},
		{
			name:     "normal answer",
			response: "Available MCP tools: hylla.graph.list, hylla.search.keyword.",
			want:     false,
		},
		{
			name:     "meta planner instruction",
			response: "Use existing hylla.graph.list output and available_tools to produce a final answer summarizing available MCP tools and the graphs/repos in the DB; no further MCP tool calls needed.",
			want:     true,
		},
		{
			name:     "incident tool execution history variant",
			response: "I will answer using the existing tool execution history (graph.list and repo.list). No additional tool calls are needed.",
			want:     true,
		},
		{
			name:     "incident tool_execution_history variant",
			response: "Use existing tool_execution_history (hylla.graph.list and hylla.artifact.list) to answer the user.",
			want:     true,
		},
		{
			name:     "incident plan prefix variant",
			response: "Plan: answer the user identity question and include current graph/repo status.",
			want:     true,
		},
		{
			name:     "incident using existing tool outputs mid-sentence",
			response: "Answer the user with the repo list and short purpose statements, using existing tool outputs.",
			want:     true,
		},
		{
			name:     "imperative list repos instruction",
			response: "List repos in graph and short purpose statements.",
			want:     true,
		},
		{
			name:     "multi-line answer",
			response: "Available tools:\n- hylla.graph.list\n- hylla.search.keyword",
			want:     false,
		},
	}

	for _, tc := range cases {
		if got := plannerFinalResponseNeedsRetry(tc.response); got != tc.want {
			t.Fatalf("%s: plannerFinalResponseNeedsRetry(%q) = %v, want %v", tc.name, tc.response, got, tc.want)
		}
	}
}

// TestMCPPlannerStepBudget_UsesAlgorithmicInputs verifies planner budgets scale with tool/query complexity.
func TestMCPPlannerStepBudget_UsesAlgorithmicInputs(t *testing.T) {
	config := core.DefaultConfig()
	config.Chat.PlannerMaxSteps = 24
	service := newTUIService(&Runner{config: config})

	simple := service.mcpPlannerStepBudget(2, "list repos", "User: list repos", 0)
	complex := service.mcpPlannerStepBudget(
		14,
		"list graphs and repos, then explain each repo and compare their purposes",
		"User: list graphs and repos, then explain each repo and compare their purposes",
		42,
	)
	if simple <= 0 {
		t.Fatalf("simple budget = %d, want > 0", simple)
	}
	if complex <= simple {
		t.Fatalf("complex budget = %d, want > simple budget %d", complex, simple)
	}
	if complex > config.Chat.PlannerMaxSteps {
		t.Fatalf("complex budget = %d, want <= %d", complex, config.Chat.PlannerMaxSteps)
	}
}

// TestPlannerStepBudgetFromHint verifies planner hints can shrink or expand budgets within safety bounds.
func TestPlannerStepBudgetFromHint(t *testing.T) {
	if got := plannerStepBudgetFromHint(6, 20, 3, nil); got != 6 {
		t.Fatalf("nil hint budget = %d, want 6", got)
	}
	hintLow := 2
	if got := plannerStepBudgetFromHint(6, 20, 3, &hintLow); got != 3 {
		t.Fatalf("low hint budget = %d, want 3", got)
	}
	hintHigh := 40
	if got := plannerStepBudgetFromHint(6, 12, 3, &hintHigh); got != 12 {
		t.Fatalf("high hint budget = %d, want 12", got)
	}
	hintValid := 9
	if got := plannerStepBudgetFromHint(6, 20, 3, &hintValid); got != 9 {
		t.Fatalf("valid hint budget = %d, want 9", got)
	}
}

// TestResolvePlannerFinalAnswer_NoStream verifies planner finals are returned directly when streaming is disabled.
func TestResolvePlannerFinalAnswer_NoStream(t *testing.T) {
	service := newTUIService(&Runner{config: core.DefaultConfig()})
	out, err := service.resolvePlannerFinalAnswer(
		context.Background(),
		tui.MCPChatRequest{},
		nil,
		nil,
		"User: hi",
		"test",
		"  done  ",
	)
	if err != nil {
		t.Fatalf("resolvePlannerFinalAnswer: %v", err)
	}
	if out != "done" {
		t.Fatalf("out = %q, want %q", out, "done")
	}
}

// TestResolvePlannerFinalAnswer_StreamEmitsPlannerFinal verifies streaming emits the accepted planner final.
func TestResolvePlannerFinalAnswer_StreamEmitsPlannerFinal(t *testing.T) {
	service := newTUIService(&Runner{config: core.DefaultConfig()})
	original := tuiChatCompletion
	t.Cleanup(func() { tuiChatCompletion = original })
	callCount := 0
	tuiChatCompletion = func(_ *tuiService, _ context.Context, _ tui.ChatRequest) (string, error) {
		callCount++
		return "", fmt.Errorf("unexpected synthesis call")
	}
	streamed := ""
	out, err := service.resolvePlannerFinalAnswer(
		context.Background(),
		tui.MCPChatRequest{
			ProviderRef: "openai",
			Model:       "gpt-5-mini",
			Stream: func(delta string) {
				streamed += delta
			},
		},
		nil,
		nil,
		"User: hi",
		"test",
		"planner final",
	)
	if err != nil {
		t.Fatalf("resolvePlannerFinalAnswer: %v", err)
	}
	if out != "planner final" {
		t.Fatalf("out = %q, want %q", out, "planner final")
	}
	if streamed != "planner final" {
		t.Fatalf("streamed = %q, want %q", streamed, "planner final")
	}
	if callCount != 0 {
		t.Fatalf("planner final should not invoke synthesis call, got %d", callCount)
	}
}

// TestDecodeMCPToolPlannerResponse_ExtractsJSONCandidate verifies JSON object extraction from mixed text.
func TestDecodeMCPToolPlannerResponse_ExtractsJSONCandidate(t *testing.T) {
	raw := strings.Join([]string{
		"I will plan now.",
		`{"action":"tool_calls","response":"","tool_calls":[{"instance_id":"mcp-01","tool_name":"hylla.graph.list","arguments":{"graph_ref":"local"}}],"step":{"index":1,"total":2,"title":"list graphs","done":false}}`,
		"Done.",
	}, "\n")
	plan, err := decodeMCPToolPlannerResponse(raw)
	if err != nil {
		t.Fatalf("decodeMCPToolPlannerResponse: %v", err)
	}
	if plan.Action != "tool_calls" {
		t.Fatalf("action = %q, want %q", plan.Action, "tool_calls")
	}
	if len(plan.ToolCalls) != 1 {
		t.Fatalf("tool call count = %d, want 1", len(plan.ToolCalls))
	}
	if got := plan.ToolCalls[0].ToolName; got != "hylla.graph.list" {
		t.Fatalf("tool = %q, want %q", got, "hylla.graph.list")
	}
}

// TestDecodeMCPToolPlannerResponse_PlainTextFinal verifies plain text planner output is rejected.
func TestDecodeMCPToolPlannerResponse_PlainTextFinal(t *testing.T) {
	if _, err := decodeMCPToolPlannerResponse("The graph currently has one repo: github.com/charmbracelet/fang@main."); err == nil {
		t.Fatalf("expected strict planner JSON parse error")
	}
}

// TestDecodeMCPToolPlannerResponse_FinalRequiresDone verifies final actions with step.done=false are rejected.
func TestDecodeMCPToolPlannerResponse_FinalRequiresDone(t *testing.T) {
	_, err := decodeMCPToolPlannerResponse(
		`{"action":"final","response":"repos listed","tool_calls":[],"step":{"index":2,"total":2,"title":"final","done":false}}`,
	)
	if err == nil {
		t.Fatalf("expected planner final decode error for step.done=false")
	}
}

// TestDecodeRepoListRowsFromToolResult_StructuredContent verifies row extraction from structured tool payloads.
func TestDecodeRepoListRowsFromToolResult_StructuredContent(t *testing.T) {
	result := &mcp.CallToolResult{
		StructuredContent: map[string]any{
			"graph_ref": "local",
			"artifacts": []any{
				map[string]any{"artifact_ref": "github.com/charmbracelet/fang@main", "source": "artifact.Metadata"},
			},
		},
	}
	rows := decodeRepoListRowsFromToolResult(result, "", "mcp-01")
	if len(rows) != 1 {
		t.Fatalf("row count = %d, want 1", len(rows))
	}
	if rows[0].ArtifactRef != "github.com/charmbracelet/fang@main" {
		t.Fatalf("artifact_ref = %q", rows[0].ArtifactRef)
	}
	if rows[0].GraphRef != "local" {
		t.Fatalf("graph_ref = %q", rows[0].GraphRef)
	}
}

// TestNormalizeTUIChatProviderError_ContextWindow verifies context window provider errors are normalized.
func TestNormalizeTUIChatProviderError_ContextWindow(t *testing.T) {
	err := normalizeTUIChatProviderError(fmt.Errorf("400 Bad Request: context_length_exceeded"))
	if err == nil {
		t.Fatalf("expected normalized error")
	}
	if !strings.Contains(strings.ToLower(err.Error()), "context window exceeded") {
		t.Fatalf("error = %q", err.Error())
	}
}

// TestExpandPlannerToolCall_RepoOverviewFromHistory verifies repo.overview expansion from prior repo.list evidence.
func TestExpandPlannerToolCall_RepoOverviewFromHistory(t *testing.T) {
	history := []mcpToolExecutionRecord{
		{
			Instance: "mcp-01",
			ToolName: "hylla.artifact.list",
			Output:   `{"graph_ref":"local","artifacts":[{"artifact_ref":"github.com/a/repo@main"},{"artifact_ref":"github.com/b/repo@main"}]}`,
		},
	}
	expanded, err := expandPlannerToolCall(mcpToolCallPlan{
		InstanceID: "mcp-01",
		ToolName:   "hylla.artifact.overview",
		Arguments: map[string]any{
			"graph_ref":    "local",
			"artifact_ref": "all",
		},
	}, history)
	if err != nil {
		t.Fatalf("expandPlannerToolCall: %v", err)
	}
	if len(expanded) != 2 {
		t.Fatalf("expanded calls = %d, want 2", len(expanded))
	}
	for _, call := range expanded {
		repoRef := strings.TrimSpace(mcpToolArgString(call.Arguments, "artifact_ref"))
		if repoRef == "" || strings.EqualFold(repoRef, "all") {
			t.Fatalf("expanded artifact_ref = %q", repoRef)
		}
	}
	if _, err := expandPlannerToolCall(mcpToolCallPlan{
		InstanceID: "mcp-01",
		ToolName:   "hylla.artifact.overview",
		Arguments:  map[string]any{},
	}, nil); err == nil {
		t.Fatalf("expected repo.overview expansion error without repo.list evidence")
	}
}

// TestExecuteMCPToolCall_AllGraphsRepoListAggregates verifies graph_ref=all fanout aggregation.
func TestExecuteMCPToolCall_AllGraphsRepoListAggregates(t *testing.T) {
	service := newTUIService(&Runner{config: core.DefaultConfig()})
	stub := &stubMCPClient{
		callResults: []*mcp.CallToolResult{
			{
				Content: []mcp.Content{
					mcp.NewTextContent(`{"graph_ref":"graph-a","artifacts":[{"artifact_ref":"github.com/a/repo@main"},{"artifact_ref":"github.com/shared/repo@main"}]}`),
				},
			},
			{
				Content: []mcp.Content{
					mcp.NewTextContent(`{"graph_ref":"graph-b","artifacts":[{"artifact_ref":"github.com/b/repo@main"},{"artifact_ref":"github.com/shared/repo@main"}]}`),
				},
			},
		},
	}
	sessions := map[string]*mcpToolSession{
		"mcp-01": {
			InstanceID: "mcp-01",
			GraphRefs:  []string{"graph-a", "graph-b"},
			Client:     stub,
			Tools: map[string]mcp.Tool{
				"hylla.artifact.list": {Name: "hylla.artifact.list"},
			},
		},
	}
	output, err := service.executeMCPToolCall(context.Background(), sessions, mcpToolCallPlan{
		InstanceID: "mcp-01",
		ToolName:   "hylla.artifact.list",
		Arguments: map[string]any{
			"graph_ref": "all",
			"limit":     200,
		},
	})
	if err != nil {
		t.Fatalf("executeMCPToolCall: %v", err)
	}
	if !strings.Contains(output, `"graph_ref":"all"`) {
		t.Fatalf("expected all-graph aggregate output: %q", output)
	}
	if !strings.Contains(output, `"graph_count":2`) {
		t.Fatalf("expected graph_count aggregate output: %q", output)
	}
	rows := decodeRepoListRowsFromText(output, "all", "mcp-01")
	if len(rows) != 3 {
		t.Fatalf("decoded row count = %d, want 3", len(rows))
	}
	if len(stub.calls) != 2 {
		t.Fatalf("tool calls = %d, want 2", len(stub.calls))
	}
	firstArgs, _ := stub.calls[0].Params.Arguments.(map[string]any)
	if got := strings.TrimSpace(mcpToolArgString(firstArgs, "graph_ref")); got != "graph-a" {
		t.Fatalf("first graph_ref = %q, want graph-a", got)
	}
	secondArgs, _ := stub.calls[1].Params.Arguments.(map[string]any)
	if got := strings.TrimSpace(mcpToolArgString(secondArgs, "graph_ref")); got != "graph-b" {
		t.Fatalf("second graph_ref = %q, want graph-b", got)
	}
}

// TestParseRefSummary verifies git show summary parsing for picker metadata.
func TestParseRefSummary(t *testing.T) {
	hash, subject := parseRefSummary("b930df0|feat: add alpha normalize helper")
	if hash != "b930df0" {
		t.Fatalf("hash = %q, want b930df0", hash)
	}
	if subject != "feat: add alpha normalize helper" {
		t.Fatalf("subject = %q", subject)
	}
}

// TestFormatRepoOptionDisplay_Truncates verifies long picker labels are truncated.
func TestFormatRepoOptionDisplay_Truncates(t *testing.T) {
	value := formatRepoOptionDisplay("v0.5.0", strings.Repeat("x", 200))
	if !strings.HasPrefix(value, "v0.5.0") {
		t.Fatalf("display missing prefix: %q", value)
	}
	if len(value) > 120 {
		t.Fatalf("display should be truncated, got len=%d", len(value))
	}
	if !strings.HasSuffix(value, "...") {
		t.Fatalf("display should end with ellipsis when truncated: %q", value)
	}
}

// TestListRepoBranchOptions_DefaultFirst verifies the configured default branch is first in picker rows.
func TestListRepoBranchOptions_DefaultFirst(t *testing.T) {
	t.Parallel()

	repoRoot := testRepoWithRemoteBranches(t)
	options, err := listRepoBranchOptions(context.Background(), repoRoot, 25, "release/v1")
	if err != nil {
		t.Fatalf("listRepoBranchOptions: %v", err)
	}
	if len(options) < 2 {
		t.Fatalf("expected at least two branch options, got %d", len(options))
	}
	if options[0].Name != "release/v1" {
		t.Fatalf("first option = %q, want %q", options[0].Name, "release/v1")
	}
	if !strings.Contains(strings.ToLower(options[0].Display), "default") {
		t.Fatalf("default option display = %q, expected default marker", options[0].Display)
	}
}

// TestListRepoBranchOptions_AddsMissingDefault verifies missing defaults are injected and remain first.
func TestListRepoBranchOptions_AddsMissingDefault(t *testing.T) {
	t.Parallel()

	repoRoot := testRepoWithRemoteBranches(t)
	options, err := listRepoBranchOptions(context.Background(), repoRoot, 25, "develop")
	if err != nil {
		t.Fatalf("listRepoBranchOptions: %v", err)
	}
	if len(options) < 1 {
		t.Fatalf("expected branch options")
	}
	if options[0].Name != "develop" {
		t.Fatalf("first option = %q, want %q", options[0].Name, "develop")
	}
	if !strings.Contains(strings.ToLower(options[0].Display), "default") {
		t.Fatalf("default option display = %q, expected default marker", options[0].Display)
	}
	limited, err := listRepoBranchOptions(context.Background(), repoRoot, 1, "develop")
	if err != nil {
		t.Fatalf("listRepoBranchOptions limited: %v", err)
	}
	if len(limited) != 1 {
		t.Fatalf("limited option count = %d, want 1", len(limited))
	}
	if limited[0].Name != "develop" {
		t.Fatalf("limited first option = %q, want %q", limited[0].Name, "develop")
	}
}

// testRepoWithRemoteBranches creates a local clone with origin/main and origin/release/v1 branches.
func testRepoWithRemoteBranches(t *testing.T) string {
	t.Helper()

	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	ctx := context.Background()
	base := t.TempDir()
	origin := filepath.Join(base, "origin.git")
	if _, err := runGit(ctx, base, "init", "--bare", origin); err != nil {
		t.Fatalf("git init --bare: %v", err)
	}
	seed := filepath.Join(base, "seed")
	if err := os.MkdirAll(seed, 0o755); err != nil {
		t.Fatalf("mkdir seed repo: %v", err)
	}
	if _, err := runGit(ctx, seed, "init"); err != nil {
		t.Fatalf("git init: %v", err)
	}
	if _, err := runGit(ctx, seed, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(ctx, seed, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	writeCommit := func(branch string, message string, content string) {
		t.Helper()
		fileName := strings.ReplaceAll(branch, "/", "-") + ".txt"
		if err := os.WriteFile(filepath.Join(seed, fileName), []byte(content), 0o600); err != nil {
			t.Fatalf("write file %s: %v", fileName, err)
		}
		if _, err := runGit(ctx, seed, "add", fileName); err != nil {
			t.Fatalf("git add %s: %v", fileName, err)
		}
		if _, err := runGit(ctx, seed, "commit", "-m", message); err != nil {
			t.Fatalf("git commit %s: %v", branch, err)
		}
	}
	writeCommit("main", "main commit", "main")
	if _, err := runGit(ctx, seed, "branch", "-M", "main"); err != nil {
		t.Fatalf("git branch -M main: %v", err)
	}
	if _, err := runGit(ctx, seed, "remote", "add", "origin", origin); err != nil {
		t.Fatalf("git remote add origin: %v", err)
	}
	if _, err := runGit(ctx, seed, "push", "-u", "origin", "main"); err != nil {
		t.Fatalf("git push main: %v", err)
	}
	if _, err := runGit(ctx, seed, "checkout", "-b", "release/v1"); err != nil {
		t.Fatalf("git checkout release/v1: %v", err)
	}
	writeCommit("release/v1", "release commit", "release")
	if _, err := runGit(ctx, seed, "push", "-u", "origin", "release/v1"); err != nil {
		t.Fatalf("git push release/v1: %v", err)
	}
	clone := filepath.Join(base, "clone")
	if _, err := runGit(ctx, base, "clone", origin, clone); err != nil {
		t.Fatalf("git clone: %v", err)
	}
	return clone
}

// stubMCPClient is a deterministic MCP client used for adapter unit tests.
type stubMCPClient struct {
	startErr        error
	initErr         error
	listToolsErr    error
	callErr         error
	initResult      *mcp.InitializeResult
	listToolsResult *mcp.ListToolsResult
	callResults     []*mcp.CallToolResult
	calls           []mcp.CallToolRequest
	notifyHandler   func(mcp.JSONRPCNotification)
}

// Start records transport startup.
func (s *stubMCPClient) Start(_ context.Context) error {
	return s.startErr
}

// Initialize records protocol negotiation and returns a canned result.
func (s *stubMCPClient) Initialize(_ context.Context, _ mcp.InitializeRequest) (*mcp.InitializeResult, error) {
	if s.initErr != nil {
		return nil, s.initErr
	}
	if s.initResult != nil {
		return s.initResult, nil
	}
	return &mcp.InitializeResult{
		ProtocolVersion: mcp.LATEST_PROTOCOL_VERSION,
	}, nil
}

// ListTools records tool discovery and returns a canned result.
func (s *stubMCPClient) ListTools(_ context.Context, _ mcp.ListToolsRequest) (*mcp.ListToolsResult, error) {
	if s.listToolsErr != nil {
		return nil, s.listToolsErr
	}
	if s.listToolsResult != nil {
		return s.listToolsResult, nil
	}
	return &mcp.ListToolsResult{}, nil
}

// CallTool records tool calls and returns queued results.
func (s *stubMCPClient) CallTool(_ context.Context, req mcp.CallToolRequest) (*mcp.CallToolResult, error) {
	s.calls = append(s.calls, req)
	if s.callErr != nil {
		return nil, s.callErr
	}
	if len(s.callResults) == 0 {
		return &mcp.CallToolResult{Content: []mcp.Content{mcp.NewTextContent("ok")}}, nil
	}
	result := s.callResults[0]
	s.callResults = s.callResults[1:]
	return result, nil
}

// Close closes the stub client.
func (s *stubMCPClient) Close() error {
	return nil
}

// OnNotification records one notification handler for attached MCP progress tests.
func (s *stubMCPClient) OnNotification(handler func(mcp.JSONRPCNotification)) {
	s.notifyHandler = handler
}
