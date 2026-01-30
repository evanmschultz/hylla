// Package treesitter implements the parser port using Tree-sitter.
package treesitter

import (
	"context"
	"fmt"
	"net/url"
	"os"
	"path/filepath"
	"strings"

	tree_sitter "github.com/tree-sitter/go-tree-sitter"
	tree_sitter_go "github.com/tree-sitter/tree-sitter-go/bindings/go"

	"github.com/evanmschultz/hylla/internal/core"
	golang "github.com/evanmschultz/hylla/internal/lang/go"
)

// Parser wraps Tree-sitter for Go source extraction.
type Parser struct{}

// New constructs a Tree-sitter parser adapter.
func New() *Parser {
	return &Parser{}
}

// ParseFiles parses the provided Go files and returns minimal DTOs.
func (p *Parser) ParseFiles(ctx context.Context, paths []string) ([]golang.File, error) {
	_ = ctx
	if len(paths) == 0 {
		return nil, nil
	}

	parser := tree_sitter.NewParser()
	defer parser.Close()
	if err := parser.SetLanguage(tree_sitter.NewLanguage(tree_sitter_go.Language())); err != nil {
		return nil, fmt.Errorf("set tree-sitter language: %w", err)
	}

	files := make([]golang.File, 0, len(paths))
	for _, path := range paths {
		content, err := os.ReadFile(path)
		if err != nil {
			return nil, fmt.Errorf("read source file: %w", err)
		}
		tree := parser.Parse(content, nil)
		root := tree.RootNode()
		pkgName := findPackageName(root, content)
		docComment := findFileDocComment(root, content)
		decls := findDecls(root, content)
		imports := findImports(root, content)
		tree.Close()

		absPath, err := filepath.Abs(path)
		if err != nil {
			return nil, fmt.Errorf("abs path: %w", err)
		}
		fileURI := fileURI(absPath)

		files = append(files, golang.File{
			URI:               fileURI,
			Path:              absPath,
			PackageName:       pkgName,
			PackageImportPath: "",
			Build:             golang.BuildLabelsFromSource(absPath, content),
			Decls:             decls,
			Imports:           imports,
			DocComment:        docComment,
			Source:            content,
		})
	}
	return files, nil
}

// fileURI converts a filesystem path to a file:// URI.
func fileURI(path string) string {
	uri := url.URL{Scheme: "file", Path: filepath.ToSlash(path)}
	return uri.String()
}

// findPackageName extracts the declared package name from the CST.
func findPackageName(root *tree_sitter.Node, src []byte) string {
	if root == nil {
		return ""
	}
	for i := uint(0); i < uint(root.NamedChildCount()); i++ {
		child := root.NamedChild(i)
		if child.Kind() != "package_clause" {
			continue
		}
		for j := uint(0); j < uint(child.NamedChildCount()); j++ {
			ident := child.NamedChild(j)
			if ident.Kind() == "package_identifier" || ident.Kind() == "identifier" {
				return ident.Utf8Text(src)
			}
		}
	}
	return ""
}

// findFileDocComment returns the package-level doc comment when present.
func findFileDocComment(root *tree_sitter.Node, src []byte) string {
	if root == nil {
		return ""
	}
	for i := uint(0); i < uint(root.NamedChildCount()); i++ {
		child := root.NamedChild(i)
		if child.Kind() == "package_clause" {
			return docCommentForNode(child, src)
		}
	}
	return ""
}

// findDecls extracts top-level declarations from the syntax tree.
func findDecls(root *tree_sitter.Node, src []byte) []golang.Decl {
	if root == nil {
		return nil
	}
	decls := make([]golang.Decl, 0)
	for i := uint(0); i < uint(root.NamedChildCount()); i++ {
		child := root.NamedChild(i)
		switch child.Kind() {
		case "function_declaration":
			if decl := declFromFunction(child, src); decl.Name != "" {
				decls = append(decls, decl)
			}
		case "method_declaration":
			if decl := declFromMethod(child, src); decl.Name != "" {
				decls = append(decls, decl)
			}
		case "type_declaration":
			decls = append(decls, declsFromTypeDecl(child, src)...)
		case "const_declaration":
			decls = append(decls, declsFromValueSpecs(child, src, "const_spec", core.BlockKindConst)...)
		case "var_declaration":
			decls = append(decls, declsFromValueSpecs(child, src, "var_spec", core.BlockKindVar)...)
		}
	}
	return decls
}

