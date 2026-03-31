// Package dgraph provides Dgraph-specific storage adapters.
package dgraph

import (
	"context"
	"encoding/json"
	"fmt"
	"strconv"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// UpsertLLMCallRecords writes durable LLM call records keyed by artifact_ref plus call_key.
func (s *Storage) UpsertLLMCallRecords(ctx context.Context, records []core.LLMCallRecord) error {
	if s == nil {
		return fmt.Errorf("storage is nil")
	}
	normalized := normalizeLLMCallRecords(records)
	if len(normalized) == 0 {
		return nil
	}
	client, err := s.getClient(ctx)
	if err != nil {
		return err
	}
	existing, err := lookupExistingLLMCallUIDs(ctx, client, normalized)
	if err != nil {
		return err
	}
	deleteBuilder := &strings.Builder{}
	setBuilder := &strings.Builder{}
	for idx, record := range normalized {
		identityKey := llmCallIdentityKey(record.ArtifactRef, record.CallKey)
		subject := existing[identityKey]
		if subject != "" {
			subject = "<" + subject + ">"
			// target_ids is the only repeated field we currently need to clear explicitly
			// before an in-place update; scalar predicates are overwritten by the set mutation.
			writeDeletePredicate(deleteBuilder, subject, "target_ids")
		} else {
			subject = fmt.Sprintf("_:llmcall%d", idx+1)
		}
		writeLLMCallRecord(setBuilder, subject, record)
	}
	if deleteNQuads := strings.TrimSpace(deleteBuilder.String()); deleteNQuads != "" {
		if err := client.DeleteNQuads(ctx, deleteNQuads); err != nil {
			return fmt.Errorf("prepare llm call record update: %w", err)
		}
	}
	if setNQuads := strings.TrimSpace(setBuilder.String()); setNQuads != "" {
		if err := client.MutateNQuads(ctx, setNQuads); err != nil {
			return fmt.Errorf("write llm call records: %w", err)
		}
	}
	return nil
}

// lookupExistingLLMCallUIDs resolves existing UIDs by artifact_ref plus call_key so writes can be idempotent.
func lookupExistingLLMCallUIDs(ctx context.Context, client *Client, records []core.LLMCallRecord) (map[string]string, error) {
	if client == nil {
		return nil, fmt.Errorf("dgraph client is nil")
	}
	grouped := make(map[string][]string)
	for _, record := range records {
		artifactRef := artifactRefValue(record.ArtifactRef)
		if artifactRef == "" || strings.TrimSpace(record.CallKey) == "" {
			continue
		}
		grouped[artifactRef] = append(grouped[artifactRef], record.CallKey)
	}
	found := make(map[string]string)
	for artifactRef, callKeys := range grouped {
		callKeys = uniqueSortedStrings(callKeys)
		if len(callKeys) == 0 {
			continue
		}
		filters := make([]string, 0, len(callKeys))
		for _, callKey := range callKeys {
			filters = append(filters, fmt.Sprintf("eq(call_key, %q)", callKey))
		}
		query := fmt.Sprintf(`{
			calls(func: eq(artifact_ref, %q)) @filter(type(llm.Call) AND (%s)) {
				uid
				artifact_ref
				call_key
			}
		}`, artifactRef, strings.Join(filters, " OR "))
		raw, err := client.Query(ctx, query)
		if err != nil {
			return nil, fmt.Errorf("query existing llm call records: %w", err)
		}
		var result struct {
			Calls []struct {
				UID         string `json:"uid"`
				ArtifactRef string `json:"artifact_ref"`
				CallKey     string `json:"call_key"`
			} `json:"calls"`
		}
		if err := json.Unmarshal(raw, &result); err != nil {
			return nil, fmt.Errorf("decode existing llm call records: %w", err)
		}
		for _, item := range result.Calls {
			if strings.TrimSpace(item.UID) == "" || strings.TrimSpace(item.ArtifactRef) == "" || strings.TrimSpace(item.CallKey) == "" {
				continue
			}
			found[item.ArtifactRef+"\x00"+item.CallKey] = item.UID
		}
	}
	return found, nil
}

// writeLLMCallRecord emits one dedicated llm.Call node.
func writeLLMCallRecord(builder *strings.Builder, subject string, record core.LLMCallRecord) {
	if builder == nil || subject == "" {
		return
	}
	writeType(builder, subject, "llm.Call")
	writeString(builder, subject, "node_domain", "llm")
	writeArtifactIdentity(builder, subject, record.ArtifactRef)
	writeString(builder, subject, "call_key", strings.TrimSpace(record.CallKey))
	writeString(builder, subject, "run_id", strings.TrimSpace(record.RunID))
	writeString(builder, subject, "llm_operation", llmCallPreferredString(string(record.Operation), record.OperationTelemetry.Operation))
	writeString(builder, subject, "provider_type", llmCallPreferredString(record.ProviderType, record.OperationTelemetry.ProviderType))
	writeString(builder, subject, "provider_ref", llmCallPreferredString(record.ProviderRef, record.OperationTelemetry.ProviderRef))
	writeString(builder, subject, "model_requested", llmCallPreferredString(record.ModelRequested, record.OperationTelemetry.ModelRequested))
	writeString(builder, subject, "model_reported", llmCallPreferredString(record.ModelReported, record.OperationTelemetry.ModelReported))
	writeString(builder, subject, "request_id", llmCallPreferredString(record.RequestID, record.OperationTelemetry.RequestID))
	writeString(builder, subject, "pricing_mode", strings.TrimSpace(record.OperationTelemetry.PricingMode))
	writeString(builder, subject, "pricing_version", strings.TrimSpace(record.OperationTelemetry.PricingVersion))
	writeString(builder, subject, "cost_source", string(record.OperationTelemetry.CostSource))
	writeInt(builder, subject, "input_tokens", record.OperationTelemetry.Usage.InputTokens)
	writeInt(builder, subject, "output_tokens", record.OperationTelemetry.Usage.OutputTokens)
	writeInt(builder, subject, "total_tokens", record.OperationTelemetry.Usage.TotalTokens)
	writeInt(builder, subject, "reasoning_tokens", record.OperationTelemetry.Usage.ReasoningTokens)
	writeInt(builder, subject, "cache_read_tokens", record.OperationTelemetry.Usage.CacheReadTokens)
	writeInt(builder, subject, "cache_write_tokens", record.OperationTelemetry.Usage.CacheWriteTokens)
	writeInt(builder, subject, "estimated_input_count", record.OperationTelemetry.Usage.EstimatedInputCount)
	writeLLMCallFloat(builder, subject, "estimated_cost_usd", record.OperationTelemetry.Costs.EstimatedUSD)
	writeLLMCallFloat(builder, subject, "provider_reported_cost_usd", record.OperationTelemetry.Costs.ProviderReportedUSD)
	writeLLMCallFloat(builder, subject, "reconciled_cost_usd", record.OperationTelemetry.Costs.ReconciledUSD)
	writeString(builder, subject, "target_node_type", string(record.TargetNodeType))
	writeStrings(builder, subject, "target_ids", uniqueSortedStrings(record.TargetIDs))
	writeTime(builder, subject, "recorded_at", record.RecordedAt)
}

// normalizeLLMCallRecords trims, validates, and de-duplicates call records by artifact_ref plus call_key.
func normalizeLLMCallRecords(records []core.LLMCallRecord) []core.LLMCallRecord {
	if len(records) == 0 {
		return nil
	}
	normalized := make([]core.LLMCallRecord, 0, len(records))
	indexByIdentity := make(map[string]int, len(records))
	for _, record := range records {
		record.CallKey = strings.TrimSpace(record.CallKey)
		record.RunID = strings.TrimSpace(record.RunID)
		record.ArtifactRef.ArtifactID = strings.TrimSpace(record.ArtifactRef.ArtifactID)
		record.ArtifactRef.Branch = strings.TrimSpace(record.ArtifactRef.Branch)
		record.ProviderType = strings.TrimSpace(record.ProviderType)
		record.ProviderRef = strings.TrimSpace(record.ProviderRef)
		record.ModelRequested = strings.TrimSpace(record.ModelRequested)
		record.ModelReported = strings.TrimSpace(record.ModelReported)
		record.RequestID = strings.TrimSpace(record.RequestID)
		record.TargetIDs = uniqueSortedStrings(record.TargetIDs)
		if record.CallKey == "" || record.ArtifactRef.ArtifactID == "" {
			continue
		}
		identityKey := llmCallIdentityKey(record.ArtifactRef, record.CallKey)
		if idx, ok := indexByIdentity[identityKey]; ok {
			normalized[idx] = record
			continue
		}
		indexByIdentity[identityKey] = len(normalized)
		normalized = append(normalized, record)
	}
	if len(normalized) == 0 {
		return nil
	}
	return normalized
}

// llmCallIdentityKey builds one stable in-memory lookup key for a persisted call record.
func llmCallIdentityKey(ref core.ArtifactRef, callKey string) string {
	return artifactRefValue(ref) + "\x00" + strings.TrimSpace(callKey)
}

// llmCallPreferredString returns the first non-empty trimmed string for LLM call persistence fields.
func llmCallPreferredString(values ...string) string {
	for _, value := range values {
		value = strings.TrimSpace(value)
		if value != "" {
			return value
		}
	}
	return ""
}

// writeLLMCallFloat emits a float predicate triple for one persisted LLM call field.
func writeLLMCallFloat(builder *strings.Builder, subject string, predicate string, value float64) {
	if builder == nil || subject == "" || predicate == "" || value == 0 {
		return
	}
	fmt.Fprintf(builder, "%s <%s> %s .\n", subject, predicate, strconv.Quote(strconv.FormatFloat(value, 'f', -1, 64)))
}
