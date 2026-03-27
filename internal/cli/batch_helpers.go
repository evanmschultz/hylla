// Package cli wires CLI commands to application services.
package cli

const batchWorkConcurrencyLimit = 4

// defaultBatchChildConcurrency preserves the existing batch test helper name while sharing the same limit.
const defaultBatchChildConcurrency = batchWorkConcurrencyLimit

// boundedBatchConcurrency returns the bounded worker count for one batch.
func boundedBatchConcurrency(total int) int {
	if total <= 0 {
		return 1
	}
	if total < batchWorkConcurrencyLimit {
		return total
	}
	return batchWorkConcurrencyLimit
}
