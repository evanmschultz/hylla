// Package enrichment provides tests for enrichment budgeting.
package enrichment

import (
	"strings"
	"testing"
)

// TestBudgetState_SummaryBudget verifies summary call budgeting.
func TestBudgetState_SummaryBudget(t *testing.T) {
	state := newBudgetState(Request{SummaryBudgetCalls: 1})
	if err := state.chargeSummary(); err != nil {
		t.Fatalf("first summary charge failed: %v", err)
	}
	if err := state.chargeSummary(); err == nil {
		t.Fatalf("expected summary budget error")
	} else if !strings.Contains(err.Error(), "increase enrichment.budget_calls") {
		t.Fatalf("expected actionable summary budget error, got %q", err.Error())
	}
}

// TestBudgetState_EmbeddingBudget verifies embedding call and input budgets.
func TestBudgetState_EmbeddingBudget(t *testing.T) {
	state := newBudgetState(Request{EmbeddingBudgetCalls: 1, EmbeddingBudgetInputs: 2})
	if err := state.chargeEmbedding(2); err != nil {
		t.Fatalf("first embedding charge failed: %v", err)
	}
	if err := state.chargeEmbedding(1); err == nil {
		t.Fatalf("expected embedding budget error")
	}
}

// TestBudgetState_Unlimited verifies unlimited budgets allow charges.
func TestBudgetState_Unlimited(t *testing.T) {
	state := newBudgetState(Request{})
	for i := 0; i < 3; i++ {
		if err := state.chargeSummary(); err != nil {
			t.Fatalf("summary charge failed: %v", err)
		}
		if err := state.chargeEmbedding(1); err != nil {
			t.Fatalf("embedding charge failed: %v", err)
		}
	}
}
