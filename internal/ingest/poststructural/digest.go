// Package poststructural centralizes task and prior-enrichment reuse helpers shared by post-structural ingest modes.
package poststructural

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"sort"

	"github.com/evanmschultz/hylla/internal/core"
)

// digestPayload captures stable fields used to compute input digests.
type digestPayload struct {
	NodeType  string       `json:"node_type"`
	BlockKind string       `json:"block_kind,omitempty"`
	Template  string       `json:"template"`
	Content   string       `json:"content"`
	Docstring string       `json:"docstring"`
	Context   []digestItem `json:"context"`
	External  []digestItem `json:"external_docs"`
	Version   []digestItem `json:"version_context"`
}

// digestItem captures a context ID and its text.
type digestItem struct {
	ID   string `json:"id"`
	Text string `json:"text"`
}

// InputDigest computes a stable digest for post-structural inputs and prior-enrichment reuse checks.
func InputDigest(nodeType core.EnrichmentNodeType, kind core.BlockKind, templateName string, content string, docstring string, context map[string]string, externalDocs map[string]string, versionContext map[string]string) (string, error) {
	payload := digestPayload{
		NodeType:  string(nodeType),
		BlockKind: string(kind),
		Template:  templateName,
		Content:   content,
		Docstring: docstring,
		Context:   mapToDigestItems(context),
		External:  mapToDigestItems(externalDocs),
		Version:   mapToDigestItems(versionContext),
	}
	raw, err := json.Marshal(payload)
	if err != nil {
		return "", err
	}
	sum := sha256.Sum256(raw)
	return hex.EncodeToString(sum[:]), nil
}

// mapToDigestItems converts a string map to a sorted digest item slice.
func mapToDigestItems(values map[string]string) []digestItem {
	if len(values) == 0 {
		return nil
	}
	items := make([]digestItem, 0, len(values))
	for id, text := range values {
		items = append(items, digestItem{ID: id, Text: text})
	}
	sort.Slice(items, func(i, j int) bool {
		return items[i].ID < items[j].ID
	})
	return items
}