// findImports extracts import specs from the syntax tree.
func findImports(root *tree_sitter.Node, src []byte) []golang.Import {
	if root == nil {
		return nil
	}
	imports := make([]golang.Import, 0)
	for i := uint(0); i < uint(root.NamedChildCount()); i++ {
		child := root.NamedChild(i)
		if child.Kind() != "import_declaration" {
			continue
		}
		imports = append(imports, importsFromNode(child, src)...)
	}
	return imports
}

// declFromFunction builds a declaration from a function node.
func declFromFunction(node *tree_sitter.Node, src []byte) golang.Decl {
	nameNode := node.ChildByFieldName("name")
	name := nodeText(nameNode, src)
	kind := core.BlockKindFunc
	if node.ChildByFieldName("type_parameters") != nil {
		kind = core.BlockKindGenericFunc
	}
	if name == "init" {
		kind = core.BlockKindInit
	}
	return golang.Decl{
		Name:      name,
		Kind:      kind,
		NameRange: rangeFromNode(nameNode),
		SpanRange: rangeFromNode(node),
		Doc:       docCommentForNode(node, src),
	}
}

// declFromMethod builds a declaration from a method node.
func declFromMethod(node *tree_sitter.Node, src []byte) golang.Decl {
	nameNode := node.ChildByFieldName("name")
	receiverNode := node.ChildByFieldName("receiver")
	receiverType := receiverTypeNode(receiverNode)
	return golang.Decl{
		Name:          nodeText(nameNode, src),
		Receiver:      receiverTypeName(receiverNode, src),
		Kind:          core.BlockKindMethod,
		NameRange:     rangeFromNode(nameNode),
		SpanRange:     rangeFromNode(node),
		ReceiverRange: rangeFromNode(receiverType),
		Doc:           docCommentForNode(node, src),
	}
}

// declsFromTypeDecl builds declarations from a type_declaration node.
func declsFromTypeDecl(node *tree_sitter.Node, src []byte) []golang.Decl {
	decls := make([]golang.Decl, 0)
	for i := uint(0); i < uint(node.NamedChildCount()); i++ {
		child := node.NamedChild(i)
		switch child.Kind() {
		case "type_spec":
			decls = append(decls, declFromTypeSpec(child, src))
		case "type_alias":
			decls = append(decls, declFromTypeAlias(child, src))
		}
	}
	return decls
}

// declFromTypeSpec builds a declaration from a type_spec node.
func declFromTypeSpec(node *tree_sitter.Node, src []byte) golang.Decl {
	nameNode := node.ChildByFieldName("name")
	typeNode := node.ChildByFieldName("type")
	kind := core.BlockKindTypeAlias
	if node.ChildByFieldName("type_parameters") != nil {
		kind = core.BlockKindGenericType
	} else if typeNode != nil {
		switch typeNode.Kind() {
		case "struct_type":
			kind = core.BlockKindStruct
		case "interface_type":
			kind = core.BlockKindInterface
		}
	}
	doc := docCommentForNode(node, src)
	if doc == "" {
		doc = docCommentForNode(node.Parent(), src)
	}
	return golang.Decl{
		Name:      nodeText(nameNode, src),
		Kind:      kind,
		NameRange: rangeFromNode(nameNode),
		SpanRange: rangeFromNode(node),
		Doc:       doc,
	}
}

// declFromTypeAlias builds a declaration from a type_alias node.
func declFromTypeAlias(node *tree_sitter.Node, src []byte) golang.Decl {
	nameNode := node.ChildByFieldName("name")
	doc := docCommentForNode(node, src)
	if doc == "" {
		doc = docCommentForNode(node.Parent(), src)
	}
	return golang.Decl{
		Name:      nodeText(nameNode, src),
		Kind:      core.BlockKindTypeAlias,
		NameRange: rangeFromNode(nameNode),
		SpanRange: rangeFromNode(node),
		Doc:       doc,
	}
}

