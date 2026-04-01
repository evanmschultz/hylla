//go:build windows

// Package cli wires CLI commands to application services.
package cli

import "golang.org/x/sys/windows"

// runtimeProcessAlive reports whether one PID is currently alive on Windows.
func runtimeProcessAlive(pid int) bool {
	if pid <= 0 {
		return false
	}
	handle, err := windows.OpenProcess(windows.PROCESS_QUERY_LIMITED_INFORMATION, false, uint32(pid))
	if err != nil {
		return false
	}
	_ = windows.CloseHandle(handle)
	return true
}
