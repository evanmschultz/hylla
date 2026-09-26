//! Every ranking-stage precondition, attacked from OUTSIDE the crate.
//!
//! Each stage needs something of the numbers it is handed — a scale the served
//! `f32` can carry, a divisor that is not zero, a weight on `[0, 1]` — and a
//! need stated in a docstring is one a caller can ignore, while one stated in a
//! `debug_assert` is absent from the binary a user runs. Both halves are locked
//! here: a value that breaks a stage is REFUSED where it is made, and each
//! guarantee holds across the whole domain its type still admits.
//!
//! An external test is the point. In-crate the types are constructible; here
//! the constructor is the only way in, which is what a real caller faces.

use std::collections::HashMap;

use hylla_model::weights::{
    BaseScale, DepthMultiple, NonNegativeWeight, PositiveWeight, UnitWeight,
};
use hylla_model::{ArtifactRef, MatchTier, NodeIdBuilder, SearchHit, Snapshot, Veracity};
use hylla_search::{BlendWeights, Normalized, blend, decayed, explore, truncate};

fn hit(name: &str, score: f32, veracity: Option<f32>) -> SearchHit {
    let artifact = ArtifactRef::new("github.com/hylla-io/rank-preconditions", "main").unwrap();
    SearchHit {
        id: NodeIdBuilder::new(&artifact).segment(name).build(),
        kind: "code.Function".into(),
        name: name.into(),
        language: None,
        score,
        veracity: veracity.map(|v| Veracity::new(v).unwrap()),
        matched_facet: None,
        approximate: None,
        match_tier: MatchTier::Blended,
        explored: None,
    }
}

/// The shipped declaration, so the controls below run at the values a host
/// resolves when it declares nothing.
fn shipped() -> BlendWeights {
    BlendWeights {
        veracity_weight: UnitWeight::new(1.0).unwrap(),
        activation_weight: UnitWeight::new(0.5).unwrap(),
        ucb_c: NonNegativeWeight::new(std::f64::consts::SQRT_2).unwrap(),
        decay_half_life_snapshots: PositiveWeight::new(30.0).unwrap(),
        decay_floor: UnitWeight::new(0.1).unwrap(),
        base_scale: BaseScale::new(10.0).unwrap(),
        relevance_half_saturation: PositiveWeight::new(10.0).unwrap(),
        explore_tail_fraction: UnitWeight::new(0.25).unwrap(),
        retrieve_depth: DepthMultiple::new(3.0).unwrap(),
    }
}

/// Each comment names what the value does to its stage if it reaches it.
#[test]
fn every_value_that_breaks_a_stage_is_refused_where_it_is_made() {
    // `from_cosine`: 0.0 serves every hit 0.0, NaN serves every hit NaN, and
    // -10.0 makes the range [-9.5, -0.5] — the negative base the stage bars.
    for refused in [0.0, f64::NAN, -10.0, f64::INFINITY, 1e39, 1e-46] {
        assert!(BaseScale::new(refused).is_err(), "base_scale {refused}");
    }
    // `from_relevance`: half_saturation 0.0 serves every hit 5.5 — one tie, no
    // order, no report.
    for refused in [0.0, -10.0, f64::NAN] {
        assert!(
            PositiveWeight::new(refused).is_err(),
            "half_saturation {refused}"
        );
    }
    // `decayed`, in RELEASE where no debug_assert runs: half_life -1.0 with
    // floor 5.0 yields 1.5, half_life 0.0 yields NaN — both outside [floor, 1].
    assert!(PositiveWeight::new(-1.0).is_err());
    assert!(PositiveWeight::new(0.0).is_err());
    assert!(UnitWeight::new(5.0).is_err());
    // `blend`: veracity_weight 2.0 serves a retracted hit at -5.225.
    // `explore`: explore_tail_fraction 2.0 reverses a four-hit page outright.
    for refused in [2.0, -1.0, f64::NAN] {
        assert!(UnitWeight::new(refused).is_err(), "unit weight {refused}");
    }
}

/// The refusals must not have taken a working declaration with them: every
/// endpoint and every ordinary value the stages need is still constructible.
#[test]
fn the_shipped_declaration_and_both_endpoints_are_still_accepted() {
    assert_eq!(shipped().base_scale.get(), 10.0);
    for taken in [0.0, 0.25, 1.0] {
        assert!(UnitWeight::new(taken).is_ok(), "unit weight {taken}");
    }
    assert!(NonNegativeWeight::new(0.0).is_ok(), "a disabled UCB term");
    assert!(DepthMultiple::new(1.0).is_ok(), "depth narrowed to k");
    assert!(BaseScale::new(f64::MIN_POSITIVE.max(1e-40)).is_ok());
}

