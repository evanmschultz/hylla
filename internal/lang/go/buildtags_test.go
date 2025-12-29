package golang

import "testing"

// TestBuildLabelsFromSource verifies build label extraction from file headers.
func TestBuildLabelsFromSource(t *testing.T) {
	source := []byte(`//go:build linux && amd64 && tag1
// +build linux,amd64

package main

func main() {}
`)

	labels := BuildLabelsFromSource("main_linux_amd64.go", source)
	assertStringSliceContains(t, labels.Goos, "linux")
	assertStringSliceContains(t, labels.Goarch, "amd64")
	assertStringSliceContains(t, labels.Tags, "tag1")
}

// TestBuildLabelsFromSource_PlusBuild verifies +build tags are collected.
func TestBuildLabelsFromSource_PlusBuild(t *testing.T) {
	source := []byte(`// +build darwin,arm64
// +build tag2

package main
`)

	labels := BuildLabelsFromSource("main_darwin_arm64.go", source)
	assertStringSliceContains(t, labels.Goos, "darwin")
	assertStringSliceContains(t, labels.Goarch, "arm64")
	assertStringSliceContains(t, labels.Tags, "tag2")
}

// TestBuildLabelsFromSource_Negation verifies negated tags are captured.
func TestBuildLabelsFromSource_Negation(t *testing.T) {
	source := []byte(`//go:build !windows && tag3

package main
`)

	labels := BuildLabelsFromSource("main.go", source)
	assertStringSliceContains(t, labels.Tags, "!windows")
	assertStringSliceContains(t, labels.Tags, "tag3")
}

// TestBuildLabelsFromSource_Empty verifies empty results when no tags exist.
func TestBuildLabelsFromSource_Empty(t *testing.T) {
	source := []byte(`package main

func main() {}
`)

	labels := BuildLabelsFromSource("main.go", source)
	if len(labels.Goos) != 0 || len(labels.Goarch) != 0 || len(labels.Tags) != 0 {
		t.Fatalf("expected empty labels, got %+v", labels)
	}
}

// TestBuildLabelsFromSource_BlockComment verifies tags after block comments are captured.
func TestBuildLabelsFromSource_BlockComment(t *testing.T) {
	source := []byte(`/*
Licensed under the Apache License.
*/

//go:build linux && tag4
package main
`)

	labels := BuildLabelsFromSource("main_linux.go", source)
	assertStringSliceContains(t, labels.Goos, "linux")
	assertStringSliceContains(t, labels.Tags, "tag4")
}

// TestBuildLabelsFromSource_Filename verifies filename constraints are applied.
func TestBuildLabelsFromSource_Filename(t *testing.T) {
	source := []byte(`package main
`)

	labels := BuildLabelsFromSource("widget_windows_amd64_test.go", source)
	assertStringSliceContains(t, labels.Goos, "windows")
	assertStringSliceContains(t, labels.Goarch, "amd64")
}

// assertStringSliceContains ensures a value is present in a slice.
func assertStringSliceContains(t *testing.T, values []string, want string) {
	t.Helper()
	for _, value := range values {
		if value == want {
			return
		}
	}
	t.Fatalf("expected %q in %+v", want, values)
}
