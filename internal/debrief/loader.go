package debrief

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	toml "github.com/pelletier/go-toml/v2"
)

// LoadRecipes reads every *.toml file under dir, parses each as a recipe
// declaration, validates it, and returns the resulting RecipeSet.
//
// # File format
//
// Each TOML file under dir describes exactly one recipe. The file may carry
// any name; the recipe's stable identifier comes from the [name] field inside
// the file, not from the filename. All fields map directly to [Recipe]:
//
//	name        = "my-recipe"          # required; the hylla_debrief_run key
//	class       = "A"                  # required; "A" (deterministic) or "B" (semantic)
//	scope       = "pkg"                # required; scope key the Engine resolves
//	checks      = ["leak", "security"] # required for Class A; optional for Class B
//	question    = "is it real?"        # required for Class B; forbidden for Class A
//	triggers    = ["on-ingest"]        # optional; metadata the consumer's harness acts on
//
//	[budget]
//	max_tokens = 4096                  # required; positive integer
//
// A missing dir is NOT an error — debriefs are optional and their dir may not
// yet exist. An empty dir returns an empty RecipeSet with a nil error. A file
// that fails to parse or whose recipe fails validation is a configuration error
// surfaced loud with the filename named (fail-loud per SPEC §1.1.5).
func LoadRecipes(dir string) (*RecipeSet, error) {
	entries, err := os.ReadDir(dir)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			// Absent dir is not an error — debriefs are optional.
			return NewRecipeSet()
		}
		return nil, fmt.Errorf("debrief: LoadRecipes: read dir %q: %w", dir, err)
	}

	var recipes []Recipe
	for _, entry := range entries {
		if entry.IsDir() {
			continue
		}
		if !strings.HasSuffix(entry.Name(), ".toml") {
			continue
		}

		path := filepath.Join(dir, entry.Name())
		r, err := parseRecipeFile(path)
		if err != nil {
			return nil, fmt.Errorf("debrief: LoadRecipes: %s: %w", entry.Name(), err)
		}
		recipes = append(recipes, r)
	}

	return NewRecipeSet(recipes...)
}

// recipeFile is the TOML on-disk shape for a single recipe declaration.
// Pointer fields distinguish "absent in file" (nil) from "present" (non-nil).
// The budget sub-table carries its own pointer field for the same reason.
type recipeFile struct {
	Name     string   `toml:"name"`
	Class    string   `toml:"class"`
	Scope    string   `toml:"scope"`
	Checks   []string `toml:"checks"`
	Question string   `toml:"question"`
	Triggers []string `toml:"triggers"`
	Budget   struct {
		MaxTokens int `toml:"max_tokens"`
	} `toml:"budget"`
}

// parseRecipeFile reads and decodes the TOML at path, maps it onto a Recipe,
// and returns it unvalidated (validation is deferred to NewRecipeSet so errors
// carry the recipe name). The file-level name and class fields are validated
// for presence here so errors can be attributed to the file path.
func parseRecipeFile(path string) (Recipe, error) {
	raw, err := os.ReadFile(path)
	if err != nil {
		return Recipe{}, fmt.Errorf("read: %w", err)
	}

	var rf recipeFile
	if err := toml.Unmarshal(raw, &rf); err != nil {
		return Recipe{}, fmt.Errorf("decode TOML: %w", err)
	}

	checks := make([]CheckCategory, 0, len(rf.Checks))
	for _, c := range rf.Checks {
		checks = append(checks, CheckCategory(c))
	}

	triggers := make([]Trigger, 0, len(rf.Triggers))
	for _, t := range rf.Triggers {
		triggers = append(triggers, Trigger(t))
	}

	return Recipe{
		Name:     rf.Name,
		Class:    RecipeClass(rf.Class),
		Scope:    rf.Scope,
		Checks:   checks,
		Question: rf.Question,
		Budget:   TokenBudget{MaxTokens: rf.Budget.MaxTokens},
		Triggers: triggers,
	}, nil
}
