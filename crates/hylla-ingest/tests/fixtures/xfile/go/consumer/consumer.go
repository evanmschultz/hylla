// xfile go fixture: plain import, aliased import, dot-import (AMBIGUOUS), and a
// vendored external import (AMBIGUOUS).
package consumer

import (
	"example.com/x/api"
	c "example.com/x/core"
	. "example.com/x/dothelper"
	"thirdparty.example/lib"
)

// Run exercises every import above.
func Run() int {
	return api.Widget() + c.Helper() + Dotted() + lib.V()
}
