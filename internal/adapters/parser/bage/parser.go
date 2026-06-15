package bage

import (
	"context"
	"fmt"
	"net/url"
	"sort"
	"strings"

	"github.com/hylla-io/bage/pkg/bage"

	"github.com/evanmschultz/hylla/internal/ports"
)

// Parser adapts bage's parser to Hylla's ParserPort interface.
type Parser struct{}

// NewParser creates a new bage-backed ParserPort adapter.
func NewParser() ports.ParserPort {
	return &Parser{}
}

// ParseFiles implements ports.ParserPort.
// For each path, opens the file via bage.OpenFile, closes it before moving to
// the next path (so a large path list never holds every native tree handle open
// at once), and populates a ParsedFile with path, file:// URI, declarations,
// doc comments, imports, and per-decl container types. Decls come from
// bage.Outline in source order; doc/import/container enrichment is derived by
// walking the bage CST (of.Tree). Preserves input order.
// If any file fails to open, returns an error for the entire call.
func (p *Parser) ParseFiles(ctx context.Context, paths []string) ([]ports.ParsedFile, error) {
	result := make([]ports.ParsedFile, 0, len(paths))

	for _, path := range paths {
		parsed, err := parseOne(ctx, path)
		if err != nil {
			return nil, err
		}
		result = append(result, parsed)
	}

	return result, nil
}

// parseOne opens, parses, and closes a single file. It exists as a standalone
// helper so the OpenedFile is closed at the end of THIS function — i.e. at the
// end of each path's iteration in ParseFiles — rather than being deferred until
// the whole batch returns (the original defer-in-loop leak). The native tree
// handle is freed via of.Close before the next path opens.
func parseOne(ctx context.Context, path string) (ports.ParsedFile, error) {
	of, err := bage.OpenFile(ctx, path)
	if err != nil {
		return ports.ParsedFile{}, fmt.Errorf("open %s: %w", path, err)
	}
	defer of.Close()

	uri := pathToFileURI(path)

	// Populate declarations from bage.Outline.
	symbols := bage.Outline(of.Tree)
	decls := make([]ports.Decl, 0, len(symbols))
	for _, sym := range symbols {
		decls = append(decls, symbolToDecl(sym))
	}

	parsed := ports.ParsedFile{
		Path:  path,
		URI:   uri,
		Decls: decls,
	}

	// Enrich with CST-derived data: doc comments, imports, container types.
	// Guard against a nil tree/root (e.g. the grammar-free text fallback sets
	// Tree.Native == nil but still materializes Root; a truly absent root would
	// crash the walk) so enrichment is strictly best-effort and never panics.
	if of.Tree != nil && of.Tree.Root != nil {
		enrich(&parsed, of.Tree)
	}

	return parsed, nil
}

// commentNode is a flattened CST comment node: its raw text plus the byte range
// it occupied, used to associate contiguous comment runs with declarations.
type commentNode struct {
	startByte int
	endByte   int
	text      string
}

// importNode carries an extracted import path and optional alias along with its
// start byte (for source-order sorting).
type importNode struct {
	startByte int
	imp       ports.Import
}