// declsFromValueSpecs builds declarations for const/var specs by name.
func declsFromValueSpecs(node *tree_sitter.Node, src []byte, specKind string, kind core.BlockKind) []golang.Decl {
	specs := findNamedNodes(node, specKind)
	decls := make([]golang.Decl, 0)
	for _, spec := range specs {
		doc := docCommentForNode(spec, src)
		if doc == "" {
			doc = docCommentForNode(spec.Parent(), src)
		}
		for _, nameNode := range specNameNodes(spec) {
			decls = append(decls, golang.Decl{
				Name:      nodeText(nameNode, src),
				Kind:      kind,
				NameRange: rangeFromNode(nameNode),
				SpanRange: rangeFromNode(spec),
				Doc:       doc,
			})
		}
	}
	return decls
}

// importsFromNode collects import specs within a subtree.
func importsFromNode(node *tree_sitter.Node, src []byte) []golang.Import {
	specs := findNamedNodes(node, "import_spec")
	imports := make([]golang.Import, 0, len(specs))
	for _, spec := range specs {
		pathNode := spec.ChildByFieldName("path")
		if pathNode == nil {
			continue
		}
		path := stringLiteralValue(nodeText(pathNode, src))
		if path == "" {
			continue
		}
		alias := ""
		if aliasNode := spec.ChildByFieldName("name"); aliasNode != nil {
			alias = nodeText(aliasNode, src)
		}
		imports = append(imports, golang.Import{
			Path:  path,
			Alias: alias,
		})
	}
	return imports
}

// findNamedNodes returns all named nodes matching a kind within a subtree.
func findNamedNodes(root *tree_sitter.Node, kind string) []*tree_sitter.Node {
	if root == nil || kind == "" {
		return nil
	}
	var nodes []*tree_sitter.Node
	var walk func(node *tree_sitter.Node)
	walk = func(node *tree_sitter.Node) {
		if node == nil {
			return
		}
		if node.Kind() == kind {
			nodes = append(nodes, node)
		}
		for i := uint(0); i < uint(node.NamedChildCount()); i++ {
			walk(node.NamedChild(i))
		}
	}
	walk(root)
	return nodes
}

// specNameNodes returns identifier nodes in a const/var spec.
func specNameNodes(spec *tree_sitter.Node) []*tree_sitter.Node {
	if spec == nil {
		return nil
	}
	var names []*tree_sitter.Node
	for i := uint(0); i < uint(spec.NamedChildCount()); i++ {
		child := spec.NamedChild(i)
		if child.Kind() == "identifier" {
			names = append(names, child)
		}
	}
	return names
}

// receiverTypeName extracts the receiver type identifier for a method.
func receiverTypeName(receiverList *tree_sitter.Node, src []byte) string {
	if receiverList == nil {
		return ""
	}
	typeNode := receiverTypeNode(receiverList)
	return nodeText(typeNode, src)
}

// receiverTypeNode finds the type_identifier for a receiver parameter list.
func receiverTypeNode(receiverList *tree_sitter.Node) *tree_sitter.Node {
	params := findNamedNodes(receiverList, "parameter_declaration")
	for _, param := range params {
		typeNode := param.ChildByFieldName("type")
		if typeNode == nil {
			continue
		}
		if ident := findFirstNamedChild(typeNode, "type_identifier"); ident != nil {
			return ident
		}
		if ident := findFirstNamedChild(typeNode, "identifier"); ident != nil {
			return ident
		}
	}
	return nil
}

// findFirstNamedChild finds the first named child matching kind in a subtree.
func findFirstNamedChild(root *tree_sitter.Node, kind string) *tree_sitter.Node {
	if root == nil {
		return nil
	}
	if root.Kind() == kind {
		return root
	}
	for i := uint(0); i < uint(root.NamedChildCount()); i++ {
		if found := findFirstNamedChild(root.NamedChild(i), kind); found != nil {
			return found
		}
	}
	return nil
}

