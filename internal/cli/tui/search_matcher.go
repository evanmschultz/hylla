// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"strings"

	"github.com/charmbracelet/huh"
)

// fzfLikeQueryMatch reports whether one candidate matches a multi-token fzf-like query.
func fzfLikeQueryMatch(candidate string, query string) bool {
	candidate = strings.ToLower(strings.TrimSpace(candidate))
	query = strings.ToLower(strings.TrimSpace(query))
	if query == "" {
		return true
	}
	for _, token := range fzfLikeQueryTokens(query) {
		if !fzfLikeTokenMatch(candidate, token) {
			return false
		}
	}
	return true
}

// fzfLikeQueryTokens normalizes query tokens, including standalone operator tokens.
func fzfLikeQueryTokens(query string) []string {
	parts := strings.Fields(strings.TrimSpace(query))
	if len(parts) == 0 {
		return nil
	}
	tokens := make([]string, 0, len(parts))
	for index := 0; index < len(parts); index++ {
		token := strings.TrimSpace(parts[index])
		switch token {
		case "'", "^", "$":
			if index+1 < len(parts) {
				index++
				token = token + strings.TrimSpace(parts[index])
			}
		}
		tokens = append(tokens, token)
	}
	return tokens
}

// fzfLikeTokenMatch reports whether one candidate matches one fzf-like token.
func fzfLikeTokenMatch(candidate string, token string) bool {
	token = strings.ToLower(strings.TrimSpace(token))
	if token == "" {
		return true
	}
	exact := false
	if strings.HasPrefix(token, "'") {
		exact = true
		token = strings.TrimSpace(strings.TrimPrefix(token, "'"))
	}
	prefix := false
	suffix := false
	if strings.HasPrefix(token, "^") {
		prefix = true
		token = strings.TrimPrefix(token, "^")
	}
	if strings.HasPrefix(token, "$") {
		suffix = true
		token = strings.TrimPrefix(token, "$")
	}
	if strings.HasSuffix(token, "$") {
		suffix = true
		token = strings.TrimSuffix(token, "$")
	}
	token = strings.TrimSpace(token)
	if token == "" {
		return true
	}
	switch {
	case prefix && suffix:
		return candidate == token
	case prefix:
		return strings.HasPrefix(candidate, token)
	case suffix:
		return strings.HasSuffix(candidate, token)
	case exact:
		return strings.Contains(candidate, token)
	default:
		return fuzzySubsequenceTokenMatch(candidate, token)
	}
}

// fuzzySubsequenceTokenMatch reports whether token runes appear in-order within candidate.
func fuzzySubsequenceTokenMatch(candidate string, token string) bool {
	if token == "" {
		return true
	}
	tokenRunes := []rune(token)
	matched := 0
	for _, r := range candidate {
		if r == tokenRunes[matched] {
			matched++
			if matched == len(tokenRunes) {
				return true
			}
		}
	}
	return false
}

// filterSelectOptionsWithFZFQuery filters picker options with fzf-like query syntax.
func filterSelectOptionsWithFZFQuery(
	options []huh.Option[string],
	query string,
	selectedValue string,
	alwaysKeepValues map[string]struct{},
) []huh.Option[string] {
	filtered := make([]huh.Option[string], 0, len(options))
	selectedValue = strings.TrimSpace(selectedValue)
	query = strings.TrimSpace(query)
	if query == "" {
		return append(filtered, options...)
	}
	for _, option := range options {
		value := strings.TrimSpace(option.Value)
		if value == selectedValue {
			filtered = append(filtered, option)
			continue
		}
		if _, keep := alwaysKeepValues[value]; keep {
			filtered = append(filtered, option)
			continue
		}
		if fzfLikeQueryMatch(option.Key, query) {
			filtered = append(filtered, option)
		}
	}
	if len(filtered) == 0 {
		return append(filtered, options...)
	}
	return filtered
}

// stringSet constructs a compact set from one or more string values.
func stringSet(values ...string) map[string]struct{} {
	set := make(map[string]struct{}, len(values))
	for _, value := range values {
		set[strings.TrimSpace(value)] = struct{}{}
	}
	return set
}
