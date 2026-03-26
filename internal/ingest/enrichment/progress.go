// Package enrichment orchestrates LLM summaries and embeddings after structural ingest.
package enrichment

import (
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// reportProgress emits enrichment progress updates through the configured reporter.
func (s *Service) reportProgress(req Request, update core.ProgressUpdate) {
	if s == nil {
		return
	}
	if update.Phase == "" {
		update.Phase = core.ProgressPhaseEnrichment
	}
	if update.Total <= 0 {
		return
	}
	if strings.TrimSpace(update.Message) == "" {
		update.Message = fmt.Sprintf("%s %d/%d", update.Phase, update.Completed, update.Total)
	}
	if req.Progress != nil {
		req.Progress(update)
	}
	if !shouldLogProgress(update.Completed, update.Total) {
		return
	}
	s.logger.Debug("enrichment progress", "phase", update.Phase, "completed", update.Completed, "total", update.Total, "message", update.Message)
}

// shouldLogProgress reports whether one progress update crosses a useful debug milestone.
func shouldLogProgress(completed int, total int) bool {
	if total <= 0 {
		return false
	}
	if completed <= 0 || completed >= total {
		return true
	}
	if total <= 10 {
		return true
	}
	step := total / 10
	if step < 10 {
		step = 10
	}
	return completed%step == 0
}
