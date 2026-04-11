// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/evanmschultz/laslig"
	"github.com/spf13/cobra"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

const (
	// defaultHistoryArtifactLimit caps artifact list rows for CLI and MCP history helpers.
	defaultHistoryArtifactLimit = 50
	// defaultHistoryRunLimit caps returned run summaries for CLI and MCP history helpers.
	defaultHistoryRunLimit = 50
	// maxHistoryRunLimit prevents unbounded historical scans in operator-facing history helpers.
	maxHistoryRunLimit = 200
	// maxHistoryCallQueryRows bounds raw llm.Call row scans used to assemble run histories.
	maxHistoryCallQueryRows = 10000
)

// historyArtifactsOptions captures flags for artifact lineage listing.
type historyArtifactsOptions struct {
	GraphRef   string
	DgraphAddr string
	Limit      int
}

// historyArtifactOptions captures flags for direct artifact metadata lookup.
type historyArtifactOptions struct {
	ArtifactRef string
	Branch      string
	GraphRef    string
	DgraphAddr  string
}

// historyRunsOptions captures flags for aggregated run-history listing.
type historyRunsOptions struct {
	ArtifactRef string
	Branch      string
	GraphRef    string
	DgraphAddr  string
	Limit       int
}

// historyRunOptions captures flags for one specific run lookup.
type historyRunOptions struct {
	RunID       string
	ArtifactRef string
	Branch      string
	GraphRef    string
	DgraphAddr  string
}

// llmCallHistoryRow captures one raw llm.Call DQL result row.
type llmCallHistoryRow struct {
	ArtifactRef             string   `json:"artifact_ref"`
	RunID                   string   `json:"run_id"`
	CallKey                 string   `json:"call_key"`
	Operation               string   `json:"llm_operation"`
	ProviderType            string   `json:"provider_type"`
	ProviderRef             string   `json:"provider_ref"`
	ModelRequested          string   `json:"model_requested"`
	ModelReported           string   `json:"model_reported"`
	RequestID               string   `json:"request_id"`
	PricingMode             string   `json:"pricing_mode"`
	PricingVersion          string   `json:"pricing_version"`
	CostSource              string   `json:"cost_source"`
	InputTokens             int64    `json:"input_tokens"`
	OutputTokens            int64    `json:"output_tokens"`
	TotalTokens             int64    `json:"total_tokens"`
	ReasoningTokens         int64    `json:"reasoning_tokens"`
	CacheReadTokens         int64    `json:"cache_read_tokens"`
	CacheWriteTokens        int64    `json:"cache_write_tokens"`
	EstimatedInputCount     int64    `json:"estimated_input_count"`
	EstimatedCostUSD        float64  `json:"estimated_cost_usd"`
	ProviderReportedCostUSD float64  `json:"provider_reported_cost_usd"`
	ReconciledCostUSD       float64  `json:"reconciled_cost_usd"`
	TargetNodeType          string   `json:"target_node_type"`
	TargetIDs               []string `json:"target_ids"`
	RecordedAt              string   `json:"recorded_at"`
}

// runHistoryOperationSummary captures one aggregated operation lane within a run.
type runHistoryOperationSummary struct {
	Operation      string           `json:"operation"`
	Calls          int              `json:"calls"`
	ProviderType   string           `json:"provider_type,omitempty"`
	ProviderRef    string           `json:"provider_ref,omitempty"`
	ModelRequested string           `json:"model_requested,omitempty"`
	ModelReported  string           `json:"model_reported,omitempty"`
	PricingMode    string           `json:"pricing_mode,omitempty"`
	PricingVersion string           `json:"pricing_version,omitempty"`
	CostSource     core.CostSource  `json:"cost_source,omitempty"`
	Usage          core.UsageTotals `json:"usage,omitempty"`
	Costs          core.CostTotals  `json:"costs,omitempty"`
}

// runHistoryCallItem captures one stable call-detail row returned by CLI/MCP history helpers.
type runHistoryCallItem struct {
	CallKey        string           `json:"call_key"`
	ArtifactRef    string           `json:"artifact_ref"`
	RunID          string           `json:"run_id"`
	Operation      string           `json:"operation"`
	ProviderType   string           `json:"provider_type,omitempty"`
	ProviderRef    string           `json:"provider_ref,omitempty"`
	ModelRequested string           `json:"model_requested,omitempty"`
	ModelReported  string           `json:"model_reported,omitempty"`
	RequestID      string           `json:"request_id,omitempty"`
	PricingMode    string           `json:"pricing_mode,omitempty"`
	PricingVersion string           `json:"pricing_version,omitempty"`
	CostSource     core.CostSource  `json:"cost_source,omitempty"`
	Usage          core.UsageTotals `json:"usage,omitempty"`
	Costs          core.CostTotals  `json:"costs,omitempty"`
	TargetNodeType string           `json:"target_node_type,omitempty"`
	TargetIDs      []string         `json:"target_ids,omitempty"`
	RecordedAt     string           `json:"recorded_at,omitempty"`
}

// runHistoryItem captures one aggregated historical run row.
type runHistoryItem struct {
	ArtifactRef        string                      `json:"artifact_ref"`
	RunID              string                      `json:"run_id"`
	SummaryCalls       int                         `json:"summary_calls,omitempty"`
	EmbeddingCalls     int                         `json:"embedding_calls,omitempty"`
	Usage              core.UsageTotals            `json:"usage,omitempty"`
	Costs              core.CostTotals             `json:"costs,omitempty"`
	SummaryOperation   *runHistoryOperationSummary `json:"summary_operation,omitempty"`
	EmbeddingOperation *runHistoryOperationSummary `json:"embedding_operation,omitempty"`
	FirstRecordedAt    string                      `json:"first_recorded_at,omitempty"`
	LastRecordedAt     string                      `json:"last_recorded_at,omitempty"`
	Calls              []runHistoryCallItem        `json:"calls,omitempty"`
}

// runHistoryQueryResponse decodes one raw llm.Call DQL response.
type runHistoryQueryResponse struct {
	Calls []llmCallHistoryRow `json:"calls"`
	Data  struct {
		Calls []llmCallHistoryRow `json:"calls"`
	} `json:"data"`
	Errors []struct {
		Message string `json:"message"`
	} `json:"errors"`
}

