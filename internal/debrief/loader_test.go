package debrief

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// TestLoadRecipes_MissingDir_ReturnsEmptySet asserts that a non-existent dir is
// not an error — debriefs are optional. The returned set is non-nil and empty.
func TestLoadRecipes_MissingDir_ReturnsEmptySet(t *testing.T) {
	dir := filepath.Join(t.TempDir(), "does-not-exist")

	set, err := LoadRecipes(dir)
	if err != nil {
		t.Fatalf("LoadRecipes(missing dir) = %v, want nil error", err)
	}
	if set == nil {
		t.Fatal("LoadRecipes(missing dir) returned nil set, want non-nil empty set")
	}
	if names := set.Names(); len(names) != 0 {
		t.Fatalf("LoadRecipes(missing dir) names = %v, want empty", names)
	}
}

// TestLoadRecipes_EmptyDir_ReturnsEmptySet asserts that an existing-but-empty
// dir returns a non-nil empty set with no error.
func TestLoadRecipes_EmptyDir_ReturnsEmptySet(t *testing.T) {
	dir := t.TempDir()

	set, err := LoadRecipes(dir)
	if err != nil {
		t.Fatalf("LoadRecipes(empty dir) = %v, want nil error", err)
	}
	if set == nil {
		t.Fatal("LoadRecipes(empty dir) returned nil set, want non-nil empty set")
	}
	if names := set.Names(); len(names) != 0 {
		t.Fatalf("LoadRecipes(empty dir) names = %v, want empty", names)
	}
}

// TestLoadRecipes_ValidClassA_Loads verifies a well-formed Class-A recipe TOML
// file is parsed, validated, and registered under its name.
func TestLoadRecipes_ValidClassA_Loads(t *testing.T) {
	dir := t.TempDir()
	body := `
name      = "leak-check"
class     = "A"
scope     = "pkg"
checks    = ["leak", "security"]
triggers  = ["on-ingest"]

[budget]
max_tokens = 2048
`
	writeFile(t, dir, "leak-check.toml", body)

	set, err := LoadRecipes(dir)
	if err != nil {
		t.Fatalf("LoadRecipes = %v, want nil error", err)
	}

	r, err := set.Get("leak-check")
	if err != nil {
		t.Fatalf("Get(leak-check) = %v, want nil", err)
	}
	if r.Class != RecipeClassDeterministic {
		t.Errorf("Class = %q, want A", r.Class)
	}
	if r.Scope != "pkg" {
		t.Errorf("Scope = %q, want pkg", r.Scope)
	}
	if len(r.Checks) != 2 {
		t.Errorf("Checks = %v, want 2 entries", r.Checks)
	}
	if r.Budget.MaxTokens != 2048 {
		t.Errorf("Budget.MaxTokens = %d, want 2048", r.Budget.MaxTokens)
	}
	if len(r.Triggers) != 1 || string(r.Triggers[0]) != "on-ingest" {
		t.Errorf("Triggers = %v, want [on-ingest]", r.Triggers)
	}
}

// TestLoadRecipes_ValidClassB_Loads verifies a well-formed Class-B (semantic)
// recipe is parsed and registered correctly. Class B requires a question and
// forbids checks.
func TestLoadRecipes_ValidClassB_Loads(t *testing.T) {
	dir := t.TempDir()
	body := `
name     = "exploit-triage"
class    = "B"
scope    = "suspect"
question = "is this a real exploit or a false positive?"

[budget]
max_tokens = 4096
`
	writeFile(t, dir, "exploit-triage.toml", body)

	set, err := LoadRecipes(dir)
	if err != nil {
		t.Fatalf("LoadRecipes = %v, want nil error", err)
	}

	r, err := set.Get("exploit-triage")
	if err != nil {
		t.Fatalf("Get(exploit-triage) = %v, want nil", err)
	}
	if r.Class != RecipeClassSemantic {
		t.Errorf("Class = %q, want B", r.Class)
	}
	if r.Question == "" {
		t.Error("Question must be non-empty for Class B")
	}
	if len(r.Checks) != 0 {
		t.Errorf("Checks = %v, want empty for Class B (no checks in file)", r.Checks)
	}
}

// TestLoadRecipes_MultipleFiles_LoadsAll verifies that all *.toml files in the
// dir are loaded and registered, non-TOML files are ignored.
func TestLoadRecipes_MultipleFiles_LoadsAll(t *testing.T) {
	dir := t.TempDir()

	classA := `
name   = "leaks"
class  = "A"
scope  = "pkg"
checks = ["leak"]
[budget]
max_tokens = 1000
`
	classB := `
name     = "triage"
class    = "B"
scope    = "suspect"
question = "exploit?"
[budget]
max_tokens = 2000
`
	writeFile(t, dir, "leaks.toml", classA)
	writeFile(t, dir, "triage.toml", classB)
	// Non-TOML file must be silently ignored.
	writeFile(t, dir, "README.md", "# debriefs")

	set, err := LoadRecipes(dir)
	if err != nil {
		t.Fatalf("LoadRecipes = %v, want nil error", err)
	}

	names := set.Names()
	if len(names) != 2 {
		t.Fatalf("Names = %v, want 2 recipes", names)
	}
}

// TestLoadRecipes_MalformedTOML_FailsLoud verifies that a file with invalid
// TOML syntax causes LoadRecipes to return a non-nil error naming the file.
func TestLoadRecipes_MalformedTOML_FailsLoud(t *testing.T) {
	dir := t.TempDir()
	writeFile(t, dir, "bad.toml", "this = = is not valid toml")

	_, err := LoadRecipes(dir)
	if err == nil {
		t.Fatal("LoadRecipes(malformed TOML) = nil error, want failure")
	}
	if !strings.Contains(err.Error(), "bad.toml") {
		t.Errorf("error %q does not name the file bad.toml", err.Error())
	}
}

// TestLoadRecipes_InvalidRecipe_FailsLoud verifies that a syntactically valid
// TOML file containing a logically invalid recipe (fails Recipe.Validate) is
// surfaced as an error. Uses a Class-A recipe with no checks, which is invalid.
func TestLoadRecipes_InvalidRecipe_FailsLoud(t *testing.T) {
	dir := t.TempDir()
	// Class A requires at least one check — omitting them fails Validate.
	body := `
name  = "bad-recipe"
class = "A"
scope = "pkg"
[budget]
max_tokens = 500
`
	writeFile(t, dir, "invalid.toml", body)

	_, err := LoadRecipes(dir)
	if err == nil {
		t.Fatal("LoadRecipes(invalid recipe) = nil error, want failure")
	}
}

// TestLoadRecipes_DuplicateName_FailsLoud verifies that two recipe files that
// both declare the same name are a configuration error surfaced at load time.
func TestLoadRecipes_DuplicateName_FailsLoud(t *testing.T) {
	dir := t.TempDir()
	body := `
name   = "same-name"
class  = "A"
scope  = "pkg"
checks = ["leak"]
[budget]
max_tokens = 500
`
	writeFile(t, dir, "a.toml", body)
	writeFile(t, dir, "b.toml", body) // same recipe name in a second file

	_, err := LoadRecipes(dir)
	if err == nil {
		t.Fatal("LoadRecipes(duplicate names) = nil error, want failure")
	}
}

// writeFile is a test helper that writes content to filename under dir, failing
// the test immediately on any write error.
func writeFile(t *testing.T, dir, filename, content string) {
	t.Helper()
	path := filepath.Join(dir, filename)
	if err := os.WriteFile(path, []byte(content), 0o600); err != nil {
		t.Fatalf("writeFile %s: %v", filename, err)
	}
}
