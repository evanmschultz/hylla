// Package cli provides tests for MCP guardrails.
package cli

import "testing"

// TestGuardrails_RejectsExpandAll verifies expand(_all_) is blocked in ad-hoc queries.
func TestGuardrails_RejectsExpandAll(t *testing.T) {
	guard := newGuardrails()
	query := `{ q(func: has(id), first: 1) { expand(_all_) } }`
	if err := guard.Validate(query, nil); err == nil {
		t.Fatalf("expected expand(_all_) to be rejected")
	}
}

// TestGuardrails_RequireLimit verifies a limit is required.
func TestGuardrails_RequireLimit(t *testing.T) {
	guard := newGuardrails()
	query := `{ q(func: has(id)) { id } }`
	if err := guard.Validate(query, nil); err == nil {
		t.Fatalf("expected missing limit error")
	}
}

// TestGuardrails_LimitCap verifies limits above the cap are rejected.
func TestGuardrails_LimitCap(t *testing.T) {
	guard := newGuardrails()
	query := `{ q(func: has(id), first: 1000) { id } }`
	if err := guard.Validate(query, nil); err == nil {
		t.Fatalf("expected cap enforcement error")
	}
}

// TestGuardrails_RecurseDepth verifies recurse depth enforcement.
func TestGuardrails_RecurseDepth(t *testing.T) {
	guard := newGuardrails()
	query := `{ q(func: has(id), first: 1) @recurse(depth: 10) { id } }`
	if err := guard.Validate(query, nil); err == nil {
		t.Fatalf("expected recurse depth error")
	}
	query = `{ q(func: has(id), first: 1) @recurse(depth: 2) { id } }`
	if err := guard.Validate(query, nil); err != nil {
		t.Fatalf("expected recurse depth to pass: %v", err)
	}
}

// TestGuardrails_LimitVariable verifies variables are validated.
func TestGuardrails_LimitVariable(t *testing.T) {
	guard := newGuardrails()
	query := `{ q(func: has(id), first: $limit) { id } }`
	if err := guard.Validate(query, map[string]string{"$limit": "10"}); err != nil {
		t.Fatalf("expected variable limit to pass: %v", err)
	}
	if err := guard.Validate(query, map[string]string{}); err == nil {
		t.Fatalf("expected missing variable error")
	}
}

// TestGuardrails_EnsureAnyLimit verifies fallback limit detection without func args.
func TestGuardrails_EnsureAnyLimit(t *testing.T) {
	guard := newGuardrails()
	query := `{ q(first: 1) { id } }`
	if err := guard.Validate(query, nil); err != nil {
		t.Fatalf("expected fallback limit to pass: %v", err)
	}
}
