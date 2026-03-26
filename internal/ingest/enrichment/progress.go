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
		s.logger.Debug("enrichment progress", "phase", update.Phase, "completed", update.Completed, "total", update.Total, "message", update.Message)
		return
	}
	s.logger.Debug("enrichment progress", "phase", update.Phase, "completed", update.Completed, "total", update.Total, "message", update.Message)
}
