package batch_test

import (
	"errors"
	"testing"

	"github.com/evanmschultz/hylla/internal/batch"
)

// ErrSample is a sentinel error used to verify errors.Is walks the
// per-item failure chain via *Result.Unwrap.
var ErrSample = errors.New("batch_test: sample sentinel")

// TestResult_Error_EmptyFailed_ReturnsEmptyString covers the
// degrades-safely branch documented on Result.Error: when Failed is empty
// the method returns "" rather than panicking, even though callers MUST
// NOT construct a *Result without failures.
func TestResult_Error_EmptyFailed_ReturnsEmptyString(t *testing.T) {
	r := &batch.Result[string]{Succeeded: []string{"a", "b"}, Failed: nil}
	if got := r.Error(); got != "" {
		t.Errorf("Error() = %q, want \"\"", got)
	}
}

// TestResult_Error_AllFailed_FormatsCount verifies the "N/M items failed"
// format when every item failed.
func TestResult_Error_AllFailed_FormatsCount(t *testing.T) {
	r := &batch.Result[string]{
		Failed: []batch.Failure[string]{
			{Item: "x", Err: errors.New("e1")},
			{Item: "y", Err: errors.New("e2")},
			{Item: "z", Err: errors.New("e3")},
		},
	}
	want := "batch: 3/3 items failed"
	if got := r.Error(); got != want {
		t.Errorf("Error() = %q, want %q", got, want)
	}
}

// TestResult_Error_PartialFailure_FormatsCount verifies the format when
// some items succeeded and some failed.
func TestResult_Error_PartialFailure_FormatsCount(t *testing.T) {
	r := &batch.Result[string]{
		Succeeded: []string{"a", "b"},
		Failed: []batch.Failure[string]{
			{Item: "x", Err: errors.New("e1")},
			{Item: "y", Err: errors.New("e2")},
			{Item: "z", Err: errors.New("e3")},
		},
	}
	want := "batch: 3/5 items failed"
	if got := r.Error(); got != want {
		t.Errorf("Error() = %q, want %q", got, want)
	}
}

// TestResult_Unwrap_ReturnsAllFailureErrors verifies Unwrap returns one
// error per Failure entry, in the same order, preserving identity.
func TestResult_Unwrap_ReturnsAllFailureErrors(t *testing.T) {
	e1 := errors.New("e1")
	e2 := errors.New("e2")
	e3 := errors.New("e3")
	r := &batch.Result[int]{
		Failed: []batch.Failure[int]{
			{Item: 1, Err: e1},
			{Item: 2, Err: e2},
			{Item: 3, Err: e3},
		},
	}
	got := r.Unwrap()
	if len(got) != 3 {
		t.Fatalf("Unwrap() len = %d, want 3", len(got))
	}
	want := []error{e1, e2, e3}
	for i, w := range want {
		if got[i] != w {
			t.Errorf("Unwrap()[%d] = %v, want %v (identity)", i, got[i], w)
		}
	}
}

// TestResult_Unwrap_EmptyFailed_ReturnsEmptySlice verifies Unwrap returns
// a zero-length, non-nil slice when Failed is empty — callers can iterate
// without a nil check.
func TestResult_Unwrap_EmptyFailed_ReturnsEmptySlice(t *testing.T) {
	r := &batch.Result[string]{Succeeded: []string{"a"}, Failed: nil}
	got := r.Unwrap()
	if got == nil {
		t.Fatal("Unwrap() returned nil, want non-nil empty slice")
	}
	if len(got) != 0 {
		t.Errorf("Unwrap() len = %d, want 0", len(got))
	}
}

// TestResult_ErrorsIs_WalksChain_ViaUnwrap verifies errors.Is walks the
// per-item failure chain returned by Unwrap() []error. A sentinel embedded
// in any single Failure must be discoverable from the *Result.
func TestResult_ErrorsIs_WalksChain_ViaUnwrap(t *testing.T) {
	r := &batch.Result[int]{
		Failed: []batch.Failure[int]{
			{Item: 1, Err: errors.New("unrelated-1")},
			{Item: 2, Err: ErrSample},
			{Item: 3, Err: errors.New("unrelated-3")},
		},
	}
	var err error = r
	if !errors.Is(err, ErrSample) {
		t.Fatal("errors.Is(err, ErrSample) = false, want true (Unwrap chain walk)")
	}
}

// TestResult_ErrorsAs_RoundTrip verifies errors.As recovers the typed
// *Result payload when the value is returned through an error interface.
func TestResult_ErrorsAs_RoundTrip(t *testing.T) {
	want := &batch.Result[string]{
		Succeeded: []string{"a"},
		Failed: []batch.Failure[string]{
			{Item: "x", Err: errors.New("boom")},
		},
	}
	var err error = want

	var got *batch.Result[string]
	if !errors.As(err, &got) {
		t.Fatal("errors.As did not extract *Result[string]")
	}
	if got != want {
		t.Errorf("errors.As recovered different pointer: got %p, want %p", got, want)
	}
	if len(got.Succeeded) != 1 || got.Succeeded[0] != "a" {
		t.Errorf("Succeeded = %v, want [a]", got.Succeeded)
	}
	if len(got.Failed) != 1 || got.Failed[0].Item != "x" {
		t.Errorf("Failed[0].Item = %q, want %q", got.Failed[0].Item, "x")
	}
}

// namedItem is a struct T used to verify Result instantiates cleanly with
// a non-scalar type parameter alongside the int/string cases above.
type namedItem struct {
	Name string
}

// TestResult_Instantiation_DifferentT verifies Result[T] compiles and
// formats consistently across distinct T choices in the same file.
func TestResult_Instantiation_DifferentT(t *testing.T) {
	intR := &batch.Result[int]{
		Succeeded: []int{1},
		Failed: []batch.Failure[int]{
			{Item: 2, Err: errors.New("int-fail")},
		},
	}
	structR := &batch.Result[namedItem]{
		Succeeded: []namedItem{{Name: "ok"}},
		Failed: []batch.Failure[namedItem]{
			{Item: namedItem{Name: "boom"}, Err: errors.New("struct-fail")},
		},
	}

	want := "batch: 1/2 items failed"
	if got := intR.Error(); got != want {
		t.Errorf("intR.Error() = %q, want %q", got, want)
	}
	if got := structR.Error(); got != want {
		t.Errorf("structR.Error() = %q, want %q", got, want)
	}
}
