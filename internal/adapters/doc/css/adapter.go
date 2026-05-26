// Package cssadapter implements a CSS doc-format adapter. The package name is
// cssadapter rather than css to avoid shadowing the "github.com/tdewolff/parse/v2/css"
// parser import within the same file — the same convention used by
// internal/adapters/doc/html (package htmladapter).
//
// The adapter uses github.com/tdewolff/parse/v2/css to parse CSS and extract
// structure and reference candidates. Callers supply an ArtifactRef via New so
// the adapter can populate NodeCore.ArtifactRef on every emitted node, satisfying
// the ports.DocParseResult.Validate invariant.
//
// Authoritative source: DROP_12 droplet_12_4 AC spec. Supporting refs:
// SPEC §4.2.1 doc.* node family, §2.10 NodeCore.Validate, §1.1.5 hexagonal
// boundary.
package cssadapter

import (
	"errors"
	"fmt"
	"io"
	"strings"

	"github.com/tdewolff/parse/v2"
	"github.com/tdewolff/parse/v2/css"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Adapter parses CSS byte slices into ports.DocParseResult values. It is
// safe for concurrent use once constructed — Parse has no mutable state.
//
// Each Parse call emits one doc.document root node plus doc.section nodes
// for top-level qualified rules (selectors) and at-rules (@import, @media,
// @supports, etc.). Reference candidates are emitted for @import URLs,
// url(...) function calls, and CSS selectors (#id, .class, [data-*]).
type Adapter struct {
	artifactRef core.ArtifactRef
}

// New constructs an Adapter bound to artifactRef. The ArtifactRef is embedded
// in every NodeCore emitted by Parse so that ports.DocParseResult.Validate
// passes the ArtifactRef.ArtifactID non-empty invariant per SPEC §2.10.
func New(artifactRef core.ArtifactRef) *Adapter {
	return &Adapter{artifactRef: artifactRef}
}

// Parse parses src as CSS and returns a DocParseResult carrying the extracted
// graph nodes and unresolved reference candidates.
//
// Parse expects well-formed CSS. The parser is strict: parse errors are
// surfaced as wrapped errors to the caller. Unlike the HTML adapter's tolerant
// parser, CSS parsing failures are explicit.
//
// path is used as the file URI in DocNodeExt.URI for every emitted node. It
// is also embedded as the doc.document node's ID. The result is validated via
// DocParseResult.Validate before return, so callers receive either a
// verified result or an explicit error.
func (a *Adapter) Parse(path string, src []byte) (ports.DocParseResult, error) {
	if path == "" {
		return ports.DocParseResult{}, fmt.Errorf("cssadapter: Parse: path must be non-empty")
	}

	input := parse.NewInputBytes(src)
	parser := css.NewParser(input, false) // false = not inline CSS

	b := &builder{
		artifactRef: a.artifactRef,
		path:        path,
		uri:         "file://" + path,
	}

	// Emit the document root node.
	b.emitDocumentNode()

	// Parse the CSS structure.
	if err := b.walkCSS(parser); err != nil {
		return ports.DocParseResult{}, fmt.Errorf("cssadapter: Parse: %w", err)
	}

	result := ports.DocParseResult{
		Nodes:      b.nodes,
		Candidates: b.candidates,
	}
	if err := result.Validate(); err != nil {
		return ports.DocParseResult{}, fmt.Errorf("cssadapter: Parse: result validation failed: %w", err)
	}
	return result, nil
}

// builder accumulates nodes and candidates during CSS parsing. It is not
// exported and has no concurrency guarantees — one builder per Parse call.
type builder struct {
	artifactRef core.ArtifactRef
	path        string
	uri         string
	nodes       []ports.Node
	candidates  []ports.DocReferenceCandidate

	// docNodeID is the ID of the root doc.document node.
	docNodeID string
	// nodeCounter assigns stable sequential IDs to emitted nodes.
	nodeCounter int
}

// emitDocumentNode adds the top-level doc.document node to b.nodes.
func (b *builder) emitDocumentNode() {
	b.docNodeID = "doc:document:" + b.path
	b.nodes = append(b.nodes, b.makeNode(b.docNodeID, "doc.document", "", 0))
}

// walkCSS iterates through the CSS parse tree, emitting doc.section nodes for
// qualified rules and at-rules, and collecting reference candidates.
func (b *builder) walkCSS(parser *css.Parser) error {
	var lastSectionID string // Track the last emitted section for candidate attribution.

	for {
		gt, _, data := parser.Next()

		switch gt {
		case css.ErrorGrammar:
			// ErrorGrammar signals end of input or a parse error.
			if err := parser.Err(); err != nil {
				if errors.Is(err, io.EOF) {
					return nil // Normal termination.
				}
				return err
			}
			return nil

		case css.AtRuleGrammar:
			// Top-level at-rule (e.g. @charset, @import).
			atName := b.atRuleName(data)
			if atName == "" {
				continue
			}

			preludeTokens := parser.Values()

			// Emit a doc.section node for the at-rule.
			sectionID := b.nextID("section-atrule-" + atName)
			b.nodes = append(b.nodes, b.makeNode(sectionID, "doc.section", "@"+atName, 0))
			lastSectionID = sectionID

			// Extract reference candidates from the at-rule.
			b.extractAtRuleCandidates(sectionID, atName, preludeTokens)

		case css.BeginAtRuleGrammar:
			// Nested at-rule begins (e.g. @media, @supports with blocks).
			atName := b.atRuleName(data)
			if atName == "" {
				continue
			}

			preludeTokens := parser.Values()

			// Emit a doc.section node for the nested at-rule.
			sectionID := b.nextID("section-atrule-" + atName)
			b.nodes = append(b.nodes, b.makeNode(sectionID, "doc.section", "@"+atName, 0))
			lastSectionID = sectionID

			// Extract reference candidates from the at-rule.
			b.extractAtRuleCandidates(sectionID, atName, preludeTokens)

		case css.EndAtRuleGrammar:
			// At-rule block ends.

		case css.QualifiedRuleGrammar:
			// Qualified rule signals a selector block follows. The selector prelude
			// is available via Values() on the next BeginRulesetGrammar. For now,
			// we'll defer processing until BeginRulesetGrammar.

		case css.BeginRulesetGrammar:
			// Ruleset block begins. Values() gives the selector tokens.
			preludeTokens := parser.Values()
			if len(preludeTokens) == 0 {
				continue
			}

			selectorText := b.tokensToString(preludeTokens)
			if selectorText == "" {
				continue
			}

			// Emit a doc.section node for this selector.
			sectionID := b.nextID("section")
			b.nodes = append(b.nodes, b.makeNode(sectionID, "doc.section", selectorText, 0))
			lastSectionID = sectionID

			// Extract reference candidates from the selector.
			b.extractSelectorCandidates(sectionID, preludeTokens)

		case css.EndRulesetGrammar:
			// Ruleset block ends.

		case css.DeclarationGrammar:
			// Declaration within a ruleset. Values() gives the declaration values.
			declTokens := parser.Values()
			sourceID := lastSectionID
			if sourceID == "" {
				sourceID = b.docNodeID
			}
			b.extractURLsFromDeclaration(sourceID, declTokens)

		case css.CustomPropertyGrammar, css.TokenGrammar, css.CommentGrammar:
			// Token, comment, or custom property. No action needed.
		}
	}
}

// tokensToString converts a slice of CSS tokens to their string representation.
func (b *builder) tokensToString(tokens []css.Token) string {
	var sb strings.Builder
	for i, tok := range tokens {
		if i > 0 {
			sb.WriteString(" ")
		}
		sb.Write(tok.Data)
	}
	return strings.TrimSpace(sb.String())
}

// atRuleName extracts the at-rule keyword (e.g. "import" from "@import").
func (b *builder) atRuleName(data []byte) string {
	// data contains the @-keyword, e.g. "@import" or "@media".
	// Extract the name without the "@".
	s := string(data)
	if name, ok := strings.CutPrefix(s, "@"); ok {
		return strings.ToLower(name)
	}
	return ""
}

// extractSelectorCandidates emits DocRefSelector candidates for selectors
// that contain #id, .class, or [data-*] patterns. This function walks the
// selector tokens (not a reconstructed string) to preserve escaped identifiers
// (e.g., ".md\:flex" in Tailwind selectors).
func (b *builder) extractSelectorCandidates(sourceNodeID string, tokens []css.Token) {
	// Walk tokens by type. The lexer keeps escape sequences inside token Data,
	// so this preserves them in the emitted SelectorText.

	for i := 0; i < len(tokens); i++ {
		tok := tokens[i]

		switch {
		case tok.TokenType == css.HashToken:
			// "#id" — HashToken includes the leading '#' and any escapes.
			sel := string(tok.Data)
			b.candidates = append(b.candidates, ports.DocReferenceCandidate{
				Kind:         ports.DocRefSelector,
				SourceNodeID: sourceNodeID,
				SelectorText: sel,
				TargetHint:   sel,
			})

		case tok.TokenType == css.DelimToken && string(tok.Data) == ".":
			// ".class" — DelimToken('.'), next token is IdentToken with class name.
			if i+1 < len(tokens) && tokens[i+1].TokenType == css.IdentToken {
				classData := tokens[i+1].Data
				sel := "." + string(classData)
				b.candidates = append(b.candidates, ports.DocReferenceCandidate{
					Kind:         ports.DocRefSelector,
					SourceNodeID: sourceNodeID,
					SelectorText: sel,
					TargetHint:   sel,
				})
				i++ // consume the IdentToken
			}

		case tok.TokenType == css.LeftBracketToken:
			// "[attr=val]" — accumulate token Data through matching RightBracketToken.
			var sb strings.Builder
			sb.WriteByte('[')
			j := i + 1
			for j < len(tokens) && tokens[j].TokenType != css.RightBracketToken {
				sb.Write(tokens[j].Data)
				j++
			}
			sb.WriteByte(']')
			if j < len(tokens) {
				i = j // consume through ']'
			}
			sel := sb.String()
			b.candidates = append(b.candidates, ports.DocReferenceCandidate{
				Kind:         ports.DocRefSelector,
				SourceNodeID: sourceNodeID,
				SelectorText: sel,
				TargetHint:   sel,
			})
		}
	}
}

// extractAtRuleCandidates emits DocRefImportURL candidates for @import rules
// and url(...) references.
func (b *builder) extractAtRuleCandidates(sourceNodeID, atName string, tokens []css.Token) {
	// Special handling for @import: extract url(...) or string reference.
	if atName == "import" {
		for _, tok := range tokens {
			// Check for URLToken (url(...)).
			if tok.TokenType == css.URLToken {
				rawToken := string(tok.Data)
				cleanPath := cleanImportPath(rawToken)
				b.candidates = append(b.candidates, ports.DocReferenceCandidate{
					Kind:         ports.DocRefImportURL,
					SourceNodeID: sourceNodeID,
					ImportPath:   cleanPath,
					TargetHint:   rawToken,
				})
				continue
			}

			// Check for StringToken (e.g. @import "style.css").
			if tok.TokenType == css.StringToken {
				rawToken := string(tok.Data)
				cleanPath := cleanImportPath(rawToken)
				b.candidates = append(b.candidates, ports.DocReferenceCandidate{
					Kind:         ports.DocRefImportURL,
					SourceNodeID: sourceNodeID,
					ImportPath:   cleanPath,
					TargetHint:   rawToken,
				})
			}
		}
		return
	}

	// General url(...) extraction in any at-rule or rule.
	for _, tok := range tokens {
		if tok.TokenType == css.URLToken {
			rawToken := string(tok.Data)
			cleanPath := cleanImportPath(rawToken)
			b.candidates = append(b.candidates, ports.DocReferenceCandidate{
				Kind:         ports.DocRefImportURL,
				SourceNodeID: sourceNodeID,
				ImportPath:   cleanPath,
				TargetHint:   rawToken,
			})
		}
	}
}

// extractURLsFromDeclaration extracts url(...) references from CSS declaration tokens.
func (b *builder) extractURLsFromDeclaration(sourceNodeID string, tokens []css.Token) {
	for _, tok := range tokens {
		if tok.TokenType == css.URLToken {
			rawToken := string(tok.Data)
			cleanPath := cleanImportPath(rawToken)
			b.candidates = append(b.candidates, ports.DocReferenceCandidate{
				Kind:         ports.DocRefImportURL,
				SourceNodeID: sourceNodeID,
				ImportPath:   cleanPath,
				TargetHint:   rawToken,
			})
		}
	}
}

// cleanImportPath strips the url(...) wrapper and surrounding quotes from a token
// string and returns the cleaned import path. It returns an empty string when
// cleanup yields no payload (e.g. an empty url()); callers retain the raw token as
// TargetHint so the emitted candidate still carries a non-empty evidence axis.
func cleanImportPath(rawToken string) string {
	raw := strings.TrimSpace(rawToken)

	// Strip url(...) wrapper if present.
	if strings.HasPrefix(raw, "url(") && strings.HasSuffix(raw, ")") {
		raw = strings.TrimSpace(raw[4 : len(raw)-1])
	}

	// Strip surrounding quotes (' or ").
	if len(raw) >= 2 {
		if (raw[0] == '\'' && raw[len(raw)-1] == '\'') ||
			(raw[0] == '"' && raw[len(raw)-1] == '"') {
			raw = raw[1 : len(raw)-1]
		}
	}

	if raw == "" {
		// Return empty string when cleanup yields no payload.
		return ""
	}
	return raw
}

// makeNode constructs a ports.Node for a doc.* kind.
func (b *builder) makeNode(id, kind, content string, headingLevel int) ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID:          id,
			ArtifactRef: b.artifactRef,
			Kind:        kind,
			Content:     content,
		},
		DocExt: &ports.DocNodeExt{
			URI:          b.uri,
			HeadingLevel: headingLevel,
		},
	}
}

// nextID returns the next sequentially-unique node ID with a given prefix.
func (b *builder) nextID(prefix string) string {
	b.nodeCounter++
	return fmt.Sprintf("doc:%s:%s:%d", prefix, b.path, b.nodeCounter)
}
