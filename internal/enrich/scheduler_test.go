package enrich_test

import (
	"context"
	"errors"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/enrich"
	"github.com/evanmschultz/hylla/internal/ports"
)

// node is a tiny helper building a to-enrich ports.Node with the given ID and
// status. An empty status means "needs enrichment".
func node(id, status string) ports.Node {
	return ports.Node{Core: ports.NodeCore{ID: id, EnrichmentStatus: status}}
}

// TestSchedule_EmptyAndUnavailable covers the fail-loud edges: nil port,
// unavailable backend, and the empty-node no-op.
func TestSchedule_EmptyAndUnavailable(t *testing.T) {
	ctx := context.Background()

	t.Run("nil port fails loud", func(t *testing.T) {
		err := enrich.Schedule(ctx, []ports.Node{node("a", "")}, nil, nil, nil)
		if err == nil {
			t.Fatal("Schedule with nil port = nil, want error")
		}
	})

	t.Run("unavailable backend aborts the run", func(t *testing.T) {
		sentinel := errors.New("backend down")
		port := &ports.FakeEnrichmentPort{AvailableErr: sentinel}
		err := enrich.Schedule(ctx, []ports.Node{node("a", "")}, nil, nil, port)
		if !errors.Is(err, sentinel) {
			t.Fatalf("got err %v, want wrap of %v", err, sentinel)
		}
		if port.CallCount() != 0 {
			t.Errorf("Enrich called %d times despite unavailable backend, want 0", port.CallCount())
		}
	})

	t.Run("no nodes is a no-op success", func(t *testing.T) {
		port := &ports.FakeEnrichmentPort{}
		if err := enrich.Schedule(ctx, nil, nil, nil, port); err != nil {
			t.Fatalf("Schedule(nil nodes) = %v, want nil", err)
		}
		if port.CallCount() != 0 {
			t.Errorf("Enrich called %d times for empty input, want 0", port.CallCount())
		}
	})
}

// TestSchedule_DepOrdering asserts case (a): a node is NEVER dispatched before
// all of its deps have been enriched. The scheduler records calls in dispatch
// order; post-run we verify the topological constraints hold in CalledIDs.
// A short Delay on every call gives any racing out-of-order dispatch a window
// to surface before we sample the results.
func TestSchedule_DepOrdering(t *testing.T) {
	ctx := context.Background()

	// Diamond: d depends on b,c; b,c depend on a; a is a leaf.
	nodes := []ports.Node{node("a", ""), node("b", ""), node("c", ""), node("d", "")}
	deps := map[string][]string{
		"b": {"a"},
		"c": {"a"},
		"d": {"b", "c"},
	}

	// Summary must be non-empty so the containment gate (if ever checked) does
	// not interfere; there is no containment map here so it is irrelevant, but
	// setting it explicitly makes the intent clear.
	port := &ports.FakeEnrichmentPort{
		Summary: "enriched",
		Delay:   2 * time.Millisecond, // timing fixture; widens out-of-order window.
	}

	if err := enrich.Schedule(ctx, nodes, deps, nil, port); err != nil {
		t.Fatalf("Schedule = %v, want nil", err)
	}
	if port.CallCount() != 4 {
		t.Fatalf("CallCount = %d, want 4", port.CallCount())
	}

	// Verify topological ordering from the call record: for every (src, dst) dep
	// edge, dst must appear AFTER src in CalledIDs.
	ids := port.CalledIDs()
	pos := map[string]int{}
	for i, id := range ids {
		pos[id] = i
	}
	wantBefore := [][2]string{
		{"a", "b"},
		{"a", "c"},
		{"b", "d"},
		{"c", "d"},
	}
	for _, pair := range wantBefore {
		src, dst := pair[0], pair[1]
		if pos[src] >= pos[dst] {
			t.Errorf("dep violation: %q (pos %d) must be dispatched before %q (pos %d); CalledIDs = %v",
				src, pos[src], dst, pos[dst], ids)
		}
	}
}

