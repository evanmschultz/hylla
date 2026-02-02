// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"regexp"
	"strconv"
	"strings"
)

// guardrails enforces safety limits for ad-hoc DQL queries.
type guardrails struct {
	maxNodes        int // maxNodes caps result sizes.
	maxRecurseDepth int // maxRecurseDepth caps @recurse depth.
}

// newGuardrails returns the default guardrail configuration.
func newGuardrails() guardrails {
	return guardrails{
		maxNodes:        50,
		maxRecurseDepth: 6,
	}
}

// Validate ensures a DQL query satisfies the MCP guardrails.
func (g guardrails) Validate(query string, vars map[string]string) error {
	cleaned := strings.TrimSpace(stripDQLComments(query))
	if cleaned == "" {
		return fmt.Errorf("dql query is empty")
	}
	if containsExpandAll(cleaned) {
		return fmt.Errorf("expand(_all_) is helper-only and not allowed in ad-hoc queries")
	}
	if err := g.ensureRootLimits(cleaned, vars); err != nil {
		return err
	}
	if err := g.ensureRecurseDepth(cleaned); err != nil {
		return err
	}
	return nil
}

// ensureRootLimits validates root-level first/limit clauses and value caps.
func (g guardrails) ensureRootLimits(query string, vars map[string]string) error {
	rootArgs := rootFuncArgs(query)
	if len(rootArgs) == 0 {
		return g.ensureAnyLimit(query, vars)
	}
	for _, args := range rootArgs {
		limits := limitMatches(args)
		if len(limits) == 0 {
			return fmt.Errorf("root query missing first/limit guardrail")
		}
		if err := g.validateLimits(limits, vars); err != nil {
			return err
		}
	}
	return nil
}

// ensureAnyLimit validates at least one limit when root parsing fails.
func (g guardrails) ensureAnyLimit(query string, vars map[string]string) error {
	limits := limitMatches(query)
	if len(limits) == 0 {
		return fmt.Errorf("query missing first/limit guardrail")
	}
	return g.validateLimits(limits, vars)
}

// validateLimits parses and bounds-checks first/limit clauses.
func (g guardrails) validateLimits(limits []string, vars map[string]string) error {
	for _, value := range limits {
		limit, err := parseLimitValue(value, vars)
		if err != nil {
			return err
		}
		if limit <= 0 {
			return fmt.Errorf("limit value must be positive")
		}
		if limit > g.maxNodes {
			return fmt.Errorf("limit %d exceeds hard cap %d", limit, g.maxNodes)
		}
	}
	return nil
}

// ensureRecurseDepth validates @recurse depth clauses and caps.
func (g guardrails) ensureRecurseDepth(query string) error {
	lower := strings.ToLower(query)
	cursor := 0
	for {
		idx := strings.Index(lower[cursor:], "@recurse")
		if idx < 0 {
			return nil
		}
		idx += cursor + len("@recurse")
		for idx < len(lower) && lower[idx] == ' ' {
			idx++
		}
		if idx >= len(lower) || lower[idx] != '(' {
			return fmt.Errorf("@recurse requires an explicit depth constraint")
		}
		args, end, ok := readParenArgs(lower, idx)
		if !ok {
			return fmt.Errorf("invalid @recurse clause")
		}
		depth, ok := parseDepthArg(args)
		if !ok {
			return fmt.Errorf("@recurse requires depth: <n> (max %d)", g.maxRecurseDepth)
		}
		if depth > g.maxRecurseDepth {
			return fmt.Errorf("@recurse depth %d exceeds max %d", depth, g.maxRecurseDepth)
		}
		cursor = end
	}
}

// parseDepthArg extracts the depth argument from a recurse argument list.
func parseDepthArg(args string) (int, bool) {
	re := regexp.MustCompile(`depth\s*:\s*(\d+)`)
	match := re.FindStringSubmatch(args)
	if len(match) != 2 {
		return 0, false
	}
	value, err := strconv.Atoi(match[1])
	if err != nil {
		return 0, false
	}
	return value, true
}