// nodeText returns the node text when possible.
func nodeText(node *tree_sitter.Node, src []byte) string {
	if node == nil {
		return ""
	}
	return node.Utf8Text(src)
}

// docCommentForNode extracts the leading doc comment for a node.
func docCommentForNode(node *tree_sitter.Node, src []byte) string {
	if node == nil {
		return ""
	}
	return joinDocComments(leadingCommentNodes(node, src), src)
}

// leadingCommentNodes collects consecutive comment siblings immediately before node.
func leadingCommentNodes(node *tree_sitter.Node, src []byte) []*tree_sitter.Node {
	if node == nil {
		return nil
	}
	var comments []*tree_sitter.Node
	nextStart := node.StartByte()
	for prev := node.PrevNamedSibling(); prev != nil; prev = prev.PrevNamedSibling() {
		if prev.Kind() != "comment" {
			break
		}
		if hasBlankLineBetween(src, prev.EndByte(), nextStart) {
			break
		}
		comments = append([]*tree_sitter.Node{prev}, comments...)
		nextStart = prev.StartByte()
	}
	return comments
}

// joinDocComments normalizes and joins comment nodes into a docstring.
func joinDocComments(nodes []*tree_sitter.Node, src []byte) string {
	if len(nodes) == 0 {
		return ""
	}
	parts := make([]string, 0, len(nodes))
	for _, node := range nodes {
		text := strings.TrimSpace(nodeText(node, src))
		if text == "" {
			continue
		}
		parts = append(parts, normalizeComment(text))
	}
	if len(parts) == 0 {
		return ""
	}
	return strings.TrimSpace(strings.Join(parts, "\n"))
}

// normalizeComment strips Go comment delimiters and leading markers.
func normalizeComment(raw string) string {
	raw = strings.TrimSpace(raw)
	if strings.HasPrefix(raw, "//") {
		lines := strings.Split(raw, "\n")
		for i, line := range lines {
			line = strings.TrimLeft(line, " \t")
			line = strings.TrimPrefix(line, "//")
			line = strings.TrimPrefix(line, " ")
			lines[i] = line
		}
		return strings.TrimSpace(strings.Join(lines, "\n"))
	}
	if strings.HasPrefix(raw, "/*") {
		raw = strings.TrimPrefix(raw, "/*")
		raw = strings.TrimSuffix(raw, "*/")
		lines := strings.Split(raw, "\n")
		for i, line := range lines {
			line = strings.TrimSpace(line)
			line = strings.TrimPrefix(line, "*")
			line = strings.TrimPrefix(line, " ")
			lines[i] = line
		}
		return strings.TrimSpace(strings.Join(lines, "\n"))
	}
	return strings.TrimSpace(raw)
}

// hasBlankLineBetween reports whether the slice contains a blank line.
func hasBlankLineBetween(src []byte, start, end uint) bool {
	if int(start) >= len(src) || int(end) > len(src) || start >= end {
		return false
	}
	for i := int(start); i < int(end); i++ {
		if src[i] != '\n' {
			continue
		}
		j := i + 1
		for j < int(end) && (src[j] == ' ' || src[j] == '\t' || src[j] == '\r') {
			j++
		}
		if j < int(end) && src[j] == '\n' {
			return true
		}
	}
	return false
}

// rangeFromNode converts a tree-sitter node range into a DTO range.
func rangeFromNode(node *tree_sitter.Node) golang.Range {
	if node == nil {
		return golang.Range{}
	}
	rng := node.Range()
	return golang.Range{
		Start: golang.Position{Line: int(rng.StartPoint.Row), Column: int(rng.StartPoint.Column)},
		End:   golang.Position{Line: int(rng.EndPoint.Row), Column: int(rng.EndPoint.Column)},
	}
}

// stringLiteralValue strips quotes from a Go string literal.
func stringLiteralValue(raw string) string {
	if len(raw) < 2 {
		return raw
	}
	if (raw[0] == '"' && raw[len(raw)-1] == '"') || (raw[0] == '`' && raw[len(raw)-1] == '`') {
		return raw[1 : len(raw)-1]
	}
	return raw
}
