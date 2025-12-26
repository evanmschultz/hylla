# Hylla Development Commands
# https://github.com/casey/just

# Default recipe to display help
default:
    @just --list --justfile {{justfile()}}

# Run Hylla (ensures DGraph is running first)
run: dgraph-ensure
    go run ./cmd/hylla --config hylla.toml

# Run in development mode with debug logging
dev: dgraph-ensure
    go run ./cmd/hylla --config hylla.toml --log-level debug

# Build the Hylla binary
build:
    go build -o hylla ./cmd/hylla

# Format code with gofumpt
fmt path=".":
    gofumpt -l -w {{path}}

# Run go vet
vet path="./...":
    go vet {{path}}

# Run comprehensive linting
lint path="./...":
    golangci-lint run {{path}}

# Run tests with coverage (testcontainers handles DGraph)
test path="./...":
    go test {{path}} -cover
    @go clean -cache

# Run tests with race detection
test-race path="./...":
    go test {{path}} -race -cover
    @go clean -cache

# Quick check during development (format, vet, lint, test)
quick path="./...": fmt vet lint test

# Run the complete check suite (format, vet, lint, test with race, build)
check: fmt vet lint test-race build
    @echo "✓ All checks passed"

# Generate test coverage report
coverage path="./...":
    go test {{path}} -coverprofile=coverage.out
    go tool cover -html=coverage.out -o coverage.html
    @echo "Coverage report generated: coverage.html"
    @go clean -cache

# Clean up generated files
clean: dgraph-stop
    rm -f coverage.out coverage.html
    rm -f hylla
    go clean -cache

# Verify and tidy module dependencies
mod-tidy:
    go mod tidy
    go mod verify

# DGraph Management Commands
# ===========================

# Ensure DGraph is running (idempotent)
dgraph-ensure:
    @docker ps | grep -q hylla-dgraph || just dgraph-start

# Start DGraph container
dgraph-start:
    @echo "Starting DGraph..."
    @if docker ps -a --format '{{{{.Names}}}}' | grep -q '^hylla-dgraph$$'; then \
        echo "Found existing container. Starting..."; \
        docker start hylla-dgraph; \
    else \
        docker run -d --name hylla-dgraph \
            -p 8080:8080 -p 9080:9080 \
            -v hylla-dgraph-data:/dgraph \
            --restart unless-stopped \
            dgraph/standalone:latest; \
    fi
    @echo "Waiting for DGraph to be ready..."
    @sleep 5
    @curl -sf http://localhost:8080/health >/dev/null && echo "✓ DGraph is ready" || echo "⚠ DGraph may still be starting"

# Stop DGraph container
dgraph-stop:
    @echo "Stopping DGraph..."
    @docker stop hylla-dgraph 2>/dev/null || true

# View DGraph logs
dgraph-logs:
    docker logs -f hylla-dgraph

# Clean restart of DGraph (wipes all data)
# WARNING: This removes the container and persistent data volume.
dgraph-clean: dgraph-stop
    @echo "Cleaning DGraph data..."
    @docker rm hylla-dgraph 2>/dev/null || true
    @docker volume rm hylla-dgraph-data 2>/dev/null || true

# Check DGraph health
dgraph-health:
    @curl -sf http://localhost:8080/health && echo "✓ DGraph is healthy" || echo "✗ DGraph is not responding"

# Aliases for common operations
alias t := test
alias tr := test-race
alias c := check
alias q := quick
alias f := fmt
alias l := lint
alias b := build
alias r := run
alias d := dev
