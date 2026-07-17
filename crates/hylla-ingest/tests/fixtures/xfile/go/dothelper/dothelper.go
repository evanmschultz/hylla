// xfile go fixture: package intended to be dot-imported — its exported names
// enter the importer's scope unqualified.
package dothelper

// Dotted is referenced unqualified through a dot import.
func Dotted() int {
	return 3
}
