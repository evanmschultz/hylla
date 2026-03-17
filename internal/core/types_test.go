// Package core provides tests for shared identity and taxonomy helpers.
package core

import "testing"

// TestSourceRef_String verifies source ref formatting across empty and branch-scoped inputs.
func TestSourceRef_String(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name string
		ref  SourceRef
		want string
	}{
		{name: "empty", ref: SourceRef{}, want: ""},
		{name: "source only", ref: SourceRef{SourceID: "github.com/example/project"}, want: "github.com/example/project"},
		{name: "source branch", ref: SourceRef{SourceID: "github.com/example/project", Branch: "main"}, want: "github.com/example/project@main"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			if got := tt.ref.String(); got != tt.want {
				t.Fatalf("SourceRef.String() = %q, want %q", got, tt.want)
			}
		})
	}
}

// TestArtifactRef_String verifies artifact ref formatting across empty and branch-scoped inputs.
func TestArtifactRef_String(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name string
		ref  ArtifactRef
		want string
	}{
		{name: "empty", ref: ArtifactRef{}, want: ""},
		{name: "artifact only", ref: ArtifactRef{ArtifactID: "github.com/example/project/mod"}, want: "github.com/example/project/mod"},
		{name: "artifact branch", ref: ArtifactRef{ArtifactID: "github.com/example/project/mod", Branch: "release"}, want: "github.com/example/project/mod@release"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			if got := tt.ref.String(); got != tt.want {
				t.Fatalf("ArtifactRef.String() = %q, want %q", got, tt.want)
			}
		})
	}
}

// TestBlockKind_CodeUnitKind verifies block kinds map onto the normalized code-unit taxonomy.
func TestBlockKind_CodeUnitKind(t *testing.T) {
	t.Parallel()

	tests := []struct {
		kind BlockKind
		want CodeUnitKind
	}{
		{kind: BlockKindFunc, want: CodeUnitKindFunction},
		{kind: BlockKindMethod, want: CodeUnitKindMethod},
		{kind: BlockKindStruct, want: CodeUnitKindStruct},
		{kind: BlockKindInterface, want: CodeUnitKindInterface},
		{kind: BlockKindConst, want: CodeUnitKindConstant},
		{kind: BlockKindVar, want: CodeUnitKindVariable},
		{kind: BlockKindTypeAlias, want: CodeUnitKindTypeAlias},
		{kind: BlockKindGenericFunc, want: CodeUnitKindGenericFunction},
		{kind: BlockKindGenericType, want: CodeUnitKindGenericType},
		{kind: BlockKindInit, want: CodeUnitKindInitializer},
		{kind: BlockKind("unknown"), want: CodeUnitKindFile},
	}
	for _, tt := range tests {
		if got := tt.kind.CodeUnitKind(); got != tt.want {
			t.Fatalf("BlockKind(%q).CodeUnitKind() = %q, want %q", tt.kind, got, tt.want)
		}
	}
}

// TestTUIConfig_DefaultBoolHelpers verifies the nil-pointer defaults and explicit overrides.
func TestTUIConfig_DefaultBoolHelpers(t *testing.T) {
	t.Parallel()

	config := TUIConfig{}
	if !config.HomeOnStartup() {
		t.Fatalf("expected home modal to default true")
	}
	if !config.PrereqSetupOnStartup() {
		t.Fatalf("expected prereq setup to default true")
	}
	if !config.PlannerProgressVisible() {
		t.Fatalf("expected planner progress to default true")
	}
	if !config.AutoPortConfirmation() {
		t.Fatalf("expected auto port confirmation to default true")
	}

	falseValue := false
	config = TUIConfig{
		ShowHomeOnStartup:        &falseValue,
		ShowPrereqSetupOnStartup: &falseValue,
		ShowPlannerProgress:      &falseValue,
		ConfirmAutoPorts:         &falseValue,
	}
	if config.HomeOnStartup() {
		t.Fatalf("expected home modal override false")
	}
	if config.PrereqSetupOnStartup() {
		t.Fatalf("expected prereq setup override false")
	}
	if config.PlannerProgressVisible() {
		t.Fatalf("expected planner progress override false")
	}
	if config.AutoPortConfirmation() {
		t.Fatalf("expected auto port confirmation override false")
	}
}
