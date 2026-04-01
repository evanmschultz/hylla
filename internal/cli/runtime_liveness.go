// Package cli wires CLI commands to application services.
package cli

// isRuntimeMCPBaseURLReachable reports whether one external MCP base URL is reachable.
var isRuntimeMCPBaseURLReachable = isMCPBaseURLReachable

// isRuntimeProcessAlive reports whether one recorded process identifier still exists.
var isRuntimeProcessAlive = runtimeProcessAlive
