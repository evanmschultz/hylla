//go:build !windows

// Package cli wires CLI commands to application services.
package cli

import (
	"errors"
	"os"
	"syscall"
)

// runtimeProcessAlive reports whether one PID is currently alive on Unix-like systems.
func runtimeProcessAlive(pid int) bool {
	if pid <= 0 {
		return false
	}
	process, err := os.FindProcess(pid)
	if err != nil {
		return false
	}
	err = process.Signal(syscall.Signal(0))
	if err == nil {
		return true
	}
	return !errors.Is(err, syscall.ESRCH)
}
