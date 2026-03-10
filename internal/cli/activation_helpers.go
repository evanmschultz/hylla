// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"strings"

	dgraphledger "github.com/evanmschultz/hylla/internal/adapters/ledger/dgraph"
	dgraphstore "github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/ingest/activation"
	"github.com/evanmschultz/hylla/internal/ports"
)

// activateSnapshot updates repo metadata and index state for a snapshot.
func activateSnapshot(ctx context.Context, storage ports.StoragePort, addr string, logger ports.Logger, req activation.ActivateRequest) error {
	if storage == nil {
		return fmt.Errorf("storage is nil")
	}
	var (
		ledger ports.LedgerPort
		client *dgraphstore.Client
	)
	if storageLedger, ok := storage.(ports.LedgerPort); ok {
		ledger = storageLedger
	} else {
		if strings.TrimSpace(addr) == "" {
			return fmt.Errorf("dgraph address is empty")
		}
		var err error
		client, err = dgraphstore.Open(addr)
		if err != nil {
			return fmt.Errorf("ledger client: %w", err)
		}
		defer func() {
			_ = client.Close()
		}()
		ledger, err = dgraphledger.NewLedger(client)
		if err != nil {
			return fmt.Errorf("ledger: %w", err)
		}
	}
	service, err := activation.NewService(storage, ledger, logger)
	if err != nil {
		return err
	}
	if err := service.Activate(ctx, req); err != nil {
		return err
	}
	return nil
}

// copyBranchSnapshot copies one source branch snapshot lineage into a target branch.
func copyBranchSnapshot(ctx context.Context, storage ports.StoragePort, addr string, logger ports.Logger, req activation.CopyBranchRequest) error {
	if storage == nil {
		return fmt.Errorf("storage is nil")
	}
	var (
		ledger ports.LedgerPort
		client *dgraphstore.Client
	)
	if storageLedger, ok := storage.(ports.LedgerPort); ok {
		ledger = storageLedger
	} else {
		if strings.TrimSpace(addr) == "" {
			return fmt.Errorf("dgraph address is empty")
		}
		var err error
		client, err = dgraphstore.Open(addr)
		if err != nil {
			return fmt.Errorf("ledger client: %w", err)
		}
		defer func() {
			_ = client.Close()
		}()
		ledger, err = dgraphledger.NewLedger(client)
		if err != nil {
			return fmt.Errorf("ledger: %w", err)
		}
	}
	service, err := activation.NewService(storage, ledger, logger)
	if err != nil {
		return err
	}
	if err := service.CopyBranch(ctx, req); err != nil {
		return err
	}
	return nil
}