// runHistoryCommand builds the history parent command.
func (r *Runner) historyCommand(ctx context.Context) *cobra.Command {
	cmd := &cobra.Command{
		Use:   "history",
		Short: "Inspect stored artifact and LLM run history",
		Long: `Inspects stored artifact metadata and durable LLM call history.

Use these subcommands when you need cost, token, provider, model, or run-id details
from previously ingested work without falling back to raw DQL.`,
		Example: `  hylla history artifacts
  hylla history artifact --artifact-ref github.com/evanmschultz/hylla@main
  hylla history runs --artifact-ref github.com/evanmschultz/hylla@main
  hylla history run --run-id inspect-update-123 --artifact-ref github.com/evanmschultz/hylla@main`,
		GroupID: "history",
	}
	artifactsCmd := &cobra.Command{
		Use:   "artifacts",
		Short: "List stored artifact lineages with latest cost rollups",
		Long: `Lists stored artifact lineages from artifact metadata, including the latest-run and lineage cost rollups when present.

Use this view to inventory repos and branch lineages before drilling into one artifact or one historical run.`,
		Example: `  hylla history artifacts
  hylla history artifacts --limit 20
  hylla history artifacts --graph local`,
		DisableFlagParsing: true,
		RunE: func(_ *cobra.Command, args []string) error {
			return r.runHistoryArtifacts(ctx, args)
		},
	}
	registerHistoryArtifactsFlags(artifactsCmd)
	artifactCmd := &cobra.Command{
		Use:   "artifact",
		Short: "Show one artifact lineage metadata record",
		Long: `Shows the normalized artifact metadata record for one artifact branch, including the decoded latest-run and lineage cost rollups.

Use this when you want the current stored metadata for one repo lineage without the surrounding overview nodes.`,
		Example: `  hylla history artifact --artifact-ref github.com/evanmschultz/hylla@main
  hylla history artifact --artifact-ref github.com/evanmschultz/hylla --branch main`,
		DisableFlagParsing: true,
		RunE: func(_ *cobra.Command, args []string) error {
			return r.runHistoryArtifact(ctx, args)
		},
	}
	registerHistoryArtifactFlags(artifactCmd)
	runsCmd := &cobra.Command{
		Use:   "runs",
		Short: "List stored historical LLM runs",
		Long: `Lists historical LLM runs assembled from the durable llm.Call ledger.

Use --artifact-ref to scope the history to one lineage, or omit it to inspect every tracked run the ledger currently exposes.`,
		Example: `  hylla history runs
  hylla history runs --artifact-ref github.com/evanmschultz/hylla@main
  hylla history runs --artifact-ref github.com/evanmschultz/hylla --branch main --limit 10`,
		DisableFlagParsing: true,
		RunE: func(_ *cobra.Command, args []string) error {
			return r.runHistoryRuns(ctx, args)
		},
	}
	registerHistoryRunsFlags(runsCmd)
	runCmd := &cobra.Command{
		Use:   "run",
		Short: "Show one historical run with per-call detail",
		Long: `Shows one historical LLM run assembled from the durable llm.Call ledger, including aggregate totals and the individual provider calls recorded under that run id.

Pass --artifact-ref when you want to constrain the lookup to one lineage or disambiguate an older run id.`,
		Example: `  hylla history run --run-id inspect-update-123
  hylla history run --run-id inspect-update-123 --artifact-ref github.com/evanmschultz/hylla@main`,
		DisableFlagParsing: true,
		RunE: func(_ *cobra.Command, args []string) error {
			return r.runHistoryRun(ctx, args)
		},
	}
	registerHistoryRunFlags(runCmd)
	cmd.AddCommand(artifactsCmd, artifactCmd, runsCmd, runCmd)
	return cmd
}

// runHistoryArtifacts renders stored artifact metadata rows.
func (r *Runner) runHistoryArtifacts(ctx context.Context, args []string) error {
	options, err := parseHistoryArtifactsArgs(args)
	if err != nil {
		return err
	}
	storage, err := r.resolveUpdateStorage(options.GraphRef, options.DgraphAddr)
	if err != nil {
		return err
	}
	items, err := queryRepoMetadataRows(ctx, storage, buildRepoListMetadataQuery(options.Limit))
	if err != nil {
		return err
	}
	return renderArtifactHistoryList(newCLIPrinter(), items)
}

// runHistoryArtifact renders one artifact metadata record.
func (r *Runner) runHistoryArtifact(ctx context.Context, args []string) error {
	options, err := parseHistoryArtifactArgs(args)
	if err != nil {
		return err
	}
	storage, err := r.resolveUpdateStorage(options.GraphRef, options.DgraphAddr)
	if err != nil {
		return err
	}
	ref, err := resolveUpdateArtifactRef(ctx, storage, options.ArtifactRef, options.Branch, r.logger)
	if err != nil {
		return err
	}
	metadata, ok, err := storage.LoadArtifactMetadata(ctx, ref)
	if err != nil {
		return err
	}
	if !ok {
		return fmt.Errorf("artifact metadata not found for %s", ref.String())
	}
	item, err := normalizeRepoMetadataItem(metadata)
	if err != nil {
		return err
	}
	return renderArtifactHistoryDetail(newCLIPrinter(), item)
}

// runHistoryRuns renders aggregated run history rows.
func (r *Runner) runHistoryRuns(ctx context.Context, args []string) error {
	options, err := parseHistoryRunsArgs(args)
	if err != nil {
		return err
	}
	storage, err := r.resolveUpdateStorage(options.GraphRef, options.DgraphAddr)
	if err != nil {
		return err
	}
	ref, err := resolveOptionalHistoryArtifactRef(ctx, storage, options.ArtifactRef, options.Branch, r.logger)
	if err != nil {
		return err
	}
	rows, err := loadRunHistoryRows(ctx, storage, ref, "", options.Limit)
	if err != nil {
		return err
	}
	runs := summarizeRunHistoryRows(rows, options.Limit)
	return renderRunHistoryList(newCLIPrinter(), runs, ref)
}

// runHistoryRun renders one historical run detail view.
func (r *Runner) runHistoryRun(ctx context.Context, args []string) error {
	options, err := parseHistoryRunArgs(args)
	if err != nil {
		return err
	}
	storage, err := r.resolveUpdateStorage(options.GraphRef, options.DgraphAddr)
	if err != nil {
		return err
	}
	ref, err := resolveOptionalHistoryArtifactRef(ctx, storage, options.ArtifactRef, options.Branch, r.logger)
	if err != nil {
		return err
	}
	rows, err := loadRunHistoryRows(ctx, storage, ref, options.RunID, 1)
	if err != nil {
		return err
	}
	runs := summarizeRunHistoryRows(rows, 0)
	if len(runs) == 0 {
		if ref.ArtifactID != "" {
			return fmt.Errorf("run %s not found for %s", strings.TrimSpace(options.RunID), ref.String())
		}
		return fmt.Errorf("run %s not found", strings.TrimSpace(options.RunID))
	}
	return renderRunHistoryDetail(newCLIPrinter(), runs)
}

