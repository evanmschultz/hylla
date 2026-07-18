// xfile go fixture: a vendored copy of an external package. Under vendoring the
// import path resolves here; without it, to the module cache — so the concrete
// source is build-mode-dependent.
package lib

// V is the vendored symbol.
func V() int {
	return 5
}