/// `blend`'s range claim, swept over the domain the types still admit rather
/// than over a handful of chosen numbers: a served score never leaves
/// `[0, base_scale]`, at any weight, veracity, scale or usage history.
#[test]
fn a_served_score_never_leaves_the_declared_range_anywhere_in_the_domain() {
    let now = Snapshot::committed(40).unwrap();
    for base in [1e-40, 0.5, 10.0, 1e38] {
        let base_scale = BaseScale::new(base).unwrap();
        for veracity_weight in [0.0, 0.5, 1.0] {
            for activation_weight in [0.0, 0.5, 1.0] {
                for floor in [0.0, 0.1, 1.0] {
                    let weights = BlendWeights {
                        veracity_weight: UnitWeight::new(veracity_weight).unwrap(),
                        activation_weight: UnitWeight::new(activation_weight).unwrap(),
                        decay_floor: UnitWeight::new(floor).unwrap(),
                        base_scale,
                        ..shipped()
                    };
                    let hits = vec![
                        hit("near", 1.0, None),
                        hit("mid", 0.0, Some(0.5)),
                        hit("opposed", -1.0, Some(0.0)),
                        hit("clean", 0.4, Some(1.0)),
                    ];
                    let ranked = blend(
                        Normalized::from_cosine(hits, base_scale),
                        &HashMap::new(),
                        &weights,
                        now,
                    );
                    for served in ranked.as_slice() {
                        let score = f64::from(served.score);
                        assert!(
                            score >= 0.0 && score <= base,
                            "score {score} left [0, {base}] at v={veracity_weight} \
                             a={activation_weight} floor={floor}"
                        );
                    }
                }
            }
        }
    }
}

/// The SCORE axis the sweep above holds fixed at four finite values, which is
/// the one axis a caller does not choose: a page's scores come from an adapter.
///
/// Both constructors are swept over the SAME inputs, because two constructors
/// of one type that disagree on an input make the type's claim untrue on
/// whichever route is the weaker one.
#[test]
fn both_normalisers_put_every_score_the_f32_domain_holds_onto_the_range() {
    let now = Snapshot::committed(1).unwrap();
    let scores = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        f32::MIN,
        -1.0,
        -0.5,
        0.0,
        0.5,
        1.0,
        1e-30,
        1e30,
    ];
    for base in [1e-40, 0.5, 10.0, 1e38] {
        let base_scale = BaseScale::new(base).unwrap();
        let weights = BlendWeights {
            base_scale,
            ..shipped()
        };
        for score in scores {
            let routes = [
                (
                    "from_cosine",
                    Normalized::from_cosine(vec![hit("h", score, None)], base_scale),
                ),
                (
                    "from_relevance",
                    Normalized::from_relevance(
                        vec![hit("h", score, None)],
                        weights.relevance_half_saturation,
                        base_scale,
                    ),
                ),
            ];
            for (route, staged) in routes {
                let ranked = blend(staged, &HashMap::new(), &weights, now);
                let served = f64::from(ranked.as_slice()[0].score);
                assert!(
                    served >= 0.0 && served <= base,
                    "{route} served {served} for score {score} on [0, {base}]"
                );
            }
        }
    }
}