// TestSchedule_IndependentBranchesConcurrent asserts case (b): independent
// branches dispatch CONCURRENTLY, not level-serial (§1.1.17(c)). All nodes are
// leaves with no deps, and a non-trivial Delay gives the scheduler a chance to
// fill its worker pool. Observing MaxParallel > 1 proves non-serial dispatch.
func TestSchedule_IndependentBranchesConcurrent(t *testing.T) {
	ctx := context.Background()

	const n = 8
	var nodes []ports.Node
	for i := 0; i < n; i++ {
		nodes = append(nodes, node(string(rune('a'+i)), ""))
	}
	// No deps: all independent → all should be dispatchable at once.

	port := &ports.FakeEnrichmentPort{
		Summary: "enriched",
		// Delay long enough that multiple workers will be in-flight simultaneously
		// before any one of them finishes.
		Delay: 20 * time.Millisecond,
	}

	if err := enrich.Schedule(ctx, nodes, nil, nil, port); err != nil {
		t.Fatalf("Schedule = %v, want nil", err)
	}
	if mp := port.MaxParallel(); mp < 2 {
		t.Fatalf("MaxParallel = %d, want >= 2 (independent branches must dispatch concurrently)", mp)
	}
	if port.CallCount() != n {
		t.Errorf("CallCount = %d, want %d", port.CallCount(), n)
	}
}

// TestSchedule_CycleCollapsesToOneCall asserts case (c): a dependency cycle
// collapses to ONE Enrich call carrying all SCC members (§6.3 SCC-collapse).
func TestSchedule_CycleCollapsesToOneCall(t *testing.T) {
	ctx := context.Background()

	// Cycle a→b→c→a, plus an outside node d that depends on the cycle.
	nodes := []ports.Node{node("a", ""), node("b", ""), node("c", ""), node("d", "")}
	deps := map[string][]string{
		"a": {"b"},
		"b": {"c"},
		"c": {"a"},
		"d": {"a"},
	}

	port := &ports.FakeEnrichmentPort{Summary: "enriched"}
	if err := enrich.Schedule(ctx, nodes, deps, nil, port); err != nil {
		t.Fatalf("Schedule = %v, want nil", err)
	}

	calls := port.Calls()
	if len(calls) != 2 {
		t.Fatalf("CallCount = %d, want 2 (one collapsed SCC + node d)", len(calls))
	}

	var sccCall, plainCall *ports.NodeContext
	for i := range calls {
		if len(calls[i].SCCMembers) > 1 {
			sccCall = &calls[i]
		} else {
			plainCall = &calls[i]
		}
	}
	if sccCall == nil {
		t.Fatal("no collapsed-SCC Enrich call found")
	}
	if len(sccCall.SCCMembers) != 3 {
		t.Fatalf("SCC call has %d members, want 3 (a,b,c)", len(sccCall.SCCMembers))
	}
	gotMembers := map[string]bool{}
	for _, m := range sccCall.SCCMembers {
		gotMembers[m.Core.ID] = true
	}
	for _, want := range []string{"a", "b", "c"} {
		if !gotMembers[want] {
			t.Errorf("SCC members %v missing %q", gotMembers, want)
		}
	}
	if plainCall == nil || plainCall.Node.Core.ID != "d" {
		t.Errorf("expected a plain (non-SCC) call for node d, got %+v", plainCall)
	}
	// d depends on the collapsed cycle: it must see the SCC summary in context.
	if len(plainCall.DepSummaries) != 1 {
		t.Errorf("node d DepSummaries = %v, want exactly one (the SCC summary)", plainCall.DepSummaries)
	}
}