// limitMatches returns raw limit values from first/limit clauses.
func limitMatches(query string) []string {
	re := regexp.MustCompile(`(?i)\b(?:first|limit)\s*:\s*([$A-Za-z0-9_]+)`)
	matches := re.FindAllStringSubmatch(query, -1)
	values := make([]string, 0, len(matches))
	for _, match := range matches {
		if len(match) >= 2 {
			values = append(values, match[1])
		}
	}
	return values
}

// parseLimitValue resolves a literal or variable-backed limit value.
func parseLimitValue(raw string, vars map[string]string) (int, error) {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return 0, fmt.Errorf("limit value is empty")
	}
	if strings.HasPrefix(raw, "$") {
		if vars == nil {
			return 0, fmt.Errorf("limit variable %s is not provided", raw)
		}
		if value, ok := vars[raw]; ok {
			return strconv.Atoi(value)
		}
		key := strings.TrimPrefix(raw, "$")
		if value, ok := vars[key]; ok {
			return strconv.Atoi(value)
		}
		return 0, fmt.Errorf("limit variable %s is not provided", raw)
	}
	return strconv.Atoi(raw)
}

// containsExpandAll reports whether expand(_all_) appears in the query.
func containsExpandAll(query string) bool {
	return strings.Contains(strings.ToLower(query), "expand(_all_)")
}

// stripDQLComments removes DQL line comments for parsing.
func stripDQLComments(query string) string {
	lines := strings.Split(query, "\n")
	for i, line := range lines {
		if idx := strings.Index(line, "#"); idx >= 0 {
			line = line[:idx]
		}
		if idx := strings.Index(line, "//"); idx >= 0 {
			line = line[:idx]
		}
		lines[i] = line
	}
	return strings.Join(lines, "\n")
}

// rootFuncArgs returns argument lists for root query blocks with func: clauses.
func rootFuncArgs(query string) []string {
	cleaned := stripDQLComments(query)
	var args []string
	depth := 0
	inString := false
	escapeNext := false
	for i := 0; i < len(cleaned); i++ {
		ch := cleaned[i]
		if escapeNext {
			escapeNext = false
			continue
		}
		if ch == '\\' && inString {
			escapeNext = true
			continue
		}
		if ch == '"' {
			inString = !inString
			continue
		}
		if inString {
			continue
		}
		switch ch {
		case '{':
			depth++
			continue
		case '}':
			if depth > 0 {
				depth--
			}
			continue
		}
		if depth != 1 {
			continue
		}
		if !isIdentStart(ch) {
			continue
		}
		for i+1 < len(cleaned) && isIdentChar(cleaned[i+1]) {
			i++
		}
		j := i + 1
		for j < len(cleaned) && cleaned[j] == ' ' {
			j++
		}
		if j >= len(cleaned) || cleaned[j] != '(' {
			continue
		}
		argString, end, ok := readParenArgs(cleaned, j)
		if !ok {
			continue
		}
		if strings.Contains(argString, "func:") {
			args = append(args, argString)
		}
		i = end - 1
	}
	return args
}

// readParenArgs returns the contents of a parenthesized argument list.
func readParenArgs(input string, start int) (string, int, bool) {
	if start < 0 || start >= len(input) || input[start] != '(' {
		return "", start, false
	}
	depth := 0
	inString := false
	escapeNext := false
	for i := start; i < len(input); i++ {
		ch := input[i]
		if escapeNext {
			escapeNext = false
			continue
		}
		if ch == '\\' && inString {
			escapeNext = true
			continue
		}
		if ch == '"' {
			inString = !inString
			continue
		}
		if inString {
			continue
		}
		if ch == '(' {
			depth++
			continue
		}
		if ch == ')' {
			depth--
			if depth == 0 {
				return input[start+1 : i], i + 1, true
			}
		}
	}
	return "", start, false
}

// isIdentStart reports whether a byte can start an identifier.
func isIdentStart(ch byte) bool {
	return (ch >= 'a' && ch <= 'z') || (ch >= 'A' && ch <= 'Z') || ch == '_' || ch == '$'
}

// isIdentChar reports whether a byte can appear in an identifier.
func isIdentChar(ch byte) bool {
	return isIdentStart(ch) || (ch >= '0' && ch <= '9')
}
