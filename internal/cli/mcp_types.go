// Package cli wires CLI commands to application services.
package cli

// dqlQueryArgs describes arguments for the ad-hoc DQL query tool.
type dqlQueryArgs struct {
	GraphRef    string            `json:"graph_ref"`    // GraphRef selects a graph registry entry.
	ArtifactRef string            `json:"artifact_ref"` // ArtifactRef scopes metadata checks.
	Branch      string            `json:"branch"`       // Branch overrides the artifact_ref branch when provided.
	Query       string            `json:"query"`        // Query is the raw DQL query.
	Vars        map[string]string `json:"vars"`         // Vars holds DQL variables.
}

// repoOverviewArgs describes arguments for the artifact overview helper.
type repoOverviewArgs struct {
	GraphRef       string `json:"graph_ref"`       // GraphRef selects a graph registry entry.
	ArtifactRef    string `json:"artifact_ref"`    // ArtifactRef scopes the overview query.
	Branch         string `json:"branch"`          // Branch overrides the artifact_ref branch when provided.
	Limit          int    `json:"limit"`           // Limit caps returned nodes per section.
	IncludeSummary bool   `json:"include_summary"` // IncludeSummary toggles summary fields.
	Snapshot       int64  `json:"snapshot"`        // Snapshot pins the overview to one historical ingest snapshot.
}

// repoMetadataArgs describes arguments for direct artifact metadata lookup.
type repoMetadataArgs struct {
	GraphRef    string `json:"graph_ref"`    // GraphRef selects a graph registry entry.
	ArtifactRef string `json:"artifact_ref"` // ArtifactRef scopes the metadata lookup.
	Branch      string `json:"branch"`       // Branch overrides the artifact_ref branch when provided.
}

// repoListArgs describes arguments for listing artifacts in a graph.
type repoListArgs struct {
	GraphRef string `json:"graph_ref"` // GraphRef selects a graph registry entry.
	Limit    int    `json:"limit"`     // Limit caps returned artifact refs.
}

// runListArgs describes arguments for listing stored LLM run history.
type runListArgs struct {
	GraphRef    string `json:"graph_ref"`    // GraphRef selects a graph registry entry.
	ArtifactRef string `json:"artifact_ref"` // ArtifactRef optionally scopes the run history.
	Branch      string `json:"branch"`       // Branch overrides the artifact_ref branch when provided.
	Limit       int    `json:"limit"`        // Limit caps returned historical runs.
}

// runGetArgs describes arguments for loading one stored LLM run detail view.
type runGetArgs struct {
	GraphRef    string `json:"graph_ref"`    // GraphRef selects a graph registry entry.
	ArtifactRef string `json:"artifact_ref"` // ArtifactRef optionally scopes the run lookup.
	Branch      string `json:"branch"`       // Branch overrides the artifact_ref branch when provided.
	RunID       string `json:"run_id"`       // RunID selects the historical run.
}

// searchArgs describes arguments for hybrid search helper.
type searchArgs struct {
	GraphRef       string    `json:"graph_ref"`       // GraphRef selects a graph registry entry.
	ArtifactRef    string    `json:"artifact_ref"`    // ArtifactRef scopes the search.
	Branch         string    `json:"branch"`          // Branch overrides the artifact_ref branch when provided.
	Snapshot       int64     `json:"snapshot"`        // Snapshot pins search to one historical ingest snapshot.
	Query          string    `json:"query"`           // Query holds keyword terms.
	VisibilityMode string    `json:"visibility_mode"` // VisibilityMode controls public vs private search results.
	TestMode       string    `json:"test_mode"`       // TestMode controls whether test nodes are included.
	InternalMode   string    `json:"internal_mode"`   // InternalMode controls internal-package visibility.
	IDSearchMode   string    `json:"id_search_mode"`  // IDSearchMode controls tail-symbol vs exact-id matching.
	Fields         []string  `json:"fields"`          // Fields selects predicates to search.
	Field          string    `json:"field"`           // Field selects the embedding predicate.
	QueryText      string    `json:"query_text"`      // QueryText is optional text to embed.
	Vector         []float32 `json:"vector"`          // Vector is the query embedding.
	EmbeddingModel string    `json:"embedding_model"` // EmbeddingModel overrides the default model.
	NodeType       string    `json:"node_type"`       // NodeType filters code blocks/packages/projects.
	Limit          int       `json:"limit"`           // Limit caps returned nodes per type.
	SearchTypes    []string  `json:"search_types"`    // SearchTypes selects keyword/vector searches.
}