// parseHistoryArtifactsArgs parses flags for history artifacts.
func parseHistoryArtifactsArgs(args []string) (historyArtifactsOptions, error) {
	var options historyArtifactsOptions
	fs := flag.NewFlagSet("history artifacts", flag.ContinueOnError)
	fs.SetOutput(os.Stderr)
	fs.StringVar(&options.GraphRef, "graph", "", "Select a graph registry key (dgraph only)")
	fs.StringVar(&options.DgraphAddr, "dgraph-addr", "", "Dgraph gRPC address override")
	fs.IntVar(&options.Limit, "limit", defaultHistoryArtifactLimit, "Max artifact rows to render")
	if err := fs.Parse(args); err != nil {
		return historyArtifactsOptions{}, err
	}
	limit, err := normalizeLimit(options.Limit, defaultHistoryArtifactLimit, maxHistoryRunLimit)
	if err != nil {
		return historyArtifactsOptions{}, err
	}
	options.Limit = limit
	return options, nil
}

// parseHistoryArtifactArgs parses flags for history artifact.
func parseHistoryArtifactArgs(args []string) (historyArtifactOptions, error) {
	var options historyArtifactOptions
	fs := flag.NewFlagSet("history artifact", flag.ContinueOnError)
	fs.SetOutput(os.Stderr)
	fs.StringVar(&options.ArtifactRef, "artifact-ref", "", "Show metadata for artifact_id[@branch]")
	fs.StringVar(&options.Branch, "branch", "", "Override the artifact branch when --artifact-ref omits it")
	fs.StringVar(&options.GraphRef, "graph", "", "Select a graph registry key (dgraph only)")
	fs.StringVar(&options.DgraphAddr, "dgraph-addr", "", "Dgraph gRPC address override")
	if err := fs.Parse(args); err != nil {
		return historyArtifactOptions{}, err
	}
	if strings.TrimSpace(options.ArtifactRef) == "" {
		return historyArtifactOptions{}, fmt.Errorf("artifact-ref is required")
	}
	return options, nil
}

// parseHistoryRunsArgs parses flags for history runs.
func parseHistoryRunsArgs(args []string) (historyRunsOptions, error) {
	var options historyRunsOptions
	fs := flag.NewFlagSet("history runs", flag.ContinueOnError)
	fs.SetOutput(os.Stderr)
	fs.StringVar(&options.ArtifactRef, "artifact-ref", "", "Filter run history to artifact_id[@branch]")
	fs.StringVar(&options.Branch, "branch", "", "Override the artifact branch when --artifact-ref omits it")
	fs.StringVar(&options.GraphRef, "graph", "", "Select a graph registry key (dgraph only)")
	fs.StringVar(&options.DgraphAddr, "dgraph-addr", "", "Dgraph gRPC address override")
	fs.IntVar(&options.Limit, "limit", defaultHistoryRunLimit, "Max historical runs to render")
	if err := fs.Parse(args); err != nil {
		return historyRunsOptions{}, err
	}
	limit, err := normalizeLimit(options.Limit, defaultHistoryRunLimit, maxHistoryRunLimit)
	if err != nil {
		return historyRunsOptions{}, err
	}
	options.Limit = limit
	if strings.TrimSpace(options.ArtifactRef) == "" && strings.TrimSpace(options.Branch) != "" {
		return historyRunsOptions{}, fmt.Errorf("branch requires artifact-ref")
	}
	return options, nil
}

// parseHistoryRunArgs parses flags for history run.
func parseHistoryRunArgs(args []string) (historyRunOptions, error) {
	var options historyRunOptions
	fs := flag.NewFlagSet("history run", flag.ContinueOnError)
	fs.SetOutput(os.Stderr)
	fs.StringVar(&options.RunID, "run-id", "", "Show one historical run by run ID")
	fs.StringVar(&options.ArtifactRef, "artifact-ref", "", "Optionally constrain the run lookup to artifact_id[@branch]")
	fs.StringVar(&options.Branch, "branch", "", "Override the artifact branch when --artifact-ref omits it")
	fs.StringVar(&options.GraphRef, "graph", "", "Select a graph registry key (dgraph only)")
	fs.StringVar(&options.DgraphAddr, "dgraph-addr", "", "Dgraph gRPC address override")
	if err := fs.Parse(args); err != nil {
		return historyRunOptions{}, err
	}
	if strings.TrimSpace(options.RunID) == "" {
		return historyRunOptions{}, fmt.Errorf("run-id is required")
	}
	if strings.TrimSpace(options.ArtifactRef) == "" && strings.TrimSpace(options.Branch) != "" {
		return historyRunOptions{}, fmt.Errorf("branch requires artifact-ref")
	}
	return options, nil
}

// registerHistoryArtifactsFlags registers help-only flags for history artifacts.
func registerHistoryArtifactsFlags(cmd *cobra.Command) {
	cmd.Flags().Int("limit", defaultHistoryArtifactLimit, "Max artifact rows to render")
	cmd.Flags().String("graph", "", "Select a graph registry key (dgraph only)")
	cmd.Flags().String("dgraph-addr", "", "Dgraph gRPC address override")
}

// registerHistoryArtifactFlags registers help-only flags for history artifact.
func registerHistoryArtifactFlags(cmd *cobra.Command) {
	cmd.Flags().String("artifact-ref", "", "Show metadata for artifact_id[@branch]")
	cmd.Flags().String("branch", "", "Override the artifact branch when --artifact-ref omits it")
	cmd.Flags().String("graph", "", "Select a graph registry key (dgraph only)")
	cmd.Flags().String("dgraph-addr", "", "Dgraph gRPC address override")
}

// registerHistoryRunsFlags registers help-only flags for history runs.
func registerHistoryRunsFlags(cmd *cobra.Command) {
	cmd.Flags().String("artifact-ref", "", "Filter run history to artifact_id[@branch]")
	cmd.Flags().String("branch", "", "Override the artifact branch when --artifact-ref omits it")
	cmd.Flags().Int("limit", defaultHistoryRunLimit, "Max historical runs to render")
	cmd.Flags().String("graph", "", "Select a graph registry key (dgraph only)")
	cmd.Flags().String("dgraph-addr", "", "Dgraph gRPC address override")
}

// registerHistoryRunFlags registers help-only flags for history run.
func registerHistoryRunFlags(cmd *cobra.Command) {
	cmd.Flags().String("run-id", "", "Show one historical run by run ID")
	cmd.Flags().String("artifact-ref", "", "Optionally constrain the run lookup to artifact_id[@branch]")
	cmd.Flags().String("branch", "", "Override the artifact branch when --artifact-ref omits it")
	cmd.Flags().String("graph", "", "Select a graph registry key (dgraph only)")
	cmd.Flags().String("dgraph-addr", "", "Dgraph gRPC address override")
}

