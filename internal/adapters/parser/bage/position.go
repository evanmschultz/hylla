package bage

import (
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/hylla-io/bage/pkg/bage"
)

// positionFromNode converts a bage parse-tree node span into Hylla's
// byte-addressed Position. The mapping follows SPEC §6.7.5 and bage/main/HYLLA_NODE_CONTRACT:
//   - bage byte offsets (StartByte, EndByte) are 0-based half-open and map unchanged.
//   - bage Point.Row is 0-based; add 1 to produce 1-based Position.StartLine/EndLine.
//   - bage Point.Col is a 0-based byte column; map unchanged to Position.StartCol/EndCol.
func positionFromNode(n bage.Node) core.Position {
	return core.Position{
		StartByte: n.StartByte,
		EndByte:   n.EndByte,
		StartLine: n.StartPoint.Row + 1,
		EndLine:   n.EndPoint.Row + 1,
		StartCol:  n.StartPoint.Col,
		EndCol:    n.EndPoint.Col,
	}
}
