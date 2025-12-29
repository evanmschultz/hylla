// Package golang provides Go-specific DTOs for language adapters.
package golang

import "path"

// BuildSymbol returns the Go symbol name used in Hylla IDs.
func BuildSymbol(def Definition) string {
	if def.Receiver == "" {
		return def.Name
	}
	return def.Receiver + "." + def.Name
}

// BuildID joins the import path and symbol into a stable Hylla ID.
func BuildID(importPath string, def Definition) string {
	symbol := BuildSymbol(def)
	if symbol == "" {
		return importPath
	}
	return path.Join(importPath, symbol)
}

// PackageIDFromBlockID derives the package import path from a block ID.
func PackageIDFromBlockID(blockID string) string {
	if blockID == "" {
		return ""
	}
	return path.Dir(blockID)
}
