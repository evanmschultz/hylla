# Enrichment gRPC Message Size Mitigation

## Context
Embeddings-only and full enrichment can fail during `load block inputs` with:
`grpc: received message larger than max (6346598 vs. 4194304)`.
This is a Dgraph gRPC response size limit (client-side receive limit).

## Options
1) **Batch/paginate enrichment input queries**
   - **Pros:** Robust long-term fix; avoids single large payloads.
   - **Cons:** More code complexity; requires query changes and batching logic.

2) **Trim enrichment payload fields per mode**
   - **Pros:** Smaller responses without protocol changes; aligns with mode needs.
   - **Cons:** Requires careful field selection; may limit downstream features.

3) **Increase gRPC receive limit (chosen first)**
   - **Pros:** Fast to implement; keeps existing query shape.
   - **Cons:** Still fragile if payloads grow; higher memory usage risk.

## Current decision
Start with option 3 to unblock enrichment quickly, then revisit options 1/2 if payloads grow.

## Implementation detail
Raise Dgraph client receive limit to 16 MiB via:
`grpc.WithDefaultCallOptions(grpc.MaxCallRecvMsgSize(16*1024*1024))`
in `internal/adapters/storage/dgraph/client.go`.
