// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"strings"
	"sync"

	"github.com/evanmschultz/hylla/internal/core"
)

const (
	// enrichmentProgressStart is the ingest progress value where enrichment begins.
	enrichmentProgressStart = 65
	// enrichmentProgressSpan is the progress range reserved for enrichment updates.
	enrichmentProgressSpan = 25
)

// ingestProgressReporter bridges ingest progress updates to MCP task updates.
type ingestProgressReporter struct {
	state *taskState
	base  int
	span  int
	phase core.ProgressPhase
	mu    sync.Mutex
	last  int
}

// newIngestProgressReporter builds a progress reporter for task updates.
func newIngestProgressReporter(state *taskState, base int, span int, phase core.ProgressPhase) core.ProgressReporter {
	if state == nil {
		return nil
	}
	reporter := &ingestProgressReporter{
		state: state,
		base:  base,
		span:  span,
		phase: phase,
		last:  base,
	}
	return reporter.Report
}

// Report emits task progress updates mapped to the ingest progress range.
func (r *ingestProgressReporter) Report(update core.ProgressUpdate) {
	if r == nil || r.state == nil {
		return
	}
	if update.Total <= 0 {
		return
	}
	completed := update.Completed
	if completed < 0 {
		completed = 0
	}
	if completed > update.Total {
		completed = update.Total
	}
	progress := r.base
	if r.span > 0 {
		progress = r.base + (r.span*completed)/update.Total
	}
	maxProgress := r.base + r.span
	if progress > maxProgress {
		progress = maxProgress
	}
	message := strings.TrimSpace(update.Message)
	if message == "" {
		phase := update.Phase
		if phase == "" {
			phase = r.phase
		}
		if phase == "" {
			phase = core.ProgressPhaseEnrichment
		}
		message = fmt.Sprintf("%s %d/%d", phase, completed, update.Total)
	}

	r.mu.Lock()
	if progress < r.last {
		progress = r.last
	} else {
		r.last = progress
	}
	r.mu.Unlock()

	r.state.Update(progress, 100, message)
}