// enrich walks the CST once and populates parsed.Doc, per-decl Doc,
// parsed.Imports, parsed.PackageName, and per-decl ContainerType. It is
// language-agnostic: it keys off tree-sitter node-kind substrings ("comment",
// "import", "package"/"module") rather than a fixed per-language grammar, so it
// degrades to best-effort (leaving fields empty) for grammars whose shapes it
// cannot recognize. See associateDocs for the comment-association heuristic.
func enrich(parsed *ports.ParsedFile, tree *bage.Tree) {
	src := tree.Source

	var (
		comments    []commentNode
		imports     []importNode
		packageName string
		// containerByLine maps a 0-based declaration start line to the name of
		// its enclosing type/class/impl container. Decls do not retain byte
		// offsets, but they do retain BodyRange.Start.Line, so line is the seam
		// we use to project container ownership back onto ports.Decl.
		containerByLine = map[int]string{}
	)

	// walk visits every node depth-first, collecting comments/imports/package,
	// and recording the enclosing named-type container for descendant decls.
	var walk func(n *bage.Node, container string)
	walk = func(n *bage.Node, container string) {
		if n == nil {
			return
		}
		kind := n.Kind
		switch {
		case strings.Contains(kind, "comment"):
			comments = append(comments, commentNode{
				startByte: n.StartByte,
				endByte:   n.EndByte,
				text:      sliceBytes(src, n.StartByte, n.EndByte),
			})
		case strings.Contains(kind, "import"):
			collectImports(n, src, &imports)
		case packageName == "" && isPackageKind(kind):
			packageName = packageNameFromNode(n, src)
		}

		// Container association is two-pronged because languages express
		// ownership differently:
		//   1. Lexical nesting (Python/TS/Rust): a method/function defined inside
		//      a class/impl body inherits the enclosing container name.
		//   2. Go method receivers: a method_declaration is NOT lexically nested
		//      under its type; the owner is the receiver type, read from the
		//      method's receiver parameter list.
		if recv := goReceiverType(n, src); recv != "" {
			if _, ok := containerByLine[n.StartPoint.Row]; !ok {
				containerByLine[n.StartPoint.Row] = recv
			}
		} else if container != "" && isMemberKind(kind) {
			if _, ok := containerByLine[n.StartPoint.Row]; !ok {
				containerByLine[n.StartPoint.Row] = container
			}
		}

		// Determine the container to propagate to children. A type/class/impl
		// node names the container for the declarations nested inside it.
		childContainer := container
		if name := containerName(n, src); name != "" {
			childContainer = name
		}
		for _, c := range n.Children {
			walk(c, childContainer)
		}
	}
	walk(tree.Root, "")

	parsed.PackageName = packageName

	// Sort + dedup imports by start byte.
	sort.Slice(imports, func(i, j int) bool { return imports[i].startByte < imports[j].startByte })
	seen := map[int]bool{}
	for _, in := range imports {
		if seen[in.startByte] {
			continue
		}
		seen[in.startByte] = true
		parsed.Imports = append(parsed.Imports, in.imp)
	}

	comments = dedupComments(comments)
	associateDocs(parsed, comments, src)

	// Project container ownership onto decls via their start line.
	for i := range parsed.Decls {
		if name, ok := containerByLine[parsed.Decls[i].BodyRange.Start.Line]; ok {
			parsed.Decls[i].ContainerType = name
		}
	}
}

// goReceiverType returns the receiver type name of a Go method_declaration, or
// "" if n is not a method or has no recoverable receiver. In tree-sitter-go a
// method_declaration's first child after "func" is the receiver parameter_list;
// its parameter_declaration holds the receiver type as a type_identifier
// (optionally wrapped in a pointer_type for a *T receiver). We descend to the
// first type_identifier under the receiver list, which is the owning type name.
func goReceiverType(n *bage.Node, src []byte) string {
	if !strings.Contains(n.Kind, "method_declaration") {
		return ""
	}
	for _, c := range n.Children {
		if c.Kind != "parameter_list" {
			continue
		}
		if id := firstTypeIdentifier(c, src); id != "" {
			return id
		}
		// Only the receiver (the first parameter_list) is inspected; if the
		// receiver list yielded no type, stop rather than reading the arg list.
		return ""
	}
	return ""
}

// firstTypeIdentifier returns the text of the first type_identifier descendant
// of n (unwrapping pointer_type), or "" when none is present.
func firstTypeIdentifier(n *bage.Node, src []byte) string {
	if n == nil {
		return ""
	}
	if n.Kind == "type_identifier" {
		return strings.TrimSpace(sliceBytes(src, n.StartByte, n.EndByte))
	}
	for _, c := range n.Children {
		if id := firstTypeIdentifier(c, src); id != "" {
			return id
		}
	}
	return ""
}

// isMemberKind reports whether a node kind denotes a declaration that can be
// owned by an enclosing type/class/impl container (a method, a function defined
// inside a class body, or a struct/interface field).
func isMemberKind(kind string) bool {
	return strings.Contains(kind, "method") ||
		strings.Contains(kind, "function_definition") ||
		strings.Contains(kind, "field_declaration")
}

