package enrich_test

import (
	"context"
	"errors"
	"strings"
	"sync"
	"sync/atomic"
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
// all of its deps have been enriched. The fake records the set of enriched IDs
// at the moment each node's Enrich is entered and verifies the deps are present.
func TestSchedule_DepOrdering(t *testing.T) {
	ctx := context.Background()

	// Diamond: d depends on b,c; b,c depend on a; a is a leaf.
	nodes := []ports.Node{node("a", ""), node("b", ""), node("c", ""), node("d", "")}
	deps := map[string][]string{
		"b": {"a"},
		"c": {"a"},
		"d": {"b", "c"},
	}

	var mu sync.Mutex
	enriched := map[string]bool{}
	wantDeps := map[string][]string{"a": nil, "b": {"a"}, "c": {"a"}, "d": {"b", "c"}}

	port := &ports.FakeEnrichmentPort{
		EnrichFunc: func(_ context.Context, nc ports.NodeContext) (ports.EnrichResult, error) {
			id := nc.Node.Core.ID
			mu.Lock()
			for _, dep := range wantDeps[id] {
				if !enriched[dep] {
					mu.Unlock()
					return ports.EnrichResult{}, errors.New("node " + id + " dispatched before dep " + dep)
				}
			}
			mu.Unlock()
			// Simulate work so out-of-order dispatch has a chance to surface.
			time.Sleep(2 * time.Millisecond)
			mu.Lock()
			enriched[id] = true
			mu.Unlock()
			return ports.EnrichResult{Summary: "s:" + id}, nil
		},
	}

	if err := enrich.Schedule(ctx, nodes, deps, nil, port); err != nil {
		t.Fatalf("Schedule = %v, want nil", err)
	}
	if port.CallCount() != 4 {
		t.Fatalf("CallCount = %d, want 4", port.CallCount())
	}
}

// TestSchedule_IndependentBranchesConcurrent asserts case (b): independent
// branches dispatch CONCURRENTLY, not level-serial (§1.1.17(c)). With many
// independent leaves and a barrier that only releases once enough workers
// arrive, a level-serial scheduler would deadlock — so observing MaxParallel>1
// proves concurrency.
func TestSchedule_IndependentBranchesConcurrent(t *testing.T) {
	ctx := context.Background()

	const n = 8
	var nodes []ports.Node
	for i := 0; i < n; i++ {
		nodes = append(nodes, node(string(rune('a'+i)), ""))
	}
	// No deps: all independent → all should be dispatchable at once.

	var arrived int32
	release := make(chan struct{})
	port := &ports.FakeEnrichmentPort{
		EnrichFunc: func(ctx context.Context, _ ports.NodeContext) (ports.EnrichResult, error) {
			// Wait until at least 2 workers are concurrently in-flight, proving
			// non-serial dispatch, then release everyone.
			if atomic.AddInt32(&arrived, 1) == 2 {
				close(release)
			}
			select {
			case <-release:
			case <-ctx.Done():
				return ports.EnrichResult{}, ctx.Err()
			case <-time.After(2 * time.Second):
				return ports.EnrichResult{}, errors.New("timeout: dispatch appears level-serial")
			}
			return ports.EnrichResult{Summary: "x"}, nil
		},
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

	port := &ports.FakeEnrichmentPort{}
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

	port := &ports.FakeEnrichmentPort{}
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
func TestSchedule_EmptyDepSummaryPropagated(t *testing.T) {
	t.Parallel()
	ctx := context.Background()

	// a enriches with empty summary; b depends on a and must see it.
	nodes := []ports.Node{node("a", ""), node("b", "")}
	deps := map[string][]string{"b": {"a"}}

	var bDepSummaries []string
	port := &ports.FakeEnrichmentPort{
		EnrichFunc: func(_ context.Context, nc ports.NodeContext) (ports.EnrichResult, error) {
			if nc.Node.Core.ID == "b" {
				bDepSummaries = nc.DepSummaries
			}
			return ports.EnrichResult{Summary: ""}, nil // always empty summary
		},
	}

	if err := enrich.Schedule(ctx, nodes, deps, nil, port); err != nil {
		t.Fatalf("Schedule = %v, want nil", err)
	}

	// b must have received exactly 1 dep summary entry (a's empty string).
	if len(bDepSummaries) != 1 {
		t.Fatalf("b.DepSummaries len = %d, want 1 (empty-summary dep must not be dropped)", len(bDepSummaries))
	}
	if bDepSummaries[0] != "" {
		t.Fatalf("b.DepSummaries[0] = %q, want empty string", bDepSummaries[0])
	}
}

// TestSchedule_EnrichErrorAbortsCascade verifies a worker Enrich error
// propagates out and cancels the cascade rather than being swallowed.
func TestSchedule_EnrichErrorAbortsCascade(t *testing.T) {
	ctx := context.Background()
	sentinel := errors.New("enrich boom")
	port := &ports.FakeEnrichmentPort{
		EnrichFunc: func(_ context.Context, nc ports.NodeContext) (ports.EnrichResult, error) {
			if nc.Node.Core.ID == "a" {
				return ports.EnrichResult{}, sentinel
			}
			return ports.EnrichResult{Summary: "ok"}, nil
		},
	}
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

	// parent contains child; child enriches to "" so the gate must block parent.
	nodes := []ports.Node{node("parent", ""), node("child", "")}
	deps := map[string][]string{"parent": {"child"}}        // ordering: child first.
	containment := map[string][]string{"parent": {"child"}} // hierarchy: child is contained.

	port := &ports.FakeEnrichmentPort{
		EnrichFunc: func(_ context.Context, nc ports.NodeContext) (ports.EnrichResult, error) {
			if nc.Node.Core.ID == "child" {
				return ports.EnrichResult{Summary: ""}, nil // child enriches empty.
			}
			return ports.EnrichResult{Summary: "parent summary"}, nil
		},
	}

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

	port := &ports.FakeEnrichmentPort{} // default: non-empty "summary:<id>".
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

	port := &ports.FakeEnrichmentPort{}
	if err := enrich.Schedule(ctx, nodes, deps, containment, port); err != nil {
		t.Fatalf("Schedule = %v, want nil (ineligible containment child is exempt)", err)
	}
	if got := port.CalledIDs(); len(got) != 1 || got[0] != "parent" {
		t.Fatalf("CalledIDs = %v, want exactly [parent] (stub is ineligible)", got)
	}
}
