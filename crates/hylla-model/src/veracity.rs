//! The durable external-fact weight's DOMAIN, as a type.
//!
//! `veracity` is defined on `[0, 1]` and the rank blend's whole range guarantee
//! rests on it: `g = (1 - w) + w·veracity` gates only while `veracity` is in
//! that interval, and above it the gate PROMOTES. [`crate::NodeCore`] is checked
//! at the write boundary, but [`crate::SearchHit`] is a projection that reaches
//! the ranker without passing one — so the interval has to live where the value
//! is MADE rather than where some writer remembers to look.
//!
//! **A `Deserialize` is a constructor**, so the impl below checks rather than
//! derives: a decoded hit is a route into the field that no write path sees.
//!
//! NaN and ±∞ satisfy nothing: the check tests `is_finite` first.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;

/// A veracity outside `[0.0, 1.0]`, carrying the refused value.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
#[error("veracity must be within [0.0, 1.0], got {value}")]
pub struct VeracityOutOfRange {
    /// The refused value.
    pub value: f32,
}

/// A durable external-fact weight on `[0.0, 1.0]` (DL-33 OQ1).
///
/// `0` = retracted, `1` = fully asserted. Absence of a fact is `Option::None`
/// at the field, never a value here — the blend must not penalize a node no
/// external source has spoken about.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Veracity(f32);

impl Veracity {
    /// Accepts `value` only if it is finite and within `[0.0, 1.0]`.
    ///
    /// # Errors
    /// [`VeracityOutOfRange`] naming the refused value.
    pub fn new(value: f32) -> Result<Self, VeracityOutOfRange> {
        if value.is_finite() && (0.0..=1.0).contains(&value) {
            Ok(Self(value))
        } else {
            Err(VeracityOutOfRange { value })
        }
    }

    /// The checked value.
    #[must_use]
    pub fn get(self) -> f32 {
        self.0
    }
}

impl Serialize for Veracity {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f32(self.0)
    }
}

impl<'de> Deserialize<'de> for Veracity {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = f32::deserialize(deserializer)?;
        Veracity::new(value).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_endpoints_are_taken_and_everything_outside_them_is_refused() {
        assert_eq!(Veracity::new(0.0).unwrap().get(), 0.0);
        assert_eq!(Veracity::new(1.0).unwrap().get(), 1.0);
        for bad in [-f32::EPSILON, 1.0 + f32::EPSILON, 5.0, -3.0] {
            assert_eq!(Veracity::new(bad).unwrap_err().value, bad);
        }
    }

    #[test]
    fn nan_and_both_infinities_are_refused() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(Veracity::new(bad).is_err(), "veracity {bad} was taken");
        }
    }

    /// A derived `Deserialize` takes every one of these.
    #[test]
    fn the_decode_route_refuses_what_the_constructor_refuses() {
        for encoded in ["5.0", "-3.0", "5e300"] {
            assert!(
                serde_json::from_str::<Veracity>(encoded).is_err(),
                "decoded veracity {encoded}"
            );
        }
        assert_eq!(serde_json::from_str::<Veracity>("0.5").unwrap().get(), 0.5);
    }

    #[test]
    fn the_wire_shape_is_the_bare_number_it_replaces() {
        let encoded = serde_json::to_string(&Veracity::new(0.25).unwrap()).unwrap();
        assert_eq!(encoded, "0.25");
    }
}