// resolveOptionalHistoryArtifactRef resolves one optional artifact scope for history helpers.
func resolveOptionalHistoryArtifactRef(ctx context.Context, storage ports.StoragePort, artifactRef string, branch string, logger ports.Logger) (core.ArtifactRef, error) {
	ref, err := parseScopedRepoRef(artifactRef, branch)
	if err != nil {
		return core.ArtifactRef{}, err
	}
	if ref.ArtifactID == "" {
		return ref, nil
	}
	return resolveUpdateArtifactRef(ctx, storage, ref.ArtifactID, ref.Branch, logger)
}

// buildLLMCallHistoryQuery builds one DQL query for llm.Call history.
func buildLLMCallHistoryQuery(ref core.ArtifactRef, runID string, fetchRows int) string {
	clauses := []string{"type(llm.Call)"}
	if strings.TrimSpace(ref.ArtifactID) != "" {
		clauses = append(clauses, fmt.Sprintf("eq(artifact_ref, %q)", ref.String()))
	}
	if strings.TrimSpace(runID) != "" {
		clauses = append(clauses, fmt.Sprintf("eq(run_id, %q)", strings.TrimSpace(runID)))
	}
	return fmt.Sprintf(`{
  calls(func: type(llm.Call), first: %d) @filter(%s) {
    artifact_ref
    run_id
    call_key
    llm_operation
    provider_type
    provider_ref
    model_requested
    model_reported
    request_id
    pricing_mode
    pricing_version
    cost_source
    input_tokens
    output_tokens
    total_tokens
    reasoning_tokens
    cache_read_tokens
    cache_write_tokens
    estimated_input_count
    estimated_cost_usd
    provider_reported_cost_usd
    reconciled_cost_usd
    target_node_type
    target_ids
    recorded_at
  }
}`, fetchRows, strings.Join(clauses, " AND "))
}

// decodeLLMCallHistoryRows decodes raw DQL JSON into call rows.
func decodeLLMCallHistoryRows(raw []byte) ([]llmCallHistoryRow, error) {
	if len(raw) == 0 {
		return nil, nil
	}
	var payload runHistoryQueryResponse
	if err := json.Unmarshal(raw, &payload); err != nil {
		return nil, fmt.Errorf("decode llm call history: %w", err)
	}
	if len(payload.Errors) > 0 {
		return nil, fmt.Errorf("llm call history query error: %s", strings.TrimSpace(payload.Errors[0].Message))
	}
	rows := payload.Calls
	if len(rows) == 0 && len(payload.Data.Calls) > 0 {
		rows = payload.Data.Calls
	}
	return rows, nil
}

// loadRunHistoryRows loads raw call rows for history helpers.
func loadRunHistoryRows(ctx context.Context, storage ports.StoragePort, ref core.ArtifactRef, runID string, limit int) ([]llmCallHistoryRow, error) {
	if storage == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	fetchRows := maxHistoryCallQueryRows
	if strings.TrimSpace(runID) == "" && limit > 0 {
		fetchRows = limit * 64
		if fetchRows < 512 {
			fetchRows = 512
		}
		if fetchRows > maxHistoryCallQueryRows {
			fetchRows = maxHistoryCallQueryRows
		}
	}
	raw, err := storage.Query(ctx, buildLLMCallHistoryQuery(ref, runID, fetchRows), nil)
	if err != nil {
		return nil, err
	}
	return decodeLLMCallHistoryRows(raw)
}

// summarizeRunHistoryRows groups durable call rows into stable per-run summaries.
func summarizeRunHistoryRows(rows []llmCallHistoryRow, limit int) []runHistoryItem {
	if len(rows) == 0 {
		return nil
	}
	byKey := make(map[string]*runHistoryItem, len(rows))
	order := make([]string, 0, len(rows))
	for _, row := range rows {
		runID := strings.TrimSpace(row.RunID)
		artifactRef := strings.TrimSpace(row.ArtifactRef)
		if runID == "" || artifactRef == "" {
			continue
		}
		key := artifactRef + "\x00" + runID
		item := byKey[key]
		if item == nil {
			item = &runHistoryItem{
				ArtifactRef: artifactRef,
				RunID:       runID,
			}
			byKey[key] = item
			order = append(order, key)
		}
		recordedAt := historyParseTime(row.RecordedAt)
		call := runHistoryCallItem{
			CallKey:        strings.TrimSpace(row.CallKey),
			ArtifactRef:    artifactRef,
			RunID:          runID,
			Operation:      strings.TrimSpace(row.Operation),
			ProviderType:   strings.TrimSpace(row.ProviderType),
			ProviderRef:    strings.TrimSpace(row.ProviderRef),
			ModelRequested: strings.TrimSpace(row.ModelRequested),
			ModelReported:  strings.TrimSpace(row.ModelReported),
			RequestID:      strings.TrimSpace(row.RequestID),
			PricingMode:    strings.TrimSpace(row.PricingMode),
			PricingVersion: strings.TrimSpace(row.PricingVersion),
			CostSource:     core.CostSource(strings.TrimSpace(row.CostSource)),
			Usage: core.UsageTotals{
				InputTokens:         row.InputTokens,
				OutputTokens:        row.OutputTokens,
				TotalTokens:         row.TotalTokens,
				ReasoningTokens:     row.ReasoningTokens,
				CacheReadTokens:     row.CacheReadTokens,
				CacheWriteTokens:    row.CacheWriteTokens,
				EstimatedInputCount: row.EstimatedInputCount,
			},
			Costs: core.CostTotals{
				EstimatedUSD:        row.EstimatedCostUSD,
				ProviderReportedUSD: row.ProviderReportedCostUSD,
				ReconciledUSD:       row.ReconciledCostUSD,
			},
			TargetNodeType: strings.TrimSpace(row.TargetNodeType),
			TargetIDs:      append([]string(nil), row.TargetIDs...),
			RecordedAt:     historyFormatTime(recordedAt, row.RecordedAt),
		}
		item.Calls = append(item.Calls, call)
		item.Usage = item.Usage.Add(call.Usage)
		item.Costs = item.Costs.Add(call.Costs)
		switch call.Operation {
		case string(core.LLMOperationSummary):
			item.SummaryCalls++
			op := historyEnsureOperationSummary(item, call.Operation)
			historyAccumulateOperation(op, call)
			item.SummaryOperation = op
		case string(core.LLMOperationEmbedding):
			item.EmbeddingCalls++
			op := historyEnsureOperationSummary(item, call.Operation)
			historyAccumulateOperation(op, call)
			item.EmbeddingOperation = op
		default:
			op := historyEnsureOperationSummary(item, call.Operation)
			historyAccumulateOperation(op, call)
		}
		if item.FirstRecordedAt == "" || (recordedAt.Before(historyParseTime(item.FirstRecordedAt)) && !recordedAt.IsZero()) {
			item.FirstRecordedAt = historyFormatTime(recordedAt, row.RecordedAt)
		}
		if item.LastRecordedAt == "" || (!recordedAt.IsZero() && recordedAt.After(historyParseTime(item.LastRecordedAt))) {
			item.LastRecordedAt = historyFormatTime(recordedAt, row.RecordedAt)
		}
	}
	runs := make([]runHistoryItem, 0, len(order))
	for _, key := range order {
		item := byKey[key]
		if item == nil {
			continue
		}
		sort.Slice(item.Calls, func(i, j int) bool {
			ti := historyParseTime(item.Calls[i].RecordedAt)
			tj := historyParseTime(item.Calls[j].RecordedAt)
			if !ti.Equal(tj) {
				return ti.Before(tj)
			}
			return item.Calls[i].CallKey < item.Calls[j].CallKey
		})
		runs = append(runs, *item)
	}
	sort.Slice(runs, func(i, j int) bool {
		ti := historyParseTime(runs[i].LastRecordedAt)
		tj := historyParseTime(runs[j].LastRecordedAt)
		if !ti.Equal(tj) {
			return ti.After(tj)
		}
		if runs[i].ArtifactRef != runs[j].ArtifactRef {
			return runs[i].ArtifactRef < runs[j].ArtifactRef
		}
		return runs[i].RunID < runs[j].RunID
	})
	if limit > 0 && len(runs) > limit {
		runs = append([]runHistoryItem(nil), runs[:limit]...)
	}
	return runs
}