/// `explore` reads `usage_count` off a caller-supplied `Activation` and the
/// trial count off a store. At the top of `u64` the UCB bid's Laplace `+1`
/// overflows: a panic in a serving path where the profile checks, and a wrap to
/// `0` where it does not — which turns the SMALLEST bid into an infinite one and
/// hands a reserved position to the most-served hit in the corpus.
#[test]
fn a_maxed_out_usage_count_and_trial_count_neither_panic_nor_win_the_tail() {
    let now = Snapshot::committed(1).unwrap();
    let names = ["a", "b", "c", "d", "e", "f", "g", "h"];
    let artifact = ArtifactRef::new("github.com/hylla-io/rank-preconditions", "main").unwrap();
    let id = |n: &str| NodeIdBuilder::new(&artifact).segment(n).build();
    let weights = shipped();

    // k = 8, fraction 0.25 ⇒ the reserved tail is positions 6 and 7. "g" sits
    // at 6 maxed out (the most-served node there can be) and "h" at 7 has never
    // been served, so a correct bid lifts "h" over "g".
    let mut activations: HashMap<_, _> = names[..6]
        .iter()
        .map(|n| {
            (
                id(n),
                hylla_storage::Activation {
                    usage_count: 500,
                    last_used_snapshot: now,
                },
            )
        })
        .collect();
    activations.insert(
        id("g"),
        hylla_storage::Activation {
            usage_count: u64::MAX,
            last_used_snapshot: now,
        },
    );

    #[allow(clippy::cast_precision_loss)]
    let hits: Vec<SearchHit> = names
        .iter()
        .enumerate()
        .map(|(i, n)| hit(n, 1.0 - i as f32 * 0.2, None))
        .collect();
    let ranked = blend(
        Normalized::from_cosine(hits, weights.base_scale),
        &activations,
        &weights,
        now,
    );

    for trials in [0u64, 5_000, u64::MAX] {
        let out = explore(ranked.clone(), names.len(), &activations, trials, &weights);
        assert!(
            out.iter().all(|h| h.score.is_finite()),
            "a maxed count served a non-finite score at N={trials}"
        );
        if trials == 0 {
            // No trials recorded ⇒ every bid is 0 and nothing moves.
            assert_eq!(out[6].name.as_str(), "g");
            continue;
        }
        assert_eq!(
            out[6].name.as_str(),
            "h",
            "the never-served hit must outbid the maxed-out one at N={trials}"
        );
    }
}

/// `decayed`'s `[floor, 1]` claim, in whatever profile this runs under. The
/// `debug_assert` it replaces could only hold in a `debug_assertions` build.
#[test]
fn the_decay_multiplier_stays_within_floor_and_one_across_the_domain() {
    for floor in [0.0, 0.1, 0.5, 1.0] {
        let floor_w = UnitWeight::new(floor).unwrap();
        for half_life in [f64::MIN_POSITIVE, 0.5, 30.0, 1e9] {
            let half_life_w = PositiveWeight::new(half_life).unwrap();
            for count in [0u64, 1, 50, u64::MAX] {
                for distance in [0i64, 1, 30, 1_000_000] {
                    let r = decayed(
                        count,
                        Snapshot::committed(0).unwrap(),
                        Snapshot::committed(distance).unwrap(),
                        half_life_w,
                        floor_w,
                    );
                    assert!(
                        r.is_finite() && f64::from(r) >= floor - f64::EPSILON && r <= 1.0,
                        "decayed({count}, d={distance}, hl={half_life}, floor={floor}) = {r}"
                    );
                }
            }
        }
    }
}

/// `explore`'s promise that the top `k - floor(k · fraction)` positions are
/// relevance's, swept over every fraction the type admits. At `2.0` the whole
/// page was re-ordered; the type is what makes the head safe.
#[test]
fn the_relevance_head_survives_every_declarable_exploration_tail() {
    let now = Snapshot::committed(1).unwrap();
    let names = ["a", "b", "c", "d", "e", "f", "g", "h"];

    // The most-relevant hit is the most-served, so the UCB bid runs exactly
    // OPPOSITE to relevance. Without that the bids tie, a stable sort preserves
    // the order whatever `head` is, and this test cannot see a violation.
    let artifact = ArtifactRef::new("github.com/hylla-io/rank-preconditions", "main").unwrap();
    let activations: HashMap<_, _> = names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            (
                NodeIdBuilder::new(&artifact).segment(*n).build(),
                hylla_storage::Activation {
                    usage_count: (names.len() - i) as u64 * 20,
                    last_used_snapshot: now,
                },
            )
        })
        .collect();

    let mut ever_moved = false;
    for fraction in [0.0, 0.1, 0.25, 0.5, 0.99, 1.0] {
        let weights = BlendWeights {
            explore_tail_fraction: UnitWeight::new(fraction).unwrap(),
            ucb_c: NonNegativeWeight::new(100.0).unwrap(),
            ..shipped()
        };
        #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
        let reserved = (names.len() as f64 * fraction) as usize;
        let hits: Vec<SearchHit> = names
            .iter()
            .enumerate()
            .map(|(i, n)| hit(n, 1.0 - i as f32 * 0.2, None))
            .collect();
        let ranked = blend(
            Normalized::from_cosine(hits, weights.base_scale),
            &activations,
            &weights,
            now,
        );
        let relevance_order: Vec<String> = ranked
            .as_slice()
            .iter()
            .map(|h| h.name.to_string())
            .collect();
        let served = truncate(
            explore(ranked, names.len(), &activations, 5_000, &weights),
            names.len(),
        );
        let head = names.len() - reserved;
        for (position, served_hit) in served.items.iter().take(head).enumerate() {
            assert_eq!(
                served_hit.name.as_str(),
                relevance_order[position],
                "fraction {fraction} moved position {position}, which relevance owns"
            );
        }
        let order: Vec<&str> = served.items.iter().map(|h| h.name.as_str()).collect();
        ever_moved |= order[head..] != relevance_order[head..];
    }
    assert!(
        ever_moved,
        "control: no declared tail ever re-ordered anything, so the head assertions above proved nothing"
    );
}