// keywordSearchArgs describes arguments for keyword search helper.
type keywordSearchArgs struct {
	GraphRef       string   `json:"graph_ref"`       // GraphRef selects a graph registry entry.
	ArtifactRef    string   `json:"artifact_ref"`    // ArtifactRef scopes the search.
	Branch         string   `json:"branch"`          // Branch overrides the artifact_ref branch when provided.
	Snapshot       int64    `json:"snapshot"`        // Snapshot pins search to one historical ingest snapshot.
	Query          string   `json:"query"`           // Query holds keyword terms.
	VisibilityMode string   `json:"visibility_mode"` // VisibilityMode controls public vs private search results.
	TestMode       string   `json:"test_mode"`       // TestMode controls whether test nodes are included.
	InternalMode   string   `json:"internal_mode"`   // InternalMode controls internal-package visibility.
	IDSearchMode   string   `json:"id_search_mode"`  // IDSearchMode controls tail-symbol vs exact-id matching.
	NodeType       string   `json:"node_type"`       // NodeType filters code blocks/packages/projects.
	Fields         []string `json:"fields"`          // Fields selects predicates to search.
	Limit          int      `json:"limit"`           // Limit caps returned nodes per type.
}

// vectorSearchArgs describes arguments for vector search helper.
type vectorSearchArgs struct {
	GraphRef       string    `json:"graph_ref"`       // GraphRef selects a graph registry entry.
	ArtifactRef    string    `json:"artifact_ref"`    // ArtifactRef scopes the search.
	Branch         string    `json:"branch"`          // Branch overrides the artifact_ref branch when provided.
	Snapshot       int64     `json:"snapshot"`        // Snapshot pins search to one historical ingest snapshot.
	VisibilityMode string    `json:"visibility_mode"` // VisibilityMode controls public vs private search results.
	TestMode       string    `json:"test_mode"`       // TestMode controls whether test nodes are included.
	InternalMode   string    `json:"internal_mode"`   // InternalMode controls internal-package visibility.
	Field          string    `json:"field"`           // Field selects the embedding predicate.
	NodeType       string    `json:"node_type"`       // NodeType filters code blocks/packages/projects.
	QueryText      string    `json:"query_text"`      // QueryText is optional text to embed.
	Vector         []float32 `json:"vector"`          // Vector is the query embedding.
	EmbeddingModel string    `json:"embedding_model"` // EmbeddingModel overrides the default model.
	Limit          int       `json:"limit"`           // Limit caps returned nodes per type.
}

// findReferencesArgs describes arguments for reference/impact queries.
type findReferencesArgs struct {
	GraphRef       string `json:"graph_ref"`       // GraphRef selects a graph registry entry.
	ArtifactRef    string `json:"artifact_ref"`    // ArtifactRef scopes the root node lookup.
	Branch         string `json:"branch"`          // Branch overrides the artifact_ref branch when provided.
	NodeID         string `json:"node_id"`         // NodeID is the stable node identifier.
	NodeType       string `json:"node_type"`       // NodeType selects block or package edges.
	Direction      string `json:"direction"`       // Direction selects inbound/outbound edges.
	TraversalScope string `json:"traversal_scope"` // TraversalScope selects artifact|source|global edge expansion.
	Limit          int    `json:"limit"`           // Limit caps returned references.
	Snapshot       int64  `json:"snapshot"`        // Snapshot pins the traversal to one historical ingest snapshot.
}

