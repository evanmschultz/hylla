// Package cli wires CLI commands to application services.
package cli

import (
	"encoding/json"
	"fmt"
	"strings"
)

// referenceItem captures one flattened refs.find result row.
type referenceItem struct {
	ID          string `json:"id"`
	ArtifactRef string `json:"artifact_ref"`
	Branch      string `json:"branch,omitempty"`
	SourceID    string `json:"source_id,omitempty"`
	ParentID    string `json:"parent_id,omitempty"`
	FilePath    string `json:"file_path,omitempty"`
	BlockKind   string `json:"block_kind,omitempty"`
}

// referencesDedupe summarizes flattened refs.find counts.
type referencesDedupe struct {
	Total      int `json:"total"`
	Unique     int `json:"unique"`
	Duplicates int `json:"duplicates"`
}

// findReferencesPayload wraps the Dgraph response for refs.find.
type findReferencesPayload struct {
	Root []map[string]any `json:"root"`
}

// decodeFindReferencesPayload extracts the refs.find payload from a Dgraph response.
func decodeFindReferencesPayload(raw []byte) (findReferencesPayload, error) {
	var envelope struct {
		Data json.RawMessage `json:"data"`
	}
	if err := json.Unmarshal(raw, &envelope); err == nil && len(envelope.Data) > 0 {
		var payload findReferencesPayload
		if err := json.Unmarshal(envelope.Data, &payload); err != nil {
			return findReferencesPayload{}, fmt.Errorf("decode refs data: %w", err)
		}
		return payload, nil
	}
	var payload findReferencesPayload
	if err := json.Unmarshal(raw, &payload); err != nil {
		return findReferencesPayload{}, fmt.Errorf("decode refs: %w", err)
	}
	return payload, nil
}

// flattenFindReferences returns the root node, unique refs, and dedupe counts for refs.find output.
func flattenFindReferences(raw []byte) (*referenceItem, []referenceItem, referencesDedupe, error) {
	payload, err := decodeFindReferencesPayload(raw)
	if err != nil {
		return nil, nil, referencesDedupe{}, err
	}
	if len(payload.Root) == 0 {
		return nil, nil, referencesDedupe{}, nil
	}
	root := referenceItemFromNode(payload.Root[0])
	seen := make(map[string]referenceItem)
	total := 0
	for _, node := range payload.Root {
		children, ok := node["refs"].([]any)
		if !ok {
			continue
		}
		for _, child := range children {
			childNode, ok := child.(map[string]any)
			if !ok {
				continue
			}
			total++
			item := referenceItemFromNode(childNode)
			if item.ID == "" {
				continue
			}
			key := referenceItemKey(item)
			if _, ok := seen[key]; ok {
				continue
			}
			seen[key] = item
		}
	}
	results := make([]referenceItem, 0, len(seen))
	for _, item := range seen {
		results = append(results, item)
	}
	return &root, results, referencesDedupe{
		Total:      total,
		Unique:     len(results),
		Duplicates: total - len(results),
	}, nil
}

// referenceItemFromNode converts one decoded Dgraph node into a flattened refs item.
func referenceItemFromNode(node map[string]any) referenceItem {
	return referenceItem{
		ID:          stringField(node, "id"),
		ArtifactRef: stringField(node, "artifact_ref"),
		Branch:      stringField(node, "branch"),
		SourceID:    stringField(node, "source_id"),
		ParentID:    stringField(node, "parent_id"),
		FilePath:    stringField(node, "file_path"),
		BlockKind:   stringField(node, "block_kind"),
	}
}

// referenceItemKey returns a stable dedupe key for refs items.
func referenceItemKey(item referenceItem) string {
	return strings.TrimSpace(item.ArtifactRef) + "\x00" + strings.TrimSpace(item.Branch) + "\x00" + strings.TrimSpace(item.ID)
}

// defaultReferenceTraversalScope selects the least-surprising default scope for refs.find.
func defaultReferenceTraversalScope(nodeType string, direction string) string {
	if strings.EqualFold(strings.TrimSpace(direction), "inbound") && strings.EqualFold(strings.TrimSpace(nodeType), "package") {
		return traversalScopeGlobal
	}
	return traversalScopeArtifact
}
