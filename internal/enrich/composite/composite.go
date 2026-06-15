// Package composite provides the enrichment-backend selector per SPEC §7.7. It
// resolves a models.<algo_id>-style config string to the right
// ports.EnrichmentPort: a "sampling:<name>" config selects the token-free
// MCP-sampling-backed adapter, while a concrete "<provider>-<model>" config
// selects the API-key-direct fantasy adapter.
//
// This is the WHY: §7.7 makes backend choice a single decision point so the
// scheduler never branches on it. The selector FAILS LOUD when the requested
// backend is unavailable (no samplable session for a sampling config, no
// resolved model for a direct config) — it never silently returns a no-op port.
// "structural_only" enrichment skip is the caller's explicit decision upstream,
// NOT something this selector synthesizes by returning an empty summary.
package composite

import (
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/ports"
)

// samplingPrefix marks a token-free MCP-sampling config: "sampling:<name>".
const samplingPrefix = "sampling:"

// Sources carries the two candidate enrichment backends the selector chooses
// between. Each is nil when its prerequisite is absent: SamplingPort is nil when
// no samplable MCP session is wired; DirectPort is nil when no API-key model
// could be resolved. The caller (composition root) constructs whichever it can
// and the selector enforces the §7.7 fail-loud contract on the gaps.
type Sources struct {
	// SamplingPort is the MCP-sampling-backed EnrichmentPort, or nil when no
	// samplable session is available.
	SamplingPort ports.EnrichmentPort

	// DirectPort is the API-key-direct EnrichmentPort, or nil when no model
	// could be resolved.
	DirectPort ports.EnrichmentPort
}

// Select resolves the config string to an EnrichmentPort using the available
// Sources. A "sampling:<name>" config requires Sources.SamplingPort; any other
// non-empty config is treated as a concrete provider-model and requires
// Sources.DirectPort. It fails loud (§7.7) when the required backend is nil or
// the config is empty — enrichment with no backend is never a silent skip.
func Select(config string, sources Sources) (ports.EnrichmentPort, error) {
	cfg := strings.TrimSpace(config)
	if cfg == "" {
		return nil, fmt.Errorf("composite enrichment: empty config; cannot select a backend")
	}

	if strings.HasPrefix(cfg, samplingPrefix) {
		name := strings.TrimSpace(strings.TrimPrefix(cfg, samplingPrefix))
		if name == "" {
			return nil, fmt.Errorf("composite enrichment: sampling config %q names no backend", config)
		}
		if sources.SamplingPort == nil {
			return nil, fmt.Errorf("composite enrichment: config %q requests MCP sampling but no samplable session is available", config)
		}
		return sources.SamplingPort, nil
	}

	// Concrete provider-model config: requires the API-key-direct backend.
	if sources.DirectPort == nil {
		return nil, fmt.Errorf("composite enrichment: config %q requests a direct model but none is resolved", config)
	}
	return sources.DirectPort, nil
}
