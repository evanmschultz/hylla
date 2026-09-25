//! The DOMAINS of the ranking blend's declared tuning values, as types.
//!
//! Each ranking stage has a precondition on the numbers it is handed, and a
//! precondition written in a docstring is enforced by whoever remembers to read
//! it. These newtypes move the check to the only place a value can be made, so
//! a number that cannot work cannot reach a stage — and the config resolver,
//! which is where a declaration enters, hands the TYPE onward rather than a
//! bare `f64` a later caller must re-trust.
//!
//! They live in `hylla-model` because the two crates that need them —
//! `hylla-config`, which resolves a declaration, and `hylla-search`, which
//! consumes one — share only this leaf. One home means one statement of each
//! domain, so the resolver's refusal and the stage's guarantee cannot drift
//! apart.
//!
//! NaN and ±∞ satisfy NONE of them: every domain tests `is_finite` first.

use thiserror::Error;

/// A declared value outside its domain. Carries the offending value and the
/// domain it missed; naming WHICH declaration it came from belongs to the
/// resolver, which alone knows the key.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
#[error("value {value} is outside the domain {domain}")]
pub struct WeightDomainError {
    /// The refused value.
    pub value: f64,
    /// Human-readable domain, single-sourced with the check that refused it.
    pub domain: &'static str,
}

/// Generates one domain newtype: a private `f64` with a checked constructor and
/// a `get`, so the only route to the inner value is through the check.
macro_rules! domain {
    ($name:ident, $domain:literal, $value:ident => $check:expr, $($doc:literal)+) => {
        $(#[doc = $doc])+
        #[derive(Debug, Clone, Copy, PartialEq)]
        pub struct $name(f64);

        impl $name {
            /// The domain string this type refuses against, as it appears in
            /// [`WeightDomainError`].
            const DOMAIN: &'static str = $domain;

            /// Accepts `value` only if it is in the domain.
            ///
            /// # Errors
            /// [`WeightDomainError`] naming the value and the domain it missed.
            pub fn new(value: f64) -> Result<Self, WeightDomainError> {
                let $value = value;
                if $value.is_finite() && $check {
                    Ok(Self(value))
                } else {
                    Err(WeightDomainError {
                        value,
                        domain: Self::DOMAIN,
                    })
                }
            }

            /// The checked value.
            #[must_use]
            pub fn get(self) -> f64 {
                self.0
            }
        }
    };
}

domain!(
    UnitWeight,
    "[0.0, 1.0]",
    v => (0.0..=1.0).contains(&v),
    "A blend weight or fraction on the closed unit interval."
    ""
    "Outside it a blend factor `(1 - w) + w·x` leaves `[0, 1]` and turns a"
    "gate into a promotion: measured at `veracity_weight = 2.0`, a retracted"
    "hit scored `-5.225` on a range whose floor is `0`. A reserved-tail"
    "fraction above `1` reserves more positions than are served, surrendering"
    "the whole relevance order to the exploration bid."
);

domain!(
    PositiveWeight,
    "> 0.0 (finite)",
    v => v > 0.0,
    "A strictly positive declared quantity — a half-life, a half-saturation"
    "reference point."
    ""
    "Both are DIVISORS. At `0` the quotient is `±inf` and every hit ties at"
    "one end of the range; below `0` the curve runs backwards."
);

domain!(
    NonNegativeWeight,
    ">= 0.0 (finite)",
    v => v >= 0.0,
    "A non-negative coefficient. `0` is a legitimate declaration — it disables"
    "the term it scales — but a negative one inverts the bid it multiplies."
);

domain!(
    DepthMultiple,
    ">= 1.0 (finite)",
    v => v >= 1.0,
    "A multiple of a caller's own request, never less than it."
    ""
    "Below `1` the multiple shrinks what the caller asked for, and a page has"
    "no field able to report being served LESS than it asked for: `truncated`"
    "says the pipeline saw MORE."
);

domain!(
    BaseScale,
    "> 0.0, and non-zero + finite as f32",
    v => {
        #[allow(clippy::cast_possible_truncation)]
        let served = v as f32;
        v > 0.0 && served.is_finite() && served > 0.0
    },
    "The top of the shared range every retrieval leg is normalised into, which"
    "the SERVED `f32` must be able to carry."
    ""
    "Outside it no order survives: above, the top of the range casts to `inf`;"
    "below, the whole range casts to `0.0` and every hit ties. The collapse is"
    "a property of the declaration alone — no corpus involved — so the"
    "declaration is the only place it has a name."
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_domain_refuses_nan_and_both_infinities() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(UnitWeight::new(bad).is_err(), "UnitWeight took {bad}");
            assert!(
                PositiveWeight::new(bad).is_err(),
                "PositiveWeight took {bad}"
            );
            assert!(
                NonNegativeWeight::new(bad).is_err(),
                "NonNegativeWeight took {bad}"
            );
            assert!(DepthMultiple::new(bad).is_err(), "DepthMultiple took {bad}");
            assert!(BaseScale::new(bad).is_err(), "BaseScale took {bad}");
        }
    }

    #[test]
    fn unit_weight_takes_both_endpoints_and_refuses_just_outside_them() {
        assert_eq!(UnitWeight::new(0.0).unwrap().get(), 0.0);
        assert_eq!(UnitWeight::new(1.0).unwrap().get(), 1.0);
        for bad in [-f64::EPSILON, 1.0 + f64::EPSILON, 2.0, -1.0] {
            let err = UnitWeight::new(bad).unwrap_err();
            assert_eq!(err.domain, "[0.0, 1.0]");
            assert_eq!(err.value, bad);
        }
    }

    #[test]
    fn positive_is_strict_and_non_negative_is_inclusive_at_zero() {
        assert!(PositiveWeight::new(0.0).is_err());
        assert!(PositiveWeight::new(f64::MIN_POSITIVE).is_ok());
        assert_eq!(NonNegativeWeight::new(0.0).unwrap().get(), 0.0);
        assert!(NonNegativeWeight::new(-f64::MIN_POSITIVE).is_err());
    }

    #[test]
    fn a_depth_multiple_below_one_is_refused_and_exactly_one_is_taken() {
        assert_eq!(DepthMultiple::new(1.0).unwrap().get(), 1.0);
        assert!(DepthMultiple::new(0.5).is_err());
        assert!(DepthMultiple::new(1.0 - f64::EPSILON).is_err());
    }

    /// The refusal must take exactly the declarations that collapse the served
    /// order, and no working one.
    #[test]
    fn base_scale_refuses_only_what_the_served_f32_cannot_carry() {
        for bad in [0.0, -10.0, 1e39, 1e300, 1e-46, 1e-300] {
            assert!(BaseScale::new(bad).is_err(), "base_scale {bad} was taken");
        }
        for good in [1e-40, 1e-38, 0.5, 10.0, 1e38, 3.4e38] {
            assert!(
                BaseScale::new(good).is_ok(),
                "base_scale {good} was refused"
            );
        }
    }

    #[test]
    fn the_error_names_the_value_and_the_domain_never_a_key() {
        let err = BaseScale::new(0.0).unwrap_err();
        assert_eq!(
            err.to_string(),
            "value 0 is outside the domain > 0.0, and non-zero + finite as f32"
        );
    }
}
