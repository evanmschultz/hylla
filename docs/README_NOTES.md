# Hylla Docs Notes (Seed)

This file captures short explanations we can later fold into the README and docs.

## Why there are no Dgraph Dockerfiles (yet)

We run Dgraph using official Docker images. For development and tests, the project
pulls a published `dgraph/standalone` image and runs it as a container. Because we
are not customizing the image, a local Dockerfile is unnecessary.

If we later need a custom build (extra tooling, offline builds, or pinned internal
images), we can add Dockerfiles and/or compose files then.

## How Dgraph runs in tests (Testcontainers)

Integration tests use Testcontainers to start a Dgraph container on demand:

- The test asks Docker to run a Dgraph image.
- Testcontainers exposes the needed ports and waits for readiness.
- The test then connects to the mapped host port.

This means the Dgraph container only exists during the test run.

## Verifying Dgraph is running

The repo includes Justfile helpers:

```
just dgraph-start
just dgraph-health
```

Manual checks are also fine:

```
docker ps | grep hylla-dgraph
curl -sf http://localhost:8080/health
```

## When to add Dockerfiles

Consider adding Dockerfiles if:

- We need custom Dgraph builds or sidecar tooling.
- CI requires fully offline builds with no registry access.
- We want to pin image digests in-house for reproducibility.

## Test behavior note

Dgraph integration tests will skip when Docker is unavailable. If Docker is
running, those tests will start a container and exercise schema install and
version-interval queries.

## Tooling requirements (Go structural ingest)

Hylla's Go ingest relies on two external components:

- `gopls` is required on the system PATH. Install with `go install golang.org/x/tools/gopls@latest`
  and ensure `GOBIN` (or `$GOPATH/bin`) is on PATH.
- Tree-sitter is used via Go bindings in the Hylla binary (no separate runtime
  binary). When building from source, a C toolchain may be required by the
  bindings; prebuilt releases avoid this.