// dedupComments removes comment nodes sharing a start byte (the root is visited
// twice by enrich's walk), preserving the first occurrence in source order.
func dedupComments(in []commentNode) []commentNode {
	sort.Slice(in, func(i, j int) bool { return in[i].startByte < in[j].startByte })
	out := in[:0]
	prev := -1
	for _, c := range in {
		if c.startByte == prev {
			continue
		}
		prev = c.startByte
		out = append(out, c)
	}
	return out
}

// associateDocs attaches comment runs to file-level and per-decl Doc fields.
//
// Heuristic (language-agnostic, tree-sitter): a maximal run of comment nodes
// that are byte-contiguous (only whitespace between consecutive comments, and
// only whitespace between the run's end and the declaration it precedes) is
// that declaration's doc. The leading comment run before the FIRST declaration
// at file scope, when not consumed by any declaration, is the file/package Doc.
//
// ports.Decl does not retain byte offsets, so association is done by LINE: each
// Decl carries BodyRange.Start.Line (0-based). For each contiguous comment run
// we compute the line immediately following the run and attach the run to the
// decl that starts on that line (when only whitespace/one newline separates
// them — a blank line detaches the run).
func associateDocs(parsed *ports.ParsedFile, comments []commentNode, src []byte) {
	if len(comments) == 0 {
		return
	}

	// Build contiguous comment runs: consecutive comments separated only by
	// whitespace (a blank line — two newlines — breaks the run).
	type run struct {
		startByte int
		endByte   int
		texts     []string
	}
	var runs []run
	for _, c := range comments {
		if n := len(runs); n > 0 && onlyWhitespaceNoBlankLine(src, runs[n-1].endByte, c.startByte) {
			runs[n-1].endByte = c.endByte
			runs[n-1].texts = append(runs[n-1].texts, c.text)
			continue
		}
		runs = append(runs, run{startByte: c.startByte, endByte: c.endByte, texts: []string{c.text}})
	}

	// Map each decl's 0-based start line to its index for run attachment.
	declStartLineToIdx := map[int]int{}
	for i, d := range parsed.Decls {
		declStartLineToIdx[d.BodyRange.Start.Line] = i
	}

	usedByDecl := make([]bool, len(runs))
	for ri := range runs {
		r := runs[ri]
		// Line (0-based) of the byte immediately after the comment run.
		afterLine := lineOfByte(src, r.endByte)
		// The declaration this run documents starts on afterLine or the next
		// line if a single newline follows. Scan forward a couple of lines for
		// the matching decl (skip at most one blank line is NOT allowed — only
		// directly-adjacent, so check afterLine and afterLine+1 catches the
		// newline that terminates the last comment).
		for probe := afterLine; probe <= afterLine+1; probe++ {
			if idx, ok := declStartLineToIdx[probe]; ok {
				if onlyWhitespaceNoBlankLine(src, r.endByte, byteOfLineStart(src, probe)) {
					parsed.Decls[idx].Doc = cleanDoc(r.texts)
					usedByDecl[ri] = true
				}
				break
			}
		}
	}

	// The first comment run not consumed by a declaration, appearing before the
	// first declaration, becomes the file/package Doc.
	firstDeclLine := -1
	if len(parsed.Decls) > 0 {
		firstDeclLine = parsed.Decls[0].BodyRange.Start.Line
	}
	for ri := range runs {
		if usedByDecl[ri] {
			continue
		}
		runEndLine := lineOfByte(src, runs[ri].endByte)
		if firstDeclLine == -1 || runEndLine < firstDeclLine {
			parsed.Doc = cleanDoc(runs[ri].texts)
			break
		}
	}
}

