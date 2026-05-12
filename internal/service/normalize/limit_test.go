package normalize_test

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/service/normalize"
)

// TestNormalizeLimit_Variants_ReturnsExpected exercises NormalizeLimit across all
// boundary conditions: zero value (uses default), negative value (uses default),
// valid value within cap, value exceeding cap, and default that is itself invalid.
func TestNormalizeLimit_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name         string
		value        int
		defaultValue int
		max          int
		want         int
		wantErr      bool
	}{
		{
			name:         "zero value uses default within cap",
			value:        0,
			defaultValue: 10,
			max:          100,
			want:         10,
			wantErr:      false,
		},
		{
			name:         "negative value uses default within cap",
			value:        -5,
			defaultValue: 20,
			max:          100,
			want:         20,
			wantErr:      false,
		},
		{
			name:         "valid positive value within cap",
			value:        50,
			defaultValue: 10,
			max:          100,
			want:         50,
			wantErr:      false,
		},
		{
			name:         "value equal to max is valid",
			value:        100,
			defaultValue: 10,
			max:          100,
			want:         100,
			wantErr:      false,
		},
		{
			name:         "value above cap returns error",
			value:        101,
			defaultValue: 10,
			max:          100,
			want:         0,
			wantErr:      true,
		},
		{
			name:         "zero value with zero default returns error",
			value:        0,
			defaultValue: 0,
			max:          100,
			want:         0,
			wantErr:      true,
		},
		{
			name:         "negative value with negative default returns error",
			value:        -1,
			defaultValue: -1,
			max:          100,
			want:         0,
			wantErr:      true,
		},
		{
			name:         "default itself above cap returns error",
			value:        0,
			defaultValue: 200,
			max:          100,
			want:         0,
			wantErr:      true,
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()

			got, err := normalize.NormalizeLimit(tc.value, tc.defaultValue, tc.max)

			if tc.wantErr {
				if err == nil {
					t.Errorf("NormalizeLimit(%d, %d, %d) = (%d, nil); want error",
						tc.value, tc.defaultValue, tc.max, got)
				}
				return
			}
			if err != nil {
				t.Errorf("NormalizeLimit(%d, %d, %d) unexpected error: %v",
					tc.value, tc.defaultValue, tc.max, err)
				return
			}
			if got != tc.want {
				t.Errorf("NormalizeLimit(%d, %d, %d) = %d; want %d",
					tc.value, tc.defaultValue, tc.max, got, tc.want)
			}
		})
	}
}
