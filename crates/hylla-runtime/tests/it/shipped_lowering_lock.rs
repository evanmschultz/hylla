//! Locks `hylla-harness`'s test-side reader of the shipped profiles to the runtime's own
//! lowering. `hylla-harness` cannot reach this crate, so its live tests split the seed file
//! themselves; this test includes that reader verbatim and holds it to
//! [`to_harness_profile`] for every shipped profile, so the two copies cannot drift apart.

#[path = "../../../hylla-harness/tests/support/shipped.rs"]
mod shipped;

use hylla_runtime::routes::{MODEL_PLACEHOLDER, to_harness_profile};

/// The placeholder stands in for the model on both sides, so the comparison covers every field
/// the two lowerings produce and nothing a route adds.
#[test]
fn the_harness_test_reader_lowers_every_shipped_profile_as_the_runtime_does() {
    let profiles = hylla_settings::shipped_harness_profiles().expect("the shipped profiles parse");
    assert!(!profiles.is_empty(), "the seed ships profiles");
    for declared in profiles {
        let runtime = to_harness_profile(&declared).expect("the shipped profile lowers");
        let reader = shipped::shipped(&declared.name, MODEL_PLACEHOLDER);
        assert_eq!(
            reader, runtime,
            "{}: the harness test reader and the runtime lowering disagree",
            declared.name
        );
    }
}
