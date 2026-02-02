// Package embeddings runs embedding-only enrichment workflows.
package embeddings

import (
	"context"
	"fmt"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Storage defines the storage operations required for embedding-only runs.
type Storage interface {
	// LoadBlockEnrichmentInputs returns block inputs for embedding generation.
	LoadBlockEnrichmentInputs(ctx context.Context, repoRef core.RepoRef, ids []string, snapshot int64) (map[string]core.EnrichmentInput, error)
	// LoadPackageEnrichmentInputs returns package inputs for embedding generation.
	LoadPackageEnrichmentInputs(ctx context.Context, repoRef core.RepoRef, ids []string, snapshot int64) (map[string]core.EnrichmentInput, error)
	// LoadProjectEnrichmentInputs returns project inputs for embedding generation.
	LoadProjectEnrichmentInputs(ctx context.Context, repoRef core.RepoRef, ids []string, snapshot int64) (map[string]core.EnrichmentInput, error)
	// WriteEnrichment persists embedding updates.
	WriteEnrichment(ctx context.Context, updates []core.EnrichmentUpdate) error
}

// Embedder defines the embedding provider surface used by this service.
type Embedder interface {
	// Embed generates embeddings for the provided inputs.
	Embed(ctx context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error)
}

// Service orchestrates embedding-only runs.
type Service struct {
	storage  Storage      // storage persists embedding updates.
	embedder Embedder     // embedder produces embeddings.
	logger   ports.Logger // logger reports embed lifecycle events.
}

// Request describes an embedding-only run for a snapshot.
type Request struct {
	RepoRef               core.RepoRef  // RepoRef scopes the embedding run.
	RunID                 string        // RunID tags the embedding run.
	VersionStart          int64         // VersionStart is the snapshot to embed.
	BlockIDs              []string      // BlockIDs lists block IDs to embed.
	PackageIDs            []string      // PackageIDs lists package IDs to embed.
	ProjectIDs            []string      // ProjectIDs lists project IDs to embed.
	EmbeddingModel        string        // EmbeddingModel selects the embedding model.
	EmbeddingDimensions   int           // EmbeddingDimensions selects embedding size when supported.
	EmbeddingRetryMax     int           // EmbeddingRetryMax overrides provider retries.
	EmbeddingBudgetCalls  int           // EmbeddingBudgetCalls caps embedding API calls.
	EmbeddingBudgetInputs int           // EmbeddingBudgetInputs caps total embedding inputs.
	Timeout               time.Duration // Timeout bounds provider calls.
}

// NewService constructs an embedding-only service.
func NewService(storage Storage, embedder Embedder, logger ports.Logger) (*Service, error) {
	if storage == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	if embedder == nil {
		return nil, fmt.Errorf("embedder is nil")
	}
	if logger == nil {
		return nil, fmt.Errorf("logger is nil")
	}
	return &Service{storage: storage, embedder: embedder, logger: logger}, nil
}

// Run executes the embedding-only workflow for the requested nodes.
func (s *Service) Run(ctx context.Context, req Request) error {
	if s == nil {
		return fmt.Errorf("service is nil")
	}
	if req.RepoRef.RepoID == "" || req.VersionStart == 0 {
		return fmt.Errorf("repo_ref or version_start is empty")
	}
	if strings.TrimSpace(req.EmbeddingModel) == "" {
		return fmt.Errorf("embedding model is empty")
	}

	budget := newEmbeddingBudget(req)
	updates := make([]core.EnrichmentUpdate, 0, len(req.BlockIDs)+len(req.PackageIDs)+len(req.ProjectIDs))

	if len(req.BlockIDs) > 0 {
		inputs, err := s.storage.LoadBlockEnrichmentInputs(ctx, req.RepoRef, req.BlockIDs, req.VersionStart)
		if err != nil {
			return err
		}
		blockUpdates, err := s.embedInputs(ctx, req, inputs, budget)
		if err != nil {
			return err
		}
		updates = append(updates, blockUpdates...)
	}
	if len(req.PackageIDs) > 0 {
		inputs, err := s.storage.LoadPackageEnrichmentInputs(ctx, req.RepoRef, req.PackageIDs, req.VersionStart)
		if err != nil {
			return err
		}
		packageUpdates, err := s.embedInputs(ctx, req, inputs, budget)
		if err != nil {
			return err
		}
		updates = append(updates, packageUpdates...)
	}
	if len(req.ProjectIDs) > 0 {
		inputs, err := s.storage.LoadProjectEnrichmentInputs(ctx, req.RepoRef, req.ProjectIDs, req.VersionStart)
		if err != nil {
			return err
		}
		projectUpdates, err := s.embedInputs(ctx, req, inputs, budget)
		if err != nil {
			return err
		}
		updates = append(updates, projectUpdates...)
	}
	if len(updates) == 0 {
		return nil
	}
	return s.storage.WriteEnrichment(ctx, updates)
}

// embedInputs generates embeddings for a map of enrichment inputs.
func (s *Service) embedInputs(ctx context.Context, req Request, inputs map[string]core.EnrichmentInput, budget *embeddingBudget) ([]core.EnrichmentUpdate, error) {
	updates := make([]core.EnrichmentUpdate, 0, len(inputs))
	for _, input := range inputs {
		update, ok, err := s.embedInput(ctx, req, input, budget)
		if err != nil {
			return nil, err
		}
		if ok {
			updates = append(updates, update)
		}
	}
	return updates, nil
}

// embedInput performs embedding generation for a single node.
func (s *Service) embedInput(ctx context.Context, req Request, input core.EnrichmentInput, budget *embeddingBudget) (core.EnrichmentUpdate, bool, error) {
	content := strings.TrimSpace(input.Content)
	docstring := strings.TrimSpace(input.Docstring)
	if content == "" && docstring == "" {
		return core.EnrichmentUpdate{}, false, nil
	}
	parts := make([]string, 0, 2)
	contentIndex := -1
	if content != "" {
		contentIndex = len(parts)
		parts = append(parts, content)
	}
	docIndex := -1
	if docstring != "" {
		docIndex = len(parts)
		parts = append(parts, docstring)
	}
	if err := budget.consume(len(parts)); err != nil {
		return core.EnrichmentUpdate{}, false, err
	}
	result, err := s.embedder.Embed(ctx, core.EmbeddingRequest{
		Model:      req.EmbeddingModel,
		Inputs:     parts,
		Dimensions: req.EmbeddingDimensions,
		Timeout:    req.Timeout,
		RetryMax:   req.EmbeddingRetryMax,
	})
	if err != nil {
		return core.EnrichmentUpdate{}, false, err
	}
	contentEmbedding := pickVector(result.Vectors, contentIndex)
	docstringEmbedding := pickVector(result.Vectors, docIndex)
	docstringAccuracy := core.DocstringAccuracyUnknown
	docstringCompleteness := core.DocstringCompletenessUnknown
	if docstring == "" {
		docstringAccuracy = core.DocstringAccuracyNotApplicable
		docstringCompleteness = core.DocstringCompletenessNotApplicable
	}
	update := core.EnrichmentUpdate{
		RepoRef:               req.RepoRef,
		ID:                    input.ID,
		NodeType:              input.NodeType,
		VersionStart:          req.VersionStart,
		Summary:               "",
		SummaryEmbedding:      nil,
		ContentEmbedding:      contentEmbedding,
		DocstringEmbedding:    docstringEmbedding,
		DocstringAccuracy:     docstringAccuracy,
		DocstringCompleteness: docstringCompleteness,
		Enriched:              false,
		EnrichmentModel:       core.EnrichmentModel{Model: req.EmbeddingModel},
		EnrichmentRunID:       req.RunID,
	}
	return update, true, nil
}

// pickVector safely returns the vector at index when available.
func pickVector(vectors [][]float32, idx int) []float32 {
	if idx < 0 || idx >= len(vectors) {
		return nil
	}
	return vectors[idx]
}

// embeddingBudget tracks embedding call limits.
type embeddingBudget struct {
	limitCalls      bool // limitCalls enforces call budgets.
	limitInputs     bool // limitInputs enforces input budgets.
	remainingCalls  int  // remainingCalls tracks available calls.
	remainingInputs int  // remainingInputs tracks available inputs.
}

// newEmbeddingBudget initializes embedding call limits from the request.
func newEmbeddingBudget(req Request) *embeddingBudget {
	return &embeddingBudget{
		limitCalls:      req.EmbeddingBudgetCalls > 0,
		limitInputs:     req.EmbeddingBudgetInputs > 0,
		remainingCalls:  req.EmbeddingBudgetCalls,
		remainingInputs: req.EmbeddingBudgetInputs,
	}
}

// consume decrements remaining budget and errors when limits are exceeded.
func (b *embeddingBudget) consume(inputs int) error {
	if b == nil {
		return nil
	}
	if b.limitCalls {
		if b.remainingCalls <= 0 {
			return fmt.Errorf("embedding budget calls exceeded")
		}
		b.remainingCalls--
	}
	if b.limitInputs {
		if inputs > b.remainingInputs {
			return fmt.Errorf("embedding budget inputs exceeded")
		}
		b.remainingInputs -= inputs
	}
	return nil
}