// cleanDoc strips comment markers from each comment line and joins the run into
// a single doc string. It handles the common markers generically: line markers
// (// and #) and block delimiters (/* ... */), plus a leading "*" on continued
// block-comment lines. Markers are stripped, surrounding whitespace trimmed.
func cleanDoc(texts []string) string {
	var lines []string
	for _, t := range texts {
		t = strings.TrimSpace(t)
		// Block comment: strip /* and */, then split inner lines.
		if strings.HasPrefix(t, "/*") {
			t = strings.TrimPrefix(t, "/*")
			t = strings.TrimSuffix(t, "*/")
			for _, ln := range strings.Split(t, "\n") {
				ln = strings.TrimSpace(ln)
				ln = strings.TrimPrefix(ln, "*")
				ln = strings.TrimSpace(ln)
				if ln != "" {
					lines = append(lines, ln)
				}
			}
			continue
		}
		// Line comment markers: // or #.
		t = strings.TrimPrefix(t, "//")
		t = strings.TrimPrefix(t, "#")
		t = strings.TrimSpace(t)
		if t != "" {
			lines = append(lines, t)
		}
	}
	return strings.Join(lines, "\n")
}

// collectImports extracts import paths (and aliases) from an import node. It
// recurses, so it handles both a single import_declaration with one spec and a
// grouped import_spec_list with many specs. An import "spec" node holds a string
// literal path and an optional alias identifier; we read the path from the
// string-literal child and the alias from a preceding identifier child.
func collectImports(n *bage.Node, src []byte, out *[]importNode) {
	if n == nil {
		return
	}
	// A spec-like node: contains a string literal we treat as the path.
	if strings.Contains(n.Kind, "spec") || strings.Contains(n.Kind, "import_from") || strings.Contains(n.Kind, "import_statement") {
		path, alias := importPathAndAlias(n, src)
		if path != "" {
			*out = append(*out, importNode{startByte: n.StartByte, imp: ports.Import{Path: path, Alias: alias}})
			return
		}
	}
	// If this node itself directly wraps a single string literal path (e.g. a
	// bare import_declaration with one inline spec and no spec_list), extract.
	if path, alias := importPathAndAlias(n, src); path != "" && len(n.Children) == 0 {
		*out = append(*out, importNode{startByte: n.StartByte, imp: ports.Import{Path: path, Alias: alias}})
		return
	}
	for _, c := range n.Children {
		collectImports(c, src, out)
	}
}

// importPathAndAlias pulls the canonical import path (from a string-literal
// child) and optional alias (from an identifier/dot/blank child preceding it)
// out of an import-spec-like node. The path is unquoted; the alias is the raw
// identifier text ("_" for a blank import). Best-effort: returns "" path when
// no string-literal child is found.
func importPathAndAlias(n *bage.Node, src []byte) (path, alias string) {
	for _, c := range n.Children {
		switch {
		case strings.Contains(c.Kind, "string") || strings.Contains(c.Kind, "dotted_name"):
			if path == "" {
				path = unquote(sliceBytes(src, c.StartByte, c.EndByte))
			}
		case c.Kind == "identifier" || c.Kind == "package_identifier" || c.Kind == "blank_identifier" || c.Kind == "dot" || c.Kind == "aliased_import":
			if alias == "" {
				alias = strings.TrimSpace(sliceBytes(src, c.StartByte, c.EndByte))
			}
		}
	}
	return path, alias
}

// containerName returns the declared name of a node when that node is a
// type/class/impl container (the enclosing-type owner for its child decls),
// else "". It reads the name from a name/identifier child.
func containerName(n *bage.Node, src []byte) string {
	k := n.Kind
	isContainer := strings.Contains(k, "class") ||
		strings.Contains(k, "impl") ||
		k == "type_spec" ||
		strings.Contains(k, "interface_type") ||
		strings.Contains(k, "struct_type")
	if !isContainer {
		return ""
	}
	for _, c := range n.Children {
		if strings.Contains(c.Kind, "identifier") || c.Kind == "type_identifier" {
			return strings.TrimSpace(sliceBytes(src, c.StartByte, c.EndByte))
		}
	}
	return ""
}

// isPackageKind reports whether a node kind denotes a package/module clause.
func isPackageKind(kind string) bool {
	return strings.Contains(kind, "package_clause") || kind == "package" || strings.Contains(kind, "module")
}

