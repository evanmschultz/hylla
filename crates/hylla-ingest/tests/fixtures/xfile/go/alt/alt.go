// xfile go fixture: same-name Helper in a DIFFERENT package — import path must
// disambiguate; resolution never collapses onto this distractor.
package alt

// Helper is a same-named distractor in a different import path.
func Helper() int {
	return 99
}