// summarizeRunHistoryRecords converts in-memory call records into one run-history summary.
func summarizeRunHistoryRecords(ref core.ArtifactRef, runID string, totals *core.RunCostTotals, records []core.LLMCallRecord) runHistoryItem {
	item := runHistoryItem{
		ArtifactRef: ref.String(),
		RunID:       strings.TrimSpace(runID),
	}
	if totals != nil {
		item.SummaryCalls = totals.SummaryCalls
		item.EmbeddingCalls = totals.EmbeddingCalls
		item.Usage = totals.Usage
		item.Costs = totals.Costs
		item.LastRecordedAt = historyFormatTime(totals.UpdatedAt, totals.UpdatedAt.Format(time.RFC3339Nano))
	}
	rows := make([]llmCallHistoryRow, 0, len(records))
	for _, record := range records {
		rows = append(rows, llmCallHistoryRow{
			ArtifactRef:             record.ArtifactRef.String(),
			RunID:                   record.RunID,
			CallKey:                 record.CallKey,
			Operation:               string(record.Operation),
			ProviderType:            record.ProviderType,
			ProviderRef:             record.ProviderRef,
			ModelRequested:          record.ModelRequested,
			ModelReported:           record.ModelReported,
			RequestID:               record.RequestID,
			PricingMode:             record.OperationTelemetry.PricingMode,
			PricingVersion:          record.OperationTelemetry.PricingVersion,
			CostSource:              string(record.OperationTelemetry.CostSource),
			InputTokens:             record.OperationTelemetry.Usage.InputTokens,
			OutputTokens:            record.OperationTelemetry.Usage.OutputTokens,
			TotalTokens:             record.OperationTelemetry.Usage.TotalTokens,
			ReasoningTokens:         record.OperationTelemetry.Usage.ReasoningTokens,
			CacheReadTokens:         record.OperationTelemetry.Usage.CacheReadTokens,
			CacheWriteTokens:        record.OperationTelemetry.Usage.CacheWriteTokens,
			EstimatedInputCount:     record.OperationTelemetry.Usage.EstimatedInputCount,
			EstimatedCostUSD:        record.OperationTelemetry.Costs.EstimatedUSD,
			ProviderReportedCostUSD: record.OperationTelemetry.Costs.ProviderReportedUSD,
			ReconciledCostUSD:       record.OperationTelemetry.Costs.ReconciledUSD,
			TargetNodeType:          string(record.TargetNodeType),
			TargetIDs:               append([]string(nil), record.TargetIDs...),
			RecordedAt:              record.RecordedAt.UTC().Format(time.RFC3339Nano),
		})
	}
	summaries := summarizeRunHistoryRows(rows, 1)
	if len(summaries) == 0 {
		return item
	}
	summary := summaries[0]
	if totals != nil {
		summary.SummaryCalls = totals.SummaryCalls
		summary.EmbeddingCalls = totals.EmbeddingCalls
		summary.Usage = totals.Usage
		summary.Costs = totals.Costs
		if !totals.UpdatedAt.IsZero() {
			summary.LastRecordedAt = totals.UpdatedAt.UTC().Format(time.RFC3339Nano)
		}
	}
	return summary
}

// historyEnsureOperationSummary returns one mutable operation aggregate pointer.
func historyEnsureOperationSummary(item *runHistoryItem, operation string) *runHistoryOperationSummary {
	if item == nil {
		return nil
	}
	switch operation {
	case string(core.LLMOperationSummary):
		if item.SummaryOperation == nil {
			item.SummaryOperation = &runHistoryOperationSummary{Operation: operation}
		}
		return item.SummaryOperation
	case string(core.LLMOperationEmbedding):
		if item.EmbeddingOperation == nil {
			item.EmbeddingOperation = &runHistoryOperationSummary{Operation: operation}
		}
		return item.EmbeddingOperation
	default:
		return &runHistoryOperationSummary{Operation: operation}
	}
}

// historyAccumulateOperation adds one call into an operation aggregate.
func historyAccumulateOperation(summary *runHistoryOperationSummary, call runHistoryCallItem) {
	if summary == nil {
		return
	}
	summary.Calls++
	summary.ProviderType = historyFirstNonEmpty(summary.ProviderType, call.ProviderType)
	summary.ProviderRef = historyFirstNonEmpty(summary.ProviderRef, call.ProviderRef)
	summary.ModelRequested = historyFirstNonEmpty(summary.ModelRequested, call.ModelRequested)
	summary.ModelReported = historyFirstNonEmpty(summary.ModelReported, call.ModelReported)
	summary.PricingMode = historyFirstNonEmpty(summary.PricingMode, call.PricingMode)
	summary.PricingVersion = historyFirstNonEmpty(summary.PricingVersion, call.PricingVersion)
	if summary.CostSource == "" {
		summary.CostSource = call.CostSource
	}
	summary.Usage = summary.Usage.Add(call.Usage)
	summary.Costs = summary.Costs.Add(call.Costs)
}

