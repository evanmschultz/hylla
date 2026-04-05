// Package enrichment orchestrates LLM summaries and embeddings after structural ingest.
package enrichment

import (
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest/poststructural"
)

// InputDigest computes a stable digest for enrichment inputs and reuse invalidation.
func InputDigest(nodeType core.EnrichmentNodeType, kind core.BlockKind, templateName string, content string, docstring string, context map[string]string, externalDocs map[string]string, versionContext map[string]string) (string, error) {
	return poststructural.InputDigest(nodeType, kind, templateName, content, docstring, context, externalDocs, versionContext)
}
