// Package cli wires CLI commands to application services.
package cli

import (
	"encoding/json"
	"fmt"
	"strings"
)

// graphNavItem captures a flattened graph navigation node.
type graphNavItem struct {
	ID          string `json:"id"`
	ArtifactRef string `json:"artifact_ref"`
	Branch      string `json:"branch,omitempty"`
	ParentID    string `json:"parent_id,omitempty"`
	FilePath    string `json:"file_path,omitempty"`
	BlockKind   string `json:"block_kind,omitempty"`
	TailSymbol  string `json:"tail_symbol,omitempty"`
	Visibility  string `json:"visibility,omitempty"`
	Internal    bool   `json:"internal,omitempty"`
	IsTest      bool   `json:"is_test,omitempty"`
}

// graphNavDedupe summarizes dedupe counts for graph navigation.
type graphNavDedupe struct {
	Total      int `json:"total"`
	Unique     int `json:"unique"`
	Duplicates int `json:"duplicates"`
}

// dedupeGraphNav flattens graph nav results into unique nodes.
func dedupeGraphNav(raw []byte, edge string) ([]graphNavItem, graphNavDedupe, error) {
	edge = strings.TrimSpace(edge)
	payload, err := decodeGraphNavPayload(raw)
	if err != nil {
		return nil, graphNavDedupe{}, err
	}
	seen := map[string]graphNavItem{}
	total := 0
	var walk func(node map[string]any)
	walk = func(node map[string]any) {
		if node == nil {
			return
		}
		total++
		item := graphNavItem{
			ID:          stringField(node, "id"),
			ArtifactRef: stringField(node, "artifact_ref"),
			Branch:      stringField(node, "branch"),
			ParentID:    stringField(node, "parent_id"),
			FilePath:    stringField(node, "file_path"),
			BlockKind:   stringField(node, "block_kind"),
			TailSymbol:  stringField(node, "tail_symbol"),
			Visibility:  stringField(node, "visibility"),
			Internal:    boolField(node, "internal"),
			IsTest:      boolField(node, "is_test"),
		}
		if item.ID != "" {
			key := graphNavKey(item)
			if _, ok := seen[key]; !ok {
				seen[key] = item
			}
		}
		if edge == "" {
			return
		}
		children, ok := node[edge]
		if !ok {
			return
		}
		list, ok := children.([]any)
		if !ok {
			return
		}
		for _, child := range list {
			childNode, ok := child.(map[string]any)
			if !ok {
				continue
			}
			walk(childNode)
		}
	}
	for _, node := range payload.Nav {
		walk(node)
	}
	results := make([]graphNavItem, 0, len(seen))
	for _, item := range seen {
		results = append(results, item)
	}
	dedupe := graphNavDedupe{
		Total:      total,
		Unique:     len(seen),
		Duplicates: total - len(seen),
	}
	return results, dedupe, nil
}

// graphNavKey returns a stable dedupe key for nav items.
func graphNavKey(item graphNavItem) string {
	return strings.TrimSpace(item.ArtifactRef) + "\x00" + strings.TrimSpace(item.Branch) + "\x00" + strings.TrimSpace(item.ID)
}

// graphNavPayload wraps the Dgraph response for graph nav.
type graphNavPayload struct {
	Nav []map[string]any `json:"nav"`
}

// decodeGraphNavPayload extracts the nav payload from a Dgraph response.
func decodeGraphNavPayload(raw []byte) (graphNavPayload, error) {
	var envelope struct {
		Data json.RawMessage `json:"data"`
	}
	if err := json.Unmarshal(raw, &envelope); err == nil && len(envelope.Data) > 0 {
		var payload graphNavPayload
		if err := json.Unmarshal(envelope.Data, &payload); err != nil {
			return graphNavPayload{}, fmt.Errorf("decode graph nav data: %w", err)
		}
		return payload, nil
	}
	var payload graphNavPayload
	if err := json.Unmarshal(raw, &payload); err != nil {
		return graphNavPayload{}, fmt.Errorf("decode graph nav: %w", err)
	}
	return payload, nil
}

// stringField extracts a string field from a JSON map.
func stringField(node map[string]any, key string) string {
	value, ok := node[key]
	if !ok {
		return ""
	}
	switch typed := value.(type) {
	case string:
		return strings.TrimSpace(typed)
	default:
		return strings.TrimSpace(fmt.Sprint(typed))
	}
}

// boolField extracts a boolean field from a JSON map.
func boolField(node map[string]any, key string) bool {
	value, ok := node[key]
	if !ok {
		return false
	}
	switch typed := value.(type) {
	case bool:
		return typed
	case string:
		return strings.EqualFold(strings.TrimSpace(typed), "true")
	default:
		return strings.EqualFold(strings.TrimSpace(fmt.Sprint(typed)), "true")
	}
}
