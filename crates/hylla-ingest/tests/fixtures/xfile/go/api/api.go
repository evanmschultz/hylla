// xfile go fixture: imports core and re-exposes Helper via a package-level var
// (Go's nearest re-export idiom).
package api

import "example.com/x/core"

// Widget composes the imported Helper.
func Widget() int {
	return core.Helper()
}

// Helper re-exports core.Helper.
var Helper = core.Helper