// graphNavArgs describes arguments for graph navigation queries.
type graphNavArgs struct {
	GraphRef       string `json:"graph_ref"`       // GraphRef selects a graph registry entry.
	ArtifactRef    string `json:"artifact_ref"`    // ArtifactRef scopes the root node lookup.
	Branch         string `json:"branch"`          // Branch overrides the artifact_ref branch when provided.
	NodeID         string `json:"node_id"`         // NodeID is the stable node identifier.
	Edge           string `json:"edge"`            // Edge selects the predicate to traverse.
	Direction      string `json:"direction"`       // Direction selects inbound/outbound traversal.
	TraversalScope string `json:"traversal_scope"` // TraversalScope selects artifact|source|global edge expansion.
	Depth          int    `json:"depth"`           // Depth caps hop count from the root node.
	Limit          int    `json:"limit"`           // Limit caps root nodes.
	Snapshot       int64  `json:"snapshot"`        // Snapshot pins the traversal to one historical ingest snapshot.
}

// nodeFullArgs describes arguments for node expansion.
type nodeFullArgs struct {
	GraphRef       string `json:"graph_ref"`       // GraphRef selects a graph registry entry.
	ArtifactRef    string `json:"artifact_ref"`    // ArtifactRef scopes the root node lookup.
	Branch         string `json:"branch"`          // Branch overrides the artifact_ref branch when provided.
	NodeID         string `json:"node_id"`         // NodeID is the stable node identifier.
	DetailMode     string `json:"detail_mode"`     // DetailMode controls raw vs normal node detail rendering.
	TraversalScope string `json:"traversal_scope"` // TraversalScope selects artifact|source|global reverse-edge expansion.
	Limit          int    `json:"limit"`           // Limit caps reverse edge expansion.
	Snapshot       int64  `json:"snapshot"`        // Snapshot pins expansion to one historical ingest snapshot.
}

// ingestArgs describes arguments for the ingest tool.
type ingestArgs struct {
	GraphRef       string   `json:"graph_ref"`       // GraphRef selects a graph registry entry.
	SourceDir      string   `json:"source_dir"`      // SourceDir points to the local source root.
	SourceURL      string   `json:"source_url"`      // SourceURL points to a GitHub source URL to clone.
	ArtifactID     string   `json:"artifact_id"`     // ArtifactID overrides module-based detection.
	Branch         string   `json:"branch"`          // Branch overrides git branch detection.
	Commit         string   `json:"commit"`          // Commit overrides git commit detection.
	Ref            string   `json:"ref"`             // Ref selects a git ref (tag/branch/commit).
	Version        string   `json:"version"`         // Version selects a semver tag ref.
	TargetGOOS     string   `json:"target_goos"`     // TargetGOOS selects the Go target OS for build-tag evaluation.
	TargetGOARCH   string   `json:"target_goarch"`   // TargetGOARCH selects the Go target architecture for build-tag evaluation.
	BuildTags      []string `json:"build_tags"`      // BuildTags applies extra Go build tags (equivalent to `-tags`).
	RunID          string   `json:"run_id"`          // RunID overrides the ingest run ID.
	EnrichmentMode string   `json:"enrichment_mode"` // EnrichmentMode selects ingest mode.
	Stream         bool     `json:"stream"`          // Stream keeps the tool call open for progress updates.
	Interactive    *bool    `json:"interactive"`     // Interactive enables multi-step prompts when missing version info.
}

// taskGetArgs describes arguments for retrieving task status.
type taskGetArgs struct {
	TaskID string `json:"task_id"` // TaskID selects the task record.
}

// configRefreshArgs describes arguments for config refresh.
type configRefreshArgs struct {
	ConfigPath string `json:"config_path"` // ConfigPath overrides the config file path.
}
