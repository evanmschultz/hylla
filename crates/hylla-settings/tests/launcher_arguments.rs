use hylla_settings::launcher_arguments::{
    Argument, ArgumentError, Component, Failure, Location,
    Part::{Slot, Text},
    Template, Values, check_words,
};

const SCRIPT: &str = "if ! (set -o pipefail) 2>/dev/null; then printf '%s\\n' 'launcher requires pipefail' >&2; exit 1; fi\nset -e\nset -o pipefail\nhylla_setup() { eval \"$1\"; }\nhylla_setup \"$1\"\nshift\nexec \"$@\"";

const fn required<'a>(words: &'a [Argument<'a>]) -> Component<'a> {
    Component {
        optional: false,
        words,
    }
}

const fn optional<'a>(words: &'a [Argument<'a>]) -> Component<'a> {
    Component {
        optional: true,
        words,
    }
}

#[test]
fn literal_program_fragments_preserve_the_complete_vector() {
    let expected = ["/bin/sh", "-c", SCRIPT, "hylla-launch", "", "tool", ""];
    for program in [&[Text("tool")][..], &[Text(""), Text("to"), Text("ol")]] {
        let words: [Argument<'_>; 2] = [program, &[Text("")]];
        let template = Template {
            before: "",
            components: &[required(&words)],
        };
        assert_eq!(template.argv(&Values::default()).unwrap(), expected);
    }
}

#[test]
fn required_program_refuses_a_slot_even_when_it_completes_a_valid_name() {
    let template = Template {
        before: "",
        components: &[required(&[&[Text("to"), Slot("model")]])],
    };
    let values = Values {
        model: Some("ol"),
        ..Values::default()
    };
    assert_eq!(
        template.argv(&values).unwrap_err().failure,
        Failure::Program
    );
}

#[test]
fn author_profile_uses_positional_prompt() {
    let template = Template {
        before: "export PROFILE=author",
        components: &[
            required(&[&[Text("writer")]]),
            optional(&[&[Text("--model")], &[Slot("model")]]),
            required(&[&[Text("-"), Text("-")], &[Slot("prompt")]]),
        ],
    };
    let values = Values {
        model: Some("large"),
        prompt: Some("two\nlines"),
        ..Values::default()
    };
    assert_eq!(
        template.argv(&values).unwrap(),
        [
            "/bin/sh",
            "-c",
            SCRIPT,
            "hylla-launch",
            "export PROFILE=author",
            "writer",
            "--model",
            "large",
            "--",
            "two\nlines",
        ]
    );
}

#[test]
fn review_profile_attaches_prompt_to_literal_option() {
    let template = Template {
        before: ":",
        components: &[required(&[
            &[Text("checker")],
            &[Text("review")],
            &[Slot("working_folder")],
            &[Text("--prompt"), Text("="), Slot("prompt")],
        ])],
    };
    let values = Values {
        working_folder: Some("project files"),
        prompt: Some("-notes"),
        ..Values::default()
    };
    assert_eq!(
        template.argv(&values).unwrap(),
        [
            "/bin/sh",
            "-c",
            SCRIPT,
            "hylla-launch",
            ":",
            "checker",
            "review",
            "project files",
            "--prompt=-notes",
        ]
    );
}

#[test]
fn optional_components_distinguish_empty_from_missing() {
    let template = Template {
        before: "",
        components: &[
            required(&[&[Text("tool")]]),
            optional(&[&[Text("--model")], &[Slot("model")], &[Slot("name")]]),
        ],
    };
    let mut values = Values {
        model: Some(""),
        ..Values::default()
    };
    assert_eq!(&template.argv(&values).unwrap()[5..], ["tool"]);
    values.name = Some("name");
    assert_eq!(
        &template.argv(&values).unwrap()[5..],
        ["tool", "--model", "", "name"]
    );
}

#[test]
fn save_requires_a_literal_guard_that_survives_with_the_prompt() {
    let template = Template {
        before: "",
        components: &[
            required(&[&[Text("tool")]]),
            optional(&[&[Slot("model")], &[Text("--")]]),
            optional(&[&[Slot("prompt")]]),
            required(&[&[Text("--last")]]),
        ],
    };
    assert_eq!(
        template.validate().unwrap_err().failure,
        Failure::PromptPosition
    );
    let implied = Template {
        components: &[
            required(&[&[Text("tool")]]),
            optional(&[&[Slot("model")], &[Text("--")]]),
            optional(&[&[Slot("prompt")], &[Slot("model")]]),
        ],
        ..template
    };
    let values = Values {
        model: Some("m"),
        prompt: Some("p"),
        ..Values::default()
    };
    assert_eq!(
        &implied.argv(&values).unwrap()[5..],
        ["tool", "m", "--", "p", "m"]
    );
    let partial_overlap = Template {
        before: "",
        components: &[
            required(&[&[Text("tool")]]),
            optional(&[&[Slot("model")], &[Slot("name")], &[Text("--")]]),
            optional(&[&[Slot("prompt")], &[Slot("model")]]),
        ],
    };
    assert_eq!(
        partial_overlap.argv(&values).unwrap_err().failure,
        Failure::PromptPosition
    );
    let together = Template {
        components: &[
            required(&[&[Text("tool")]]),
            optional(&[&[Text("--")], &[Slot("prompt")]]),
        ],
        ..implied
    };
    assert_eq!(&together.argv(&Values::default()).unwrap()[5..], ["tool"]);
}

#[test]
fn data_cannot_supply_the_guard_or_program() {
    let values = Values {
        model: Some("--"),
        prompt: Some("notes"),
        ..Values::default()
    };
    let template = Template {
        before: "",
        components: &[required(&[
            &[Text("tool")],
            &[Slot("model")],
            &[Slot("prompt")],
            &[Text("--last")],
        ])],
    };
    assert_eq!(
        template.argv(&values).unwrap_err().failure,
        Failure::PromptPosition
    );
    for prefix in ["--", "--=", "---p=", "--p_q=", "--é=", "x--p="] {
        let parts = [Text(prefix), Slot("prompt")];
        let words: [Argument<'_>; 3] = [&[Text("tool")], &parts, &[Text("--last")]];
        let t = Template {
            before: "",
            components: &[required(&words)],
        };
        assert_eq!(t.validate().unwrap_err().failure, Failure::PromptPosition);
    }
    for prefix in ["--", "--=", "---p=", "--p_q=", "--é="] {
        let parts = [Text(prefix), Slot("prompt")];
        let words: [Argument<'_>; 2] = [&[Text("tool")], &parts];
        let t = Template {
            before: "",
            components: &[required(&words)],
        };
        assert_eq!(t.validate().unwrap_err().failure, Failure::PromptPosition);
    }
    let t = Template {
        before: "",
        components: &[
            optional(&[&[Text("tool")]]),
            required(&[&[Text("replacement")]]),
        ],
    };
    assert_eq!(t.validate().unwrap_err().failure, Failure::Program);
}

/// A first prompt typed as the last word needs no `--` before it, as a person
/// types it; its value may not start with a dash, so it cannot become a flag.
/// Control: drop the `arg.starts_with('-')` refusal in `Template::words` and
/// the dash case passes; drop the `ends_line` allowance and the plain case
/// fails.
#[test]
fn a_last_word_prompt_needs_no_guard_but_may_not_start_with_a_dash() {
    let template = Template {
        before: "",
        components: &[
            required(&[&[Text("tool")], &[Text("--name")], &[Slot("name")]]),
            optional(&[&[Slot("prompt")]]),
        ],
    };
    assert_eq!(template.validate(), Ok(()));
    let mut values = Values {
        name: Some("b1"),
        prompt: Some("Read your card."),
        ..Values::default()
    };
    assert_eq!(
        template.words(&values).unwrap(),
        [
            (0, "tool".to_owned()),
            (0, "--name".to_owned()),
            (0, "b1".to_owned()),
            (1, "Read your card.".to_owned()),
        ]
    );
    for dashed in ["-p", "--dangerously-skip-permissions"] {
        values.prompt = Some(dashed);
        assert_eq!(
            template.words(&values).unwrap_err(),
            ArgumentError {
                location: Location::Argument(1, 0),
                failure: Failure::PromptPosition,
            }
        );
    }
    values.prompt = None;
    assert_eq!(template.words(&values).unwrap().len(), 3);
}

#[test]
fn omitted_component_cannot_hide_invalid_declarations() {
    for (word, reason) in [
        (Slot("unknown"), Failure::UnknownSlot),
        (Text("a\0"), Failure::Nul),
    ] {
        let last = [word];
        let words: [Argument<'_>; 2] = [&[Slot("model")], &last];
        let template = Template {
            before: "",
            components: &[required(&[&[Text("tool")]]), optional(&words)],
        };
        assert_eq!(
            template.argv(&Values::default()).unwrap_err().failure,
            reason
        );
    }
}

#[test]
fn mandatory_slots_and_setup_are_validated() {
    let components = [required(&[&[Text("tool")], &[Slot("model")]])];
    let template = Template {
        before: "",
        components: &components,
    };
    assert_eq!(
        template.argv(&Values::default()).unwrap_err().failure,
        Failure::Missing
    );
    for before in ["x\ry", "{prompt}", "x\0"] {
        assert!(Template { before, ..template }.validate().is_err());
    }
}

#[test]
fn limits_charge_value_bytes_and_the_entire_terminated_vector() {
    let setup = " ".repeat(65_537);
    let value = "é".repeat(32_768);
    let fixed: usize = [
        "/bin/sh",
        "-c",
        SCRIPT,
        "hylla-launch",
        &setup,
        "tool",
        &value,
    ]
    .iter()
    .map(|s| s.len() + 1)
    .sum();
    let padding = "x".repeat(262_144 - fixed);
    let values = Values {
        model: Some(&value),
        ..Values::default()
    };
    for (text, fits) in [
        (&padding[..padding.len() - 1], true),
        (padding.as_str(), false),
    ] {
        let literal = [Text(text)];
        let words: [Argument<'_>; 3] = [&[Text("tool")], &[Slot("model")], &literal];
        let t = Template {
            before: &setup,
            components: &[required(&words)],
        };
        let result = t.argv(&values);
        if fits {
            assert!(result.is_ok());
        } else {
            assert_eq!(result.unwrap_err().failure, Failure::TotalSize);
        }
    }
    let over = format!("{value}x");
    let unused = Values {
        board_config: Some(&over),
        ..Values::default()
    };
    let t = Template {
        before: "",
        components: &[required(&[&[Text("tool")]])],
    };
    assert_eq!(t.argv(&unused).unwrap_err().failure, Failure::ValueSize);
}

#[test]
fn check_words_refuses_an_unknown_slot_and_a_nul_at_its_part() {
    let unknown: [Argument<'_>; 2] = [&[Text("--x")], &[Text("--x="), Slot("nope")]];
    assert_eq!(
        check_words(&unknown),
        Err(ArgumentError {
            location: Location::Part(0, 1, 1),
            failure: Failure::UnknownSlot,
        })
    );
    let nul: [Argument<'_>; 1] = [&[Slot("model"), Text("a\0")]];
    assert_eq!(
        check_words(&nul),
        Err(ArgumentError {
            location: Location::Part(0, 0, 1),
            failure: Failure::Nul,
        })
    );
    // A lone component is no whole command: a leading dash, a slot first and
    // an unguarded prompt all pass here and are judged only inside a profile.
    let known: [Argument<'_>; 3] = [&[Text("-v")], &[Slot("prompt")], &[]];
    assert_eq!(check_words(&known), Ok(()));
}
