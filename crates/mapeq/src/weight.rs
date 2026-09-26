use std::fmt;

/// A finite, non-negative edge weight: the only form in which a caller's number enters a
/// [`Graph`](crate::Graph).
///
/// The field is private, so a negative weight cannot be built by literal:
///
/// ```compile_fail
/// let w = mapeq::Weight(-1.0);
/// ```
///
/// Positive control for the example above, so it can only be failing on the private field:
///
/// ```
/// let w = mapeq::Weight::new(2.5).expect("finite and non-negative");
/// assert_eq!(w.get(), 2.5);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Weight(f64);

impl Weight {
    /// Admits exactly the finite, non-negative values. `-0.0` is stored as `+0.0`, so no
    /// sign-negative float exists inside the crate.
    pub fn new(value: f64) -> Result<Self, WeightError> {
        if value.is_finite() && value >= 0.0 {
            Ok(Self(if value == 0.0 { 0.0 } else { value }))
        } else {
            Err(WeightError { value })
        }
    }

    pub fn get(self) -> f64 {
        self.0
    }
}

/// A weight refused by [`Weight::new`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeightError {
    value: f64,
}

impl WeightError {
    /// The refused value.
    pub fn value(&self) -> f64 {
        self.value
    }
}

impl fmt::Display for WeightError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "edge weight {} is not a finite non-negative number",
            self.value
        )
    }
}

impl std::error::Error for WeightError {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::FpCategory;

    fn samples(category: FpCategory) -> Vec<f64> {
        match category {
            FpCategory::Nan => vec![f64::NAN, -f64::NAN],
            FpCategory::Infinite => vec![f64::INFINITY, f64::NEG_INFINITY],
            FpCategory::Zero => vec![0.0, -0.0],
            FpCategory::Subnormal => vec![f64::from_bits(1), -f64::from_bits(1)],
            FpCategory::Normal => vec![
                1.0,
                -1.0,
                f64::MAX,
                -f64::MAX,
                f64::MIN_POSITIVE,
                -f64::MIN_POSITIVE,
            ],
        }
    }

    #[test]
    fn weight_admits_exactly_finite_non_negative() {
        for category in [
            FpCategory::Nan,
            FpCategory::Infinite,
            FpCategory::Zero,
            FpCategory::Subnormal,
            FpCategory::Normal,
        ] {
            for x in samples(category) {
                assert_eq!(x.classify(), category, "generator put {x} in the wrong arm");
                let got = Weight::new(x);
                assert_eq!(got.is_ok(), x.is_finite() && x >= 0.0, "{x}");
                if let Ok(w) = got {
                    let want = if x == 0.0 { 0.0f64 } else { x };
                    assert_eq!(w.get().to_bits(), want.to_bits(), "{x}");
                } else {
                    assert_eq!(
                        got.unwrap_err().value().to_bits(),
                        x.to_bits(),
                        "error carries the refused value"
                    );
                }
            }
        }
    }
}