// packageNameFromNode reads the package/module identifier text from a package
// clause node's identifier child.
func packageNameFromNode(n *bage.Node, src []byte) string {
	for _, c := range n.Children {
		if strings.Contains(c.Kind, "identifier") {
			return strings.TrimSpace(sliceBytes(src, c.StartByte, c.EndByte))
		}
	}
	return ""
}

// onlyWhitespaceNoBlankLine reports whether src[a:b] contains only whitespace
// and at most a single line break (no blank line, i.e. fewer than two
// newlines). It is the byte-adjacency test that keeps a comment run attached to
// the declaration it immediately precedes (a blank line detaches it).
func onlyWhitespaceNoBlankLine(src []byte, a, b int) bool {
	if a < 0 || b > len(src) || a > b {
		return false
	}
	newlines := 0
	for i := a; i < b; i++ {
		ch := src[i]
		if ch == '\n' {
			newlines++
			if newlines >= 2 {
				return false
			}
			continue
		}
		if ch != ' ' && ch != '\t' && ch != '\r' {
			return false
		}
	}
	return true
}

// lineOfByte returns the 0-based line number of byte offset pos within src.
func lineOfByte(src []byte, pos int) int {
	if pos > len(src) {
		pos = len(src)
	}
	line := 0
	for i := 0; i < pos; i++ {
		if src[i] == '\n' {
			line++
		}
	}
	return line
}

// byteOfLineStart returns the byte offset at which the given 0-based line begins
// in src. If the line is beyond EOF, returns len(src).
func byteOfLineStart(src []byte, line int) int {
	if line <= 0 {
		return 0
	}
	cur := 0
	for i := 0; i < len(src); i++ {
		if src[i] == '\n' {
			cur++
			if cur == line {
				return i + 1
			}
		}
	}
	return len(src)
}

// sliceBytes safely extracts src[start:end] as a string, clamping to bounds.
func sliceBytes(src []byte, start, end int) string {
	if start < 0 {
		start = 0
	}
	if end > len(src) {
		end = len(src)
	}
	if start >= end {
		return ""
	}
	return string(src[start:end])
}

// unquote strips matching surrounding quotes (" ' `) from an import path token.
func unquote(s string) string {
	s = strings.TrimSpace(s)
	if len(s) >= 2 {
		first, last := s[0], s[len(s)-1]
		if (first == '"' || first == '\'' || first == '`') && first == last {
			return s[1 : len(s)-1]
		}
	}
	return s
}

// symbolToDecl converts a bage.Symbol to a ports.Decl.
// bage.Symbol carries only flat spans (StartByte, EndByte, StartLine, EndLine)
// with no per-endpoint columns. StartLine and EndLine are 1-based;
// ports.Position.Line is 0-based, so we subtract 1 and clamp to avoid negatives
// from malformed input. Column is set to 0 for both endpoints because bage.Outline
// does not expose per-endpoint column information. NameRange and BodyRange both
// use the full symbol span; no name-only sub-span is available from bage.Outline.
// Name handles empty strings from bage deterministically (preserves empty string).
func symbolToDecl(sym bage.Symbol) ports.Decl {
	// Convert 1-based lines to 0-based, clamping to avoid negatives.
	startLine := sym.StartLine - 1
	if startLine < 0 {
		startLine = 0
	}
	endLine := sym.EndLine - 1
	if endLine < 0 {
		endLine = 0
	}

	// bage.Outline does not expose per-endpoint columns.
	// Set Column to 0 for both Start and End.
	symbolRange := ports.Range{
		Start: ports.Position{Line: startLine, Column: 0},
		End:   ports.Position{Line: endLine, Column: 0},
	}

	return ports.Decl{
		Name:      sym.Name,
		Kind:      sym.Kind,
		NameRange: symbolRange,
		BodyRange: symbolRange,
	}
}

// pathToFileURI converts a filesystem path to an RFC 3986 file:// URI.
// It uses a URL struct to properly construct the file:// scheme and encodes
// only path-unsafe characters while preserving the directory slashes.
func pathToFileURI(path string) string {
	u := &url.URL{
		Scheme: "file",
		Path:   path,
	}
	return u.String()
}

// Compile-time assertion that Parser implements ports.ParserPort.
var _ ports.ParserPort = (*Parser)(nil)
