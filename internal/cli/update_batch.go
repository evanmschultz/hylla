// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"sync"
)

// executeArtifactUpdatePlans runs bounded parallel update work and aggregates failures.
func executeArtifactUpdatePlans(ctx context.Context, plans []artifactUpdatePlan, run func(context.Context, artifactUpdatePlan) error) (int, error) {
	if len(plans) == 0 {
		return 0, nil
	}
	if run == nil {
		return 0, fmt.Errorf("artifact update runner is nil")
	}
	if ctx == nil {
		ctx = context.Background()
	}
	concurrency := boundedBatchConcurrency(len(plans))
	if concurrency <= 1 {
		return executeArtifactUpdatePlansSerial(ctx, plans, run)
	}
	results := make(chan error, len(plans))
	jobs := make(chan artifactUpdatePlan)
	var workers sync.WaitGroup
	for range concurrency {
		workers.Add(1)
		go func() {
			defer workers.Done()
			for plan := range jobs {
				results <- run(ctx, plan)
			}
		}()
	}
	go func() {
		defer close(jobs)
		for _, plan := range plans {
			select {
			case <-ctx.Done():
				return
			case jobs <- plan:
			}
		}
	}()
	workers.Wait()
	close(results)
	executed := 0
	failed := 0
	var firstErr error
	for err := range results {
		if err != nil {
			failed++
			if firstErr == nil {
				firstErr = err
			}
			continue
		}
		executed++
	}
	if failed > 0 {
		if failed == 1 {
			return executed, firstErr
		}
		return executed, fmt.Errorf("%d update(s) failed; first failure: %w", failed, firstErr)
	}
	if err := ctx.Err(); err != nil {
		return executed, err
	}
	return executed, nil
}

// executeArtifactUpdatePlansSerial runs update work sequentially for one or zero-worker batch.
func executeArtifactUpdatePlansSerial(ctx context.Context, plans []artifactUpdatePlan, run func(context.Context, artifactUpdatePlan) error) (int, error) {
	executed := 0
	for _, plan := range plans {
		if err := ctx.Err(); err != nil {
			return executed, err
		}
		if err := run(ctx, plan); err != nil {
			return executed, err
		}
		executed++
	}
	return executed, nil
}

// executePreparedArtifactUpdatePlans runs bounded parallel update work for prepared lineage plans and aggregates failures.
func executePreparedArtifactUpdatePlans(ctx context.Context, plans []preparedArtifactUpdatePlan, run func(context.Context, preparedArtifactUpdatePlan) error) (int, error) {
	if len(plans) == 0 {
		return 0, nil
	}
	if run == nil {
		return 0, fmt.Errorf("prepared artifact update runner is nil")
	}
	if ctx == nil {
		ctx = context.Background()
	}
	concurrency := boundedBatchConcurrency(len(plans))
	if concurrency <= 1 {
		return executePreparedArtifactUpdatePlansSerial(ctx, plans, run)
	}
	results := make(chan error, len(plans))
	jobs := make(chan preparedArtifactUpdatePlan)
	var workers sync.WaitGroup
	for range concurrency {
		workers.Add(1)
		go func() {
			defer workers.Done()
			for plan := range jobs {
				results <- run(ctx, plan)
			}
		}()
	}
	go func() {
		defer close(jobs)
		for _, plan := range plans {
			select {
			case <-ctx.Done():
				return
			case jobs <- plan:
			}
		}
	}()
	workers.Wait()
	close(results)
	executed := 0
	failed := 0
	var firstErr error
	for err := range results {
		if err != nil {
			failed++
			if firstErr == nil {
				firstErr = err
			}
			continue
		}
		executed++
	}
	if failed > 0 {
		if failed == 1 {
			return executed, firstErr
		}
		return executed, fmt.Errorf("%d update(s) failed; first failure: %w", failed, firstErr)
	}
	if err := ctx.Err(); err != nil {
		return executed, err
	}
	return executed, nil
}

// executePreparedArtifactUpdatePlansSerial runs prepared update work sequentially for one or zero-worker batch.
func executePreparedArtifactUpdatePlansSerial(ctx context.Context, plans []preparedArtifactUpdatePlan, run func(context.Context, preparedArtifactUpdatePlan) error) (int, error) {
	executed := 0
	for _, plan := range plans {
		if err := ctx.Err(); err != nil {
			return executed, err
		}
		if err := run(ctx, plan); err != nil {
			return executed, err
		}
		executed++
	}
	return executed, nil
}