// TestSchedule_IneligibleDepNoDeadlock asserts case (d): a dep in status
// "enrichment_ineligible" (or "enriched") satisfies the dep-set WITHOUT being
// enriched itself, so it neither deadlocks nor produces a spurious Enrich call.
func TestSchedule_IneligibleDepNoDeadlock(t *testing.T) {
	ctx := context.Background()

	// b depends on stub (ineligible) and pre (already enriched); both must be
	// treated as satisfied, b enriches, neither stub nor pre is re-enriched.
	nodes := []ports.Node{
		node("stub", ports.EnrichmentStatusIneligible),
		node("pre", ports.EnrichmentStatusEnriched),
		node("b", ""),
	}
	deps := map[string][]string{
		"b": {"stub", "pre"},
	}

	port := &ports.FakeEnrichmentPort{Summary: "enriched"}
	done := make(chan error, 1)
	go func() { done <- enrich.Schedule(ctx, nodes, deps, nil, port) }()

	select {
	case err := <-done:
		if err != nil {
			t.Fatalf("Schedule = %v, want nil", err)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("Schedule deadlocked on ineligible/enriched deps")
	}

	if got := port.CalledIDs(); len(got) != 1 || got[0] != "b" {
		t.Fatalf("CalledIDs = %v, want exactly [b] (stub/pre must not be enriched)", got)
	}
}

// TestSchedule_UnknownSourceNodeFailsLoud verifies fail-loud when the dep
// adjacency names a source node not present in the input set.
func TestSchedule_UnknownSourceNodeFailsLoud(t *testing.T) {
	ctx := context.Background()
	port := &ports.FakeEnrichmentPort{}
	deps := map[string][]string{"ghost": {"a"}}
	err := enrich.Schedule(ctx, []ports.Node{node("a", "")}, deps, nil, port)
	if err == nil {
		t.Fatal("Schedule with unknown dep source = nil, want fail-loud error")
	}
}

// TestSchedule_EmptyDepSummaryPropagated pins the buildContext behavior:
// a dep whose enrichment produced an empty Summary ("") is still included in
// the successor's DepSummaries — it is NOT silently dropped. This mirrors
// complete(), which stores every summary unconditionally, so the two paths
// stay consistent and a dep that enriched-to-empty remains visible to its
// dependents.
//
// We use a zero-value FakeEnrichmentPort (Summary="") so both a and b enrich
// to "". After the run we inspect b's recorded NodeContext via Calls() to
// confirm the scheduler passed a's empty summary through.
func TestSchedule_EmptyDepSummaryPropagated(t *testing.T) {
	t.Parallel()
	ctx := context.Background()

	// a enriches with empty summary (zero-value fake); b depends on a and must
	// see that empty summary entry in its DepSummaries.
	nodes := []ports.Node{node("a", ""), node("b", "")}
	deps := map[string][]string{"b": {"a"}}

	// Zero-value: Summary="" so a enriches to "". The gate only fires for
	// CONTAINMENT children — there is no containment map here, so the run
	// completes and b receives a's empty summary entry.
	port := &ports.FakeEnrichmentPort{} // Summary defaults to ""

	if err := enrich.Schedule(ctx, nodes, deps, nil, port); err != nil {
		t.Fatalf("Schedule = %v, want nil", err)
	}

	// Find b's call from the recorded NodeContexts.
	var bCtx *ports.NodeContext
	for i, c := range port.Calls() {
		if c.Node.Core.ID == "b" {
			cp := port.Calls()[i]
			bCtx = &cp
			break
		}
	}
	if bCtx == nil {
		t.Fatal("no recorded call for node b")
	}

	// b must have received exactly 1 dep summary entry (a's empty string).
	if len(bCtx.DepSummaries) != 1 {
		t.Fatalf("b.DepSummaries len = %d, want 1 (empty-summary dep must not be dropped)", len(bCtx.DepSummaries))
	}
	if bCtx.DepSummaries[0] != "" {
		t.Fatalf("b.DepSummaries[0] = %q, want empty string", bCtx.DepSummaries[0])
	}
}

// TestSchedule_EnrichErrorAbortsCascade verifies a worker Enrich error
// propagates out and cancels the cascade rather than being swallowed.
func TestSchedule_EnrichErrorAbortsCascade(t *testing.T) {
	ctx := context.Background()
	sentinel := errors.New("enrich boom")
	// Single node "a"; preset Err fires on every call — equivalent to the
	// prior per-node conditional because there is only one node to dispatch.
	port := &ports.FakeEnrichmentPort{Err: sentinel}
	err := enrich.Schedule(ctx, []ports.Node{node("a", "")}, nil, nil, port)
	if !errors.Is(err, sentinel) {
		t.Fatalf("got err %v, want %v", err, sentinel)
	}
}

// TestSchedule_ContainmentGateFailsOnEmptyChild asserts the §6.3 grounding gate:
// when a CONTAINMENT child enriches to an EMPTY summary, the parent must NOT be
// summarized on that partial context — the run fails loud naming the child.
// Dep-ordering alone would happily dispatch the parent (the child IS "done"), so
// this proves the completeness gate adds protection ordering cannot.
func TestSchedule_ContainmentGateFailsOnEmptyChild(t *testing.T) {
	ctx := context.Background()

	// parent contains child; child enriches to "" (zero-value fake) so the
	// gate must block parent and return an error naming "child".
	nodes := []ports.Node{node("parent", ""), node("child", "")}
	deps := map[string][]string{"parent": {"child"}}        // ordering: child first.
	containment := map[string][]string{"parent": {"child"}} // hierarchy: child is contained.

	// Zero-value fake: Summary="" so child enriches to empty; gate fires before
	// parent runs, error must name "child".
	port := &ports.FakeEnrichmentPort{}

	err := enrich.Schedule(ctx, nodes, deps, containment, port)
	if err == nil {
		t.Fatal("Schedule = nil, want fail-loud gate error for empty containment child")
	}
	if !strings.Contains(err.Error(), "child") {
		t.Errorf("gate error %q does not name the unsummarized child", err.Error())
	}
}

// TestSchedule_ContainmentGatePassesWhenChildSummarized asserts the gate does
// NOT block when the containment child enriched with real content: the parent
// summarizes normally and both units complete.
func TestSchedule_ContainmentGatePassesWhenChildSummarized(t *testing.T) {
	ctx := context.Background()

	nodes := []ports.Node{node("parent", ""), node("child", "")}
	deps := map[string][]string{"parent": {"child"}}
	containment := map[string][]string{"parent": {"child"}}

	// Summary must be non-empty so the containment gate is satisfied.
	port := &ports.FakeEnrichmentPort{Summary: "enriched"}
	if err := enrich.Schedule(ctx, nodes, deps, containment, port); err != nil {
		t.Fatalf("Schedule = %v, want nil (child summarized, gate must pass)", err)
	}
	if port.CallCount() != 2 {
		t.Errorf("CallCount = %d, want 2 (child + parent both enriched)", port.CallCount())
	}
}

// TestSchedule_ContainmentGateExemptsIneligibleChild asserts a containment child
// in status "enrichment_ineligible" satisfies the gate WITHOUT a summary: the
// parent enriches even though that child produced none (it is exempt by design).
func TestSchedule_ContainmentGateExemptsIneligibleChild(t *testing.T) {
	ctx := context.Background()

	nodes := []ports.Node{
		node("parent", ""),
		node("stub", ports.EnrichmentStatusIneligible),
	}
	deps := map[string][]string{"parent": {"stub"}}
	containment := map[string][]string{"parent": {"stub"}}

	port := &ports.FakeEnrichmentPort{Summary: "enriched"}
	if err := enrich.Schedule(ctx, nodes, deps, containment, port); err != nil {
		t.Fatalf("Schedule = %v, want nil (ineligible containment child is exempt)", err)
	}
	if got := port.CalledIDs(); len(got) != 1 || got[0] != "parent" {
		t.Fatalf("CalledIDs = %v, want exactly [parent] (stub is ineligible)", got)
	}
}