fn hit_json(veracity: &str) -> String {
    format!(
        r#"{{"id":"github.com/hylla-io/rank-preconditions@main/decoded",
             "kind":"code.Function","name":"decoded","language":null,
             "score":1.0,"veracity":{veracity}}}"#
    )
}

/// `blend`'s range claim rests on `veracity ∈ [0, 1]`, and [`SearchHit`] is
/// where that number enters the ranker. Both routes in are constructors — the
/// literal and `Deserialize` — and a decoded hit passes no write path, so the
/// serde one is the route a docstring alone cannot close. Unchecked, a `5.0`
/// serves `27.5` on a range topping out at `10`, and a `-3.0` serves `-16.5`:
/// the negative base the pipeline exists to forbid.
///
/// JSON carries no NaN literal, so the decode route reaches `+inf` through an
/// overflowing exponent; NaN is covered at the constructor.
#[test]
fn a_search_hit_veracity_outside_its_domain_is_refused_at_both_constructors() {
    for encoded in ["5.0", "-3.0", "5e300", "-5e300"] {
        assert!(
            serde_json::from_str::<SearchHit>(&hit_json(encoded)).is_err(),
            "veracity {encoded} decoded into a SearchHit"
        );
    }
    for refused in [5.0, -3.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(Veracity::new(refused).is_err(), "veracity {refused}");
    }
}

/// The other side: the two endpoints and an absent fact still decode, so the
/// refusal above cannot have taken a working hit with it.
#[test]
fn every_veracity_the_node_boundary_admits_still_decodes() {
    for encoded in ["0.0", "0.5", "1.0", "null"] {
        assert!(
            serde_json::from_str::<SearchHit>(&hit_json(encoded)).is_ok(),
            "veracity {encoded} was refused"
        );
    }
}

/// `truncate` and `apply_token_budget` take bare `Vec`s, and that is CORRECT:
/// neither has a precondition to violate. Both are order-RELATIVE — they keep a
/// prefix of whatever they were handed and report exactly what they dropped —
/// so an unranked input produces a less useful page, never a wrong count or a
/// silent cut. Swept over ranked, reversed, tied and empty inputs at every
/// budget from nothing to more than enough.
#[test]
fn the_cutting_stages_report_exactly_what_they_dropped_for_any_input_order() {
    let ranked = vec![
        hit("aa", 9.0, None),
        hit("bb", 5.0, None),
        hit("cc", 1.0, None),
    ];
    let mut reversed = ranked.clone();
    reversed.reverse();
    let tied = vec![
        hit("aa", 1.0, None),
        hit("bb", 1.0, None),
        hit("cc", 1.0, None),
    ];

    for input in [ranked, reversed, tied, Vec::new()] {
        let expected: Vec<String> = input.iter().map(|h| h.name.to_string()).collect();
        for k in 0..=input.len() + 2 {
            let cut = truncate(input.clone(), k);
            assert_eq!(cut.items.len(), k.min(input.len()));
            assert_eq!(cut.elided, input.len().saturating_sub(k));
            assert_eq!(
                cut.items.len() + cut.elided,
                input.len(),
                "nothing vanished"
            );
            for (kept, want) in cut.items.iter().zip(&expected) {
                assert_eq!(kept.name.as_str(), want, "the surviving prefix moved");
            }
        }
        // Each hit costs `name.len() + kind.len()`; sweep from below one hit's
        // cost to above the whole list's.
        let unit = input.first().map_or(1, |h| h.name.len() + h.kind.len());
        for budget in 0..=unit * (input.len() + 1) {
            let cut = hylla_search::apply_token_budget(input.clone(), budget);
            assert_eq!(
                cut.items.len() + cut.elided,
                input.len(),
                "nothing vanished"
            );
            for (kept, want) in cut.items.iter().zip(&expected) {
                assert_eq!(kept.name.as_str(), want, "the surviving prefix moved");
            }
        }
    }
}
