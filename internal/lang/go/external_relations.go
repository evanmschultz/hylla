// Package golang provides Go-specific DTOs for language adapters.
package golang

import (
	"go/ast"
	"go/token"

	"github.com/evanmschultz/hylla/internal/core"
)

// SelectorRelation captures a dependency relation for a selector expression.
type SelectorRelation struct {
	Position Position                // Position is the selector location in the source.
	Name     string                  // Name is the selector identifier.
	Relation core.DependencyRelation // Relation classifies the selector usage.
}

// SelectorRelations extracts dependency relations for selector expressions.
func SelectorRelations(astFile *ASTFile) []SelectorRelation {
	if astFile == nil || astFile.File == nil || astFile.Fset == nil {
		return nil
	}
	var (
		relations []SelectorRelation
		stack     []ast.Node
	)
	ast.Inspect(astFile.File, func(node ast.Node) bool {
		if node == nil {
			if len(stack) > 0 {
				stack = stack[:len(stack)-1]
			}
			return false
		}
		stack = append(stack, node)
		selector, ok := node.(*ast.SelectorExpr)
		if !ok {
			return true
		}
		relation, ok := relationForSelector(stack, selector)
		if !ok {
			relation = core.RelationUsesType
		}
		pos, ok := positionForToken(astFile.Fset, selector.Sel.Pos())
		if !ok {
			return true
		}
		relations = append(relations, SelectorRelation{
			Position: pos,
			Name:     selector.Sel.Name,
			Relation: relation,
		})
		return true
	})
	return relations
}

// relationForSelector classifies dependency relations from a selector expression path.
func relationForSelector(path []ast.Node, selector *ast.SelectorExpr) (core.DependencyRelation, bool) {
	if selector == nil || len(path) == 0 {
		return "", false
	}
	for i := len(path) - 2; i >= 0; i-- {
		switch node := path[i].(type) {
		case *ast.TypeAssertExpr:
			if nodeContainsExpr(node.Type, selector) {
				return core.RelationAsserts, true
			}
		case *ast.CallExpr:
			if nodeContainsExpr(node.Fun, selector) {
				return core.RelationCalls, true
			}
		case *ast.CompositeLit:
			if nodeContainsExpr(node.Type, selector) {
				return core.RelationUsesType, true
			}
		case *ast.Field:
			if nodeContainsExpr(node.Type, selector) {
				if len(node.Names) == 0 {
					return core.RelationEmbeds, true
				}
				return core.RelationUsesType, true
			}
		case *ast.TypeSpec:
			if nodeContainsExpr(node.Type, selector) {
				return core.RelationUsesType, true
			}
		case *ast.ValueSpec:
			if nodeContainsExpr(node.Type, selector) {
				if valueSpecImplementsAssertion(node) {
					return core.RelationImplements, true
				}
				return core.RelationUsesType, true
			}
			if exprInExprList(node.Values, selector) {
				return core.RelationReads, true
			}
		case *ast.AssignStmt:
			if exprInExprList(node.Lhs, selector) {
				return core.RelationWrites, true
			}
			if exprInExprList(node.Rhs, selector) {
				return core.RelationReads, true
			}
		case *ast.IncDecStmt:
			if nodeContainsExpr(node.X, selector) {
				return core.RelationWrites, true
			}
		case *ast.RangeStmt:
			if nodeContainsExpr(node.Key, selector) || nodeContainsExpr(node.Value, selector) {
				return core.RelationWrites, true
			}
			if nodeContainsExpr(node.X, selector) {
				return core.RelationReads, true
			}
		case *ast.StarExpr, *ast.ArrayType, *ast.MapType, *ast.ChanType, *ast.FuncType, *ast.IndexExpr, *ast.IndexListExpr, *ast.Ellipsis:
			if nodeContainsExpr(node, selector) {
				return core.RelationUsesType, true
			}
		}
	}
	return "", false
}

// nodeContainsExpr reports whether a node contains the target expression.
func nodeContainsExpr(node ast.Node, expr ast.Expr) bool {
	if node == nil || expr == nil {
		return false
	}
	found := false
	ast.Inspect(node, func(n ast.Node) bool {
		if n == expr {
			found = true
			return false
		}
		return true
	})
	return found
}

// exprInExprList reports whether any expression contains the selector expression.
func exprInExprList(exprs []ast.Expr, selector *ast.SelectorExpr) bool {
	for _, expr := range exprs {
		if nodeContainsExpr(expr, selector) {
			return true
		}
	}
	return false
}

// positionForToken converts a token position into a 0-based line/column pair.
func positionForToken(fset *token.FileSet, pos token.Pos) (Position, bool) {
	if fset == nil || pos == token.NoPos {
		return Position{}, false
	}
	filePos := fset.Position(pos)
	if !filePos.IsValid() {
		return Position{}, false
	}
	line := filePos.Line - 1
	column := filePos.Column - 1
	if line < 0 || column < 0 {
		return Position{}, false
	}
	return Position{Line: line, Column: column}, true
}