// historyFirstNonEmpty returns the first non-empty trimmed value.
func historyFirstNonEmpty(values ...string) string {
	for _, value := range values {
		value = strings.TrimSpace(value)
		if value != "" {
			return value
		}
	}
	return ""
}

// historyParseTime parses one RFC3339-ish timestamp and returns zero time on failure.
func historyParseTime(value string) time.Time {
	value = strings.TrimSpace(value)
	if value == "" {
		return time.Time{}
	}
	for _, layout := range []string{time.RFC3339Nano, time.RFC3339} {
		if parsed, err := time.Parse(layout, value); err == nil {
			return parsed.UTC()
		}
	}
	return time.Time{}
}

// historyFormatTime normalizes one time for human-facing output.
func historyFormatTime(parsed time.Time, fallback string) string {
	if !parsed.IsZero() {
		return parsed.UTC().Format(time.RFC3339Nano)
	}
	return strings.TrimSpace(fallback)
}

// renderArtifactHistoryList renders artifact lineage inventory with cost rollups.
func renderArtifactHistoryList(printer *laslig.Printer, items []repoListItem) error {
	if err := printer.Section("Artifacts"); err != nil {
		return err
	}
	rows := make([][]string, 0, len(items))
	for _, item := range items {
		latestRun := ""
		latestEstimated := ""
		lineageEstimated := ""
		if item.LLMCostSummary != nil {
			latestRun = strings.TrimSpace(item.LLMCostSummary.LatestRun.RunID)
			latestEstimated = formatUSD(item.LLMCostSummary.LatestRun.Costs.EstimatedUSD)
			lineageEstimated = formatUSD(item.LLMCostSummary.Lineage.Costs.EstimatedUSD)
		}
		rows = append(rows, []string{
			item.ArtifactRef,
			emptyDash(item.EnrichmentMode),
			emptyDash(item.EnrichmentStatus),
			emptyDash(latestRun),
			emptyDash(latestEstimated),
			emptyDash(lineageEstimated),
			emptyDash(item.ProcessedAt),
		})
	}
	return printer.Table(laslig.Table{
		Title:  "Stored artifact lineages",
		Header: []string{"artifact", "mode", "status", "latest run", "latest est", "lineage est", "processed"},
		Rows:   rows,
		Empty:  "No artifact metadata found.",
	})
}

// renderArtifactHistoryDetail renders one artifact metadata detail view.
func renderArtifactHistoryDetail(printer *laslig.Printer, item repoMetadataItem) error {
	if err := printer.Section("Artifact"); err != nil {
		return err
	}
	if err := printer.KV(laslig.KV{
		Title: "Stored artifact metadata",
		Pairs: []laslig.Field{
			{Label: "artifact_ref", Value: item.ArtifactRef, Identifier: true},
			{Label: "branch", Value: emptyDash(item.Branch)},
			{Label: "source_url", Value: emptyDash(item.SourceURL)},
			{Label: "artifact_subpath", Value: emptyDash(item.ArtifactSubpath)},
			{Label: "current_snapshot", Value: historyInt(item.CurrentSnapshot)},
			{Label: "ingest_snapshot", Value: historyInt(item.IngestSnapshot)},
			{Label: "target_commit", Value: emptyDash(shortHash(item.TargetCommit))},
			{Label: "last_processed_commit", Value: emptyDash(shortHash(item.LastProcessedCommit))},
			{Label: "last_structural_commit", Value: emptyDash(shortHash(item.LastStructuralCommit))},
			{Label: "last_embedding_commit", Value: emptyDash(shortHash(item.LastEmbeddingCommit))},
			{Label: "last_enrichment_commit", Value: emptyDash(shortHash(item.LastEnrichmentCommit))},
			{Label: "latest_tag", Value: emptyDash(item.LatestTag)},
			{Label: "latest_release", Value: emptyDash(item.LatestRelease)},
			{Label: "module_version", Value: emptyDash(item.ModuleVersion)},
			{Label: "git_describe", Value: emptyDash(item.GitDescribe)},
			{Label: "enrichment_mode", Value: emptyDash(item.EnrichmentMode)},
			{Label: "embedding_mode", Value: emptyDash(item.EmbeddingMode)},
			{Label: "enrichment_status", Value: emptyDash(item.EnrichmentStatus)},
			{Label: "processed_at", Value: emptyDash(item.ProcessedAt)},
		},
	}); err != nil {
		return err
	}
	return renderArtifactCostSummaryTable(printer, item.LLMCostSummary)
}

// renderRunHistoryList renders aggregated historical run rows.
func renderRunHistoryList(printer *laslig.Printer, runs []runHistoryItem, ref core.ArtifactRef) error {
	if err := printer.Section("Runs"); err != nil {
		return err
	}
	title := "Historical LLM runs"
	if strings.TrimSpace(ref.ArtifactID) != "" {
		title = "Historical LLM runs for " + ref.String()
	}
	rows := make([][]string, 0, len(runs))
	for _, run := range runs {
		rows = append(rows, []string{
			run.ArtifactRef,
			run.RunID,
			historyCallsLabel(run),
			formatUSD(run.Costs.EstimatedUSD),
			formatUSD(run.Costs.ProviderReportedUSD),
			historyOperationLabel(run),
			emptyDash(run.LastRecordedAt),
		})
	}
	return printer.Table(laslig.Table{
		Title:  title,
		Header: []string{"artifact", "run", "calls", "estimated", "provider", "lanes", "updated"},
		Rows:   rows,
		Empty:  "No durable llm.Call history found for the requested scope.",
	})
}

// renderRunHistoryDetail renders one or more detailed run records.
func renderRunHistoryDetail(printer *laslig.Printer, runs []runHistoryItem) error {
	if len(runs) == 0 {
		return printer.Notice(laslig.Notice{
			Level: laslig.NoticeWarningLevel,
			Title: "No run history",
			Body:  "No durable llm.Call rows matched the requested run.",
		})
	}
	for index, run := range runs {
		if err := printer.Section("Run"); err != nil {
			return err
		}
		if err := renderOneRunHistoryDetail(printer, run); err != nil {
			return err
		}
		if index < len(runs)-1 {
			if err := printer.Notice(laslig.Notice{
				Level: laslig.NoticeInfoLevel,
				Title: "Additional match",
				Body:  "The requested run id matched another artifact lineage too; the next section renders that record.",
			}); err != nil {
				return err
			}
		}
	}
	return nil
}

