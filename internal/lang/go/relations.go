// Package golang provides Go-specific DTOs for language adapters.
package golang

import (
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"

	"github.com/evanmschultz/hylla/internal/core"
)

// ASTFile wraps a parsed Go file and its token file set.
type ASTFile struct {
	File *ast.File
	Fset *token.FileSet
}

// ParseAST parses a Go file into an AST representation.
func ParseAST(path string, src []byte) (*ASTFile, error) {
	if path == "" {
		path = "unknown.go"
	}
	fset := token.NewFileSet()
	file, err := parser.ParseFile(fset, path, src, parser.ParseComments)
	if err != nil {
		return nil, fmt.Errorf("parse go file: %w", err)
	}
	return &ASTFile{File: file, Fset: fset}, nil
}

// RelationForUsage classifies dependency relations using AST context.
func RelationForUsage(astFile *ASTFile, pos Position, targetKind core.BlockKind) (core.DependencyRelation, bool) {
	if astFile == nil || astFile.File == nil || astFile.Fset == nil {
		return "", false
	}
	tokPos := tokenPosFor(astFile.Fset, astFile.File, pos)
	if tokPos == token.NoPos {
		return "", false
	}
	ident, path := identPathAt(astFile.File, tokPos)
	if ident == nil {
		return "", false
	}
	return classifyRelation(path, ident, targetKind)
}

// DefaultRelationForKind provides a conservative relation fallback for a block kind.
func DefaultRelationForKind(kind core.BlockKind) core.DependencyRelation {
	switch kind {
	case core.BlockKindFunc, core.BlockKindMethod, core.BlockKindGenericFunc, core.BlockKindInit:
		return core.RelationCalls
	case core.BlockKindStruct, core.BlockKindInterface, core.BlockKindTypeAlias, core.BlockKindGenericType:
		return core.RelationUsesType
	case core.BlockKindConst, core.BlockKindVar:
		return core.RelationReads
	default:
		return core.RelationUsesType
	}
}

// tokenPosFor converts an LSP-style position into a token.Pos within the file.
func tokenPosFor(fset *token.FileSet, file *ast.File, pos Position) token.Pos {
	if fset == nil || file == nil {
		return token.NoPos
	}
	tokFile := fset.File(file.Pos())
	if tokFile == nil {
		return token.NoPos
	}
	line := pos.Line + 1
	if line <= 0 || line > tokFile.LineCount() {
		return token.NoPos
	}
	start := tokFile.LineStart(line)
	if start == token.NoPos {
		return token.NoPos
	}
	if pos.Column < 0 {
		return token.NoPos
	}
	return start + token.Pos(pos.Column)
}

// identPathAt finds the innermost identifier and its node path for a position.
func identPathAt(file *ast.File, pos token.Pos) (*ast.Ident, []ast.Node) {
	if file == nil || pos == token.NoPos {
		return nil, nil
	}
	var (
		stack    []ast.Node
		best     *ast.Ident
		bestSpan int
		bestPath []ast.Node
	)
	ast.Inspect(file, func(node ast.Node) bool {
		if node == nil {
			if len(stack) > 0 {
				stack = stack[:len(stack)-1]
			}
			return false
		}
		if pos < node.Pos() || pos > node.End() {
			return false
		}
		stack = append(stack, node)
		if ident, ok := node.(*ast.Ident); ok {
			span := int(node.End() - node.Pos())
			if best == nil || span < bestSpan {
				best = ident
				bestSpan = span
				bestPath = append([]ast.Node(nil), stack...)
			}
		}
		return true
	})
	return best, bestPath
}

// classifyRelation derives a dependency relation from the AST path.
func classifyRelation(path []ast.Node, ident *ast.Ident, targetKind core.BlockKind) (core.DependencyRelation, bool) {
	if len(path) == 0 || ident == nil {
		return "", false
	}
	for i := len(path) - 2; i >= 0; i-- {
		switch node := path[i].(type) {
		case *ast.TypeAssertExpr:
			if nodeContainsIdent(node.Type, ident) {
				return core.RelationAsserts, true
			}
		case *ast.CallExpr:
			if nodeContainsIdent(node.Fun, ident) {
				if ident.Name == "panic" && isCallableKind(targetKind) {
					return core.RelationPanics, true
				}
				if isTypeKind(targetKind) {
					return core.RelationConverts, true
				}
				return core.RelationCalls, true
			}
		case *ast.CompositeLit:
			if nodeContainsIdent(node.Type, ident) {
				return core.RelationUsesType, true
			}
		case *ast.Field:
			if nodeContainsIdent(node.Type, ident) {
				if len(node.Names) == 0 {
					return core.RelationEmbeds, true
				}
				return core.RelationUsesType, true
			}
		case *ast.TypeSpec:
			if nodeContainsIdent(node.Type, ident) {
				return core.RelationUsesType, true
			}
		case *ast.ValueSpec:
			if nodeContainsIdent(node.Type, ident) {
				if targetKind == core.BlockKindInterface && valueSpecImplementsAssertion(node) {
					return core.RelationImplements, true
				}
				return core.RelationUsesType, true
			}
		case *ast.AssignStmt:
			if identInExprList(node.Lhs, ident) {
				return core.RelationWrites, true
			}
			if identInExprList(node.Rhs, ident) {
				return core.RelationReads, true
			}
		case *ast.IncDecStmt:
			if nodeContainsIdent(node.X, ident) {
				return core.RelationWrites, true
			}
		case *ast.RangeStmt:
			if nodeContainsIdent(node.Key, ident) || nodeContainsIdent(node.Value, ident) {
				return core.RelationWrites, true
			}
		case *ast.StarExpr, *ast.ArrayType, *ast.MapType, *ast.ChanType, *ast.FuncType, *ast.IndexExpr, *ast.IndexListExpr, *ast.Ellipsis:
			if nodeContainsIdent(node, ident) {
				return core.RelationUsesType, true
			}
		}
	}
	return "", false
}

// nodeContainsIdent reports whether a node contains the target identifier.
func nodeContainsIdent(node ast.Node, ident *ast.Ident) bool {
	if node == nil || ident == nil {
		return false
	}
	found := false
	ast.Inspect(node, func(n ast.Node) bool {
		if n == ident {
			found = true
			return false
		}
		return true
	})
	return found
}

// identInExprList reports whether any expression contains the identifier.
func identInExprList(exprs []ast.Expr, ident *ast.Ident) bool {
	for _, expr := range exprs {
		if nodeContainsIdent(expr, ident) {
			return true
		}
	}
	return false
}

// valueSpecImplementsAssertion reports whether a ValueSpec is an interface assertion.
func valueSpecImplementsAssertion(spec *ast.ValueSpec) bool {
	if spec == nil {
		return false
	}
	if len(spec.Values) == 0 {
		return false
	}
	for _, name := range spec.Names {
		if name != nil && name.Name == "_" {
			return true
		}
	}
	return false
}

// isTypeKind reports whether the block kind represents a type.
func isTypeKind(kind core.BlockKind) bool {
	switch kind {
	case core.BlockKindStruct, core.BlockKindInterface, core.BlockKindTypeAlias, core.BlockKindGenericType:
		return true
	default:
		return false
	}
}

// isCallableKind reports whether a kind represents a callable declaration.
func isCallableKind(kind core.BlockKind) bool {
	switch kind {
	case core.BlockKindFunc, core.BlockKindMethod, core.BlockKindGenericFunc, core.BlockKindInit:
		return true
	default:
		return false
	}
}