// renderOneRunHistoryDetail renders one detailed run record.
func renderOneRunHistoryDetail(printer *laslig.Printer, run runHistoryItem) error {
	if err := printer.KV(laslig.KV{
		Title: "Run totals",
		Pairs: []laslig.Field{
			{Label: "artifact_ref", Value: run.ArtifactRef, Identifier: true},
			{Label: "run_id", Value: run.RunID, Identifier: true},
			{Label: "summary_calls", Value: strconv.Itoa(run.SummaryCalls)},
			{Label: "embedding_calls", Value: strconv.Itoa(run.EmbeddingCalls)},
			{Label: "input_tokens", Value: historyInt64(run.Usage.InputTokens)},
			{Label: "output_tokens", Value: historyInt64(run.Usage.OutputTokens)},
			{Label: "total_tokens", Value: historyInt64(run.Usage.TotalTokens)},
			{Label: "estimated_inputs", Value: historyInt64(run.Usage.EstimatedInputCount)},
			{Label: "estimated_usd", Value: formatUSD(run.Costs.EstimatedUSD)},
			{Label: "provider_usd", Value: formatUSD(run.Costs.ProviderReportedUSD)},
			{Label: "reconciled_usd", Value: formatUSD(run.Costs.ReconciledUSD)},
			{Label: "first_recorded_at", Value: emptyDash(run.FirstRecordedAt)},
			{Label: "last_recorded_at", Value: emptyDash(run.LastRecordedAt)},
		},
	}); err != nil {
		return err
	}
	if err := printer.Table(laslig.Table{
		Title:  "Operation lanes",
		Header: []string{"lane", "calls", "provider", "model", "pricing", "estimated", "provider", "tokens"},
		Rows:   historyOperationRows(run),
		Empty:  "No operation lanes recorded.",
	}); err != nil {
		return err
	}
	return printer.Table(laslig.Table{
		Title:  "Provider calls",
		Header: []string{"call", "op", "provider", "model", "estimated", "provider", "tokens", "targets", "recorded"},
		Rows:   historyCallRows(run.Calls),
		Empty:  "No individual provider calls recorded.",
	})
}

// renderArtifactCostSummaryTable renders one artifact cost rollup table.
func renderArtifactCostSummaryTable(printer *laslig.Printer, summary *core.LLMCostSummary) error {
	rows := artifactCostRows(summary)
	return printer.Table(laslig.Table{
		Title:  "LLM cost",
		Header: []string{"scope", "run", "provider calls", "failures", "duration", "estimated usd", "provider usd", "updated"},
		Rows:   rows,
		Empty:  "No cost rollup stored for this artifact.",
	})
}

// renderInspectCompletionSummary renders one final inspect/update run summary via laslig.
func renderInspectCompletionSummary(artifactRef core.ArtifactRef, runID string, mode string, snapshot int64, commit string, totals *core.RunCostTotals, calls []core.LLMCallRecord) error {
	printer := newCLIPrinter()
	if err := printer.Section("Inspect result"); err != nil {
		return err
	}
	run := summarizeRunHistoryRecords(artifactRef, runID, totals, calls)
	if err := printer.KV(laslig.KV{
		Title: "Completed run",
		Pairs: []laslig.Field{
			{Label: "artifact_ref", Value: artifactRef.String(), Identifier: true},
			{Label: "run_id", Value: strings.TrimSpace(runID), Identifier: true},
			{Label: "mode", Value: emptyDash(strings.TrimSpace(mode))},
			{Label: "snapshot", Value: historyInt(snapshot)},
			{Label: "commit", Value: emptyDash(shortHash(commit))},
			{Label: "summary_calls", Value: strconv.Itoa(run.SummaryCalls)},
			{Label: "embedding_calls", Value: strconv.Itoa(run.EmbeddingCalls)},
			{Label: "input_tokens", Value: historyInt64(run.Usage.InputTokens)},
			{Label: "output_tokens", Value: historyInt64(run.Usage.OutputTokens)},
			{Label: "total_tokens", Value: historyInt64(run.Usage.TotalTokens)},
			{Label: "estimated_usd", Value: formatUSD(run.Costs.EstimatedUSD)},
			{Label: "provider_usd", Value: formatUSD(run.Costs.ProviderReportedUSD)},
			{Label: "reconciled_usd", Value: formatUSD(run.Costs.ReconciledUSD)},
			{Label: "updated", Value: emptyDash(run.LastRecordedAt)},
		},
	}); err != nil {
		return err
	}
	return printer.Table(laslig.Table{
		Title:  "LLM lanes",
		Header: []string{"lane", "calls", "provider", "model", "pricing", "estimated", "provider", "tokens"},
		Rows:   historyOperationRows(run),
		Empty:  "This run did not record any LLM call telemetry.",
	})
}

// renderUpdateCompletionSummary renders one final update command success notice.
func renderUpdateCompletionSummary(executed int) error {
	return newCLIPrinter().Notice(laslig.Notice{
		Level: laslig.NoticeSuccessLevel,
		Title: "Update complete",
		Body:  fmt.Sprintf("Executed %d update(s).", executed),
	})
}

// newCLIPrinter constructs the default non-TUI CLI printer.
func newCLIPrinter() *laslig.Printer {
	return laslig.New(os.Stdout, laslig.Policy{
		Format: laslig.FormatAuto,
		Style:  laslig.StyleAuto,
	})
}

// artifactCostRows converts one cost summary into table rows.
func artifactCostRows(summary *core.LLMCostSummary) [][]string {
	if summary == nil {
		return nil
	}
	rows := make([][]string, 0, 2)
	if !summary.LatestRun.IsZero() {
		rows = append(rows, []string{
			"latest run",
			emptyDash(summary.LatestRun.RunID),
			historyCallsText(summary.LatestRun.SummaryCalls, summary.LatestRun.EmbeddingCalls),
			historyFailuresText(summary.LatestRun.SummaryFailures, summary.LatestRun.EmbeddingFailures, summary.LatestRun.InvalidSummaryPayloads),
			historyDurationText(summary.LatestRun.DurationMS),
			formatUSD(summary.LatestRun.Costs.EstimatedUSD),
			formatUSD(summary.LatestRun.Costs.ProviderReportedUSD),
			emptyDash(summary.LatestRun.UpdatedAt.UTC().Format(time.RFC3339Nano)),
		})
	}
	if !summary.Lineage.IsZero() {
		rows = append(rows, []string{
			"lineage",
			emptyDash(summary.Lineage.RunID),
			historyCallsText(summary.Lineage.SummaryCalls, summary.Lineage.EmbeddingCalls),
			historyFailuresText(summary.Lineage.SummaryFailures, summary.Lineage.EmbeddingFailures, summary.Lineage.InvalidSummaryPayloads),
			historyDurationText(summary.Lineage.DurationMS),
			formatUSD(summary.Lineage.Costs.EstimatedUSD),
			formatUSD(summary.Lineage.Costs.ProviderReportedUSD),
			emptyDash(summary.Lineage.UpdatedAt.UTC().Format(time.RFC3339Nano)),
		})
	}
	return rows
}

// historyOperationRows converts one run into operation summary table rows.
func historyOperationRows(run runHistoryItem) [][]string {
	rows := make([][]string, 0, 2)
	for _, op := range []*runHistoryOperationSummary{run.SummaryOperation, run.EmbeddingOperation} {
		if op == nil {
			continue
		}
		rows = append(rows, []string{
			emptyDash(op.Operation),
			strconv.Itoa(op.Calls),
			emptyDash(historyProviderLabel(op.ProviderType, op.ProviderRef)),
			emptyDash(historyModelLabel(op.ModelReported, op.ModelRequested)),
			emptyDash(historyPricingLabel(op.CostSource, op.PricingMode, op.PricingVersion)),
			formatUSD(op.Costs.EstimatedUSD),
			formatUSD(op.Costs.ProviderReportedUSD),
			historyInt64(op.Usage.TotalTokens),
		})
	}
	return rows
}

// historyCallRows converts per-call detail into table rows.
func historyCallRows(calls []runHistoryCallItem) [][]string {
	rows := make([][]string, 0, len(calls))
	for _, call := range calls {
		rows = append(rows, []string{
			emptyDash(call.CallKey),
			emptyDash(call.Operation),
			emptyDash(historyProviderLabel(call.ProviderType, call.ProviderRef)),
			emptyDash(historyModelLabel(call.ModelReported, call.ModelRequested)),
			formatUSD(call.Costs.EstimatedUSD),
			formatUSD(call.Costs.ProviderReportedUSD),
			historyInt64(call.Usage.TotalTokens),
			historyTargetLabel(call.TargetNodeType, len(call.TargetIDs)),
			emptyDash(call.RecordedAt),
		})
	}
	return rows
}

// historyCallsLabel renders one compact call count label.
func historyCallsLabel(run runHistoryItem) string {
	return historyCallsText(run.SummaryCalls, run.EmbeddingCalls)
}

// historyCallsText renders one compact summary/embedding count label.
func historyCallsText(summaryCalls int, embeddingCalls int) string {
	parts := make([]string, 0, 2)
	if summaryCalls > 0 {
		parts = append(parts, fmt.Sprintf("s:%d", summaryCalls))
	}
	if embeddingCalls > 0 {
		parts = append(parts, fmt.Sprintf("e:%d", embeddingCalls))
	}
	if len(parts) == 0 {
		return "-"
	}
	return strings.Join(parts, " ")
}

// historyFailuresText renders summary/embedding failure counts plus invalid payload rejections.
func historyFailuresText(summaryFailures int, embeddingFailures int, invalidPayloads int) string {
	parts := make([]string, 0, 3)
	if summaryFailures > 0 {
		summaryText := fmt.Sprintf("summary total %d", summaryFailures)
		if invalidPayloads > 0 {
			summaryText += fmt.Sprintf(" (invalid subset %d)", invalidPayloads)
		}
		parts = append(parts, summaryText)
	}
	if embeddingFailures > 0 {
		parts = append(parts, fmt.Sprintf("embedding %d", embeddingFailures))
	}
	if summaryFailures == 0 && invalidPayloads > 0 {
		parts = append(parts, fmt.Sprintf("invalid subset %d", invalidPayloads))
	}
	if len(parts) == 0 {
		return "-"
	}
	return strings.Join(parts, ", ")
}

// historyDurationText renders one millisecond duration as a human-readable string.
func historyDurationText(durationMS int64) string {
	if durationMS <= 0 {
		return "-"
	}
	return (time.Duration(durationMS) * time.Millisecond).String()
}

// historyOperationLabel renders one compact lane label for list tables.
func historyOperationLabel(run runHistoryItem) string {
	parts := make([]string, 0, 2)
	if run.SummaryOperation != nil {
		parts = append(parts, "summary="+historyProviderLabel(run.SummaryOperation.ProviderType, run.SummaryOperation.ProviderRef))
	}
	if run.EmbeddingOperation != nil {
		parts = append(parts, "embedding="+historyProviderLabel(run.EmbeddingOperation.ProviderType, run.EmbeddingOperation.ProviderRef))
	}
	if len(parts) == 0 {
		return "-"
	}
	return strings.Join(parts, " | ")
}

// historyProviderLabel renders one provider/provider_ref display label.
func historyProviderLabel(providerType string, providerRef string) string {
	if strings.TrimSpace(providerRef) != "" {
		return strings.TrimSpace(providerRef)
	}
	return strings.TrimSpace(providerType)
}

// historyModelLabel renders one model display label.
func historyModelLabel(reported string, requested string) string {
	if strings.TrimSpace(reported) != "" {
		return strings.TrimSpace(reported)
	}
	return strings.TrimSpace(requested)
}

// historyPricingLabel renders one compact pricing provenance label.
func historyPricingLabel(source core.CostSource, mode string, version string) string {
	parts := make([]string, 0, 3)
	if strings.TrimSpace(string(source)) != "" {
		parts = append(parts, strings.TrimSpace(string(source)))
	}
	if strings.TrimSpace(mode) != "" {
		parts = append(parts, strings.TrimSpace(mode))
	}
	if strings.TrimSpace(version) != "" {
		parts = append(parts, strings.TrimSpace(version))
	}
	if len(parts) == 0 {
		return "-"
	}
	return strings.Join(parts, " / ")
}

// historyTargetLabel renders one compact target summary.
func historyTargetLabel(nodeType string, count int) string {
	if strings.TrimSpace(nodeType) == "" && count == 0 {
		return "-"
	}
	if strings.TrimSpace(nodeType) == "" {
		return strconv.Itoa(count)
	}
	return fmt.Sprintf("%s:%d", strings.TrimSpace(nodeType), count)
}

// historyInt formats one artifact snapshot integer.
func historyInt(value int64) string {
	if value == 0 {
		return "-"
	}
	return strconv.FormatInt(value, 10)
}

// historyInt64 formats one integer-like quantity.
func historyInt64(value int64) string {
	if value == 0 {
		return "-"
	}
	return strconv.FormatInt(value, 10)
}

// formatUSD renders one USD amount with trimmed precision.
func formatUSD(value float64) string {
	if value == 0 {
		return "-"
	}
	return "$" + strings.TrimSpace(strconv.FormatFloat(value, 'f', -1, 64))
}

// emptyDash normalizes empty strings to a readable placeholder.
func emptyDash(value string) string {
	value = strings.TrimSpace(value)
	if value == "" {
		return "-"
	}
	return value
}
