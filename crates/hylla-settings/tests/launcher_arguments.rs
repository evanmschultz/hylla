use hylla_settings::launcher_arguments::{
    Argument, ArgumentError, Component, Failure, Location,
    Part::{Slot, Text},
    Template, Values, check_words,
};

/// The filled words of `template`, without the place each came from.
fn typed(template: &Template<'_>, values: &Values<'_>) -> Result<Vec<String>, ArgumentError> {
    Ok(template
        .words(values)?
        .into_iter()
        .map(|(_, word)| word)
        .collect())
}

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
fn literal_program_fragments_preserve_the_typed_words() {
    let expected = ["claude", ""];
    for program in [&[Text("claude")][..], &[Text(""), Text("cla"), Text("ude")]] {
        let words: [Argument<'_>; 2] = [program, &[Text("")]];
        let template = Template {
            before: "",
            components: &[required(&words)],
        };
        assert_eq!(typed(&template, &Values::default()).unwrap(), expected);
    }
}

/// A program word with a slot is refused even when its fill spells exactly "claude". Control:
/// drop the all-text guard in `program_of` and the literal start "claude" passes.
#[test]
fn required_program_refuses_a_slot_even_when_it_completes_a_valid_name() {
    let template = Template {
        before: "",
        components: &[required(&[&[Text("claude"), Slot("model")]])],
    };
    let values = Values {
        model: Some(""),
        ..Values::default()
    };
    assert_eq!(
        typed(&template, &values).unwrap_err().failure,
        Failure::Program
    );
}

#[test]
fn author_profile_uses_positional_prompt() {
    let template = Template {
        before: "PROFILE=author",
        components: &[
            required(&[&[Text("codex")]]),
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
        typed(&template, &values).unwrap(),
        ["codex", "--model", "large", "--", "two\nlines",]
    );
}

#[test]
fn review_profile_attaches_prompt_to_literal_option() {
    let template = Template {
        before: "",
        components: &[required(&[
            &[Text("codex")],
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
        typed(&template, &values).unwrap(),
        ["codex", "review", "project files", "--prompt=-notes",]
    );
}

#[test]
fn optional_components_distinguish_empty_from_missing() {
    let template = Template {
        before: "",
        components: &[
            required(&[&[Text("claude")]]),
            optional(&[&[Text("--model")], &[Slot("model")], &[Slot("name")]]),
        ],
    };
    let mut values = Values {
        model: Some(""),
        ..Values::default()
    };
    assert_eq!(typed(&template, &values).unwrap(), ["claude"]);
    values.name = Some("name");
    assert_eq!(
        typed(&template, &values).unwrap(),
        ["claude", "--model", "", "name"]
    );
}

#[test]
fn save_requires_a_literal_guard_that_survives_with_the_prompt() {
    let template = Template {
        before: "",
        components: &[
            required(&[&[Text("claude")]]),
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
            required(&[&[Text("claude")]]),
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
        typed(&implied, &values).unwrap(),
        ["claude", "m", "--", "p", "m"]
    );
    let partial_overlap = Template {
        before: "",
        components: &[
            required(&[&[Text("claude")]]),
            optional(&[&[Slot("model")], &[Slot("name")], &[Text("--")]]),
            optional(&[&[Slot("prompt")], &[Slot("model")]]),
        ],
    };
    assert_eq!(
        typed(&partial_overlap, &values).unwrap_err().failure,
        Failure::PromptPosition
    );
    let together = Template {
        components: &[
            required(&[&[Text("claude")]]),
            optional(&[&[Text("--")], &[Slot("prompt")]]),
        ],
        ..implied
    };
    assert_eq!(typed(&together, &Values::default()).unwrap(), ["claude"]);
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
            &[Text("claude")],
            &[Slot("model")],
            &[Slot("prompt")],
            &[Text("--last")],
        ])],
    };
    assert_eq!(
        typed(&template, &values).unwrap_err().failure,
        Failure::PromptPosition
    );
    for prefix in ["--", "--=", "---p=", "--p_q=", "--é=", "x--p="] {
        let parts = [Text(prefix), Slot("prompt")];
        let words: [Argument<'_>; 3] = [&[Text("claude")], &parts, &[Text("--last")]];
        let t = Template {
            before: "",
            components: &[required(&words)],
        };
        assert_eq!(t.validate().unwrap_err().failure, Failure::PromptPosition);
    }
    for prefix in ["--", "--=", "---p=", "--p_q=", "--é="] {
        let parts = [Text(prefix), Slot("prompt")];
        let words: [Argument<'_>; 2] = [&[Text("claude")], &parts];
        let t = Template {
            before: "",
            components: &[required(&words)],
        };
        assert_eq!(t.validate().unwrap_err().failure, Failure::PromptPosition);
    }
    let t = Template {
        before: "",
        components: &[
            optional(&[&[Text("claude")]]),
            required(&[&[Text("codex")]]),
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
            required(&[
                &[Text("claude")],
                &[Text("--append-system-prompt")],
                &[Slot("name")],
            ]),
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
            (0, "claude".to_owned()),
            (0, "--append-system-prompt".to_owned()),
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
            components: &[required(&[&[Text("claude")]]), optional(&words)],
        };
        assert_eq!(
            typed(&template, &Values::default()).unwrap_err().failure,
            reason
        );
    }
}

#[test]
fn mandatory_slots_and_setup_are_validated() {
    let components = [required(&[&[Text("claude")], &[Slot("model")]])];
    let template = Template {
        before: "",
        components: &components,
    };
    assert_eq!(
        typed(&template, &Values::default()).unwrap_err().failure,
        Failure::Missing
    );
    for before in ["x\ry", "{prompt}", "x\0"] {
        assert!(Template { before, ..template }.validate().is_err());
    }
}

#[test]
fn limits_charge_value_bytes_and_the_whole_typed_line() {
    let setup = format!("A={}", "x".repeat(65_535));
    let value = "é".repeat(32_768);
    let fixed: usize = [setup.as_str(), "claude", value.as_str()]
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
        let words: [Argument<'_>; 3] = [&[Text("claude")], &[Slot("model")], &literal];
        let t = Template {
            before: &setup,
            components: &[required(&words)],
        };
        let result = typed(&t, &values);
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
        components: &[required(&[&[Text("claude")]])],
    };
    assert_eq!(typed(&t, &unused).unwrap_err().failure, Failure::ValueSize);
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

/// The template `claude` with `before` in front of it.
fn before_claude(before: &str) -> Result<(), ArgumentError> {
    Template {
        before,
        components: &[required(&[&[Text("claude")]])],
    }
    .validate()
}

/// The before text is empty or `NAME=value` words joined by single spaces, and a value
/// holds only signs a shell reads as plain text, or starts with `$HOME`. Control: make
/// `check_before` answer `Ok(())` and every refused text passes.
#[test]
fn the_before_text_holds_only_plain_assignments() {
    for good in [
        "",
        "A=1",
        "A=",
        "A=1 B=2",
        "_X9=a.b/c:d,e+f@g-h",
        "H=$HOME",
        "CLAUDE_CONFIG_DIR=$HOME/.claude-hylla CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1 \
         CLAUDE_CODE_AUTO_COMPACT_WINDOW=733000",
    ] {
        assert_eq!(before_claude(good), Ok(()), "{good:?}");
    }
    for bad in [
        "export A=1",
        "eval",
        "A=1 eval",
        ":",
        "cd /tmp",
        "A=1  B=2",
        " A=1",
        "A=1 ",
        "1A=x",
        "=x",
        "A-B=x",
        "A=$(date)",
        "A=`date`",
        "A=$PATH",
        "A=$HOMEX",
        "A=x$HOME",
        "A=a;b",
        "A=a|b",
        "A=a&b",
        "A='x'",
        "A=\"x\"",
        "A=~/x",
        "A=a*b",
        "A=a?b",
        "A=[ab]",
        "A={a,b}",
        "A==b",
        "A=x:=y",
        "A=a\\b",
        "A=a#b",
        "A=b\tC=d",
        "A=1\nB=2",
        "A=é",
    ] {
        assert_eq!(
            before_claude(bad),
            Err(ArgumentError {
                location: Location::Before,
                failure: Failure::SetupText,
            }),
            "{bad:?}"
        );
    }
}

/// The program word is exactly `claude` or `codex`, as literal text: the two programs
/// Hylla knows. Another program, another spelling, a path, a shell word and an empty word
/// are refused. Control: add `"sh"` to `PROGRAMS` and `sh` passes; compare the program
/// word without case and `Claude` passes.
#[test]
fn the_program_word_is_claude_or_codex() {
    for good in ["claude", "codex"] {
        let words: [Argument<'_>; 1] = [&[Text(good)]];
        let template = Template {
            before: "A=1",
            components: &[required(&words)],
        };
        assert_eq!(template.validate(), Ok(()), "{good:?}");
    }
    for bad in [
        "sh",
        "env",
        "Claude",
        "CODEX",
        "/usr/bin/claude",
        "./claude",
        "claude2",
        "",
        "A=1",
        "claude;x",
        "claude ",
        "-claude",
        "eval",
        "exec",
        "tool",
    ] {
        let words: [Argument<'_>; 1] = [&[Text(bad)]];
        let template = Template {
            before: "A=1",
            components: &[required(&words)],
        };
        assert_eq!(
            template.validate(),
            Err(ArgumentError {
                location: Location::Argument(0, 0),
                failure: Failure::Program,
            }),
            "{bad:?}"
        );
    }
}

/// Asserts that `template` is refused for its first prompt's place, at `at`.
fn prompt_refused_at(template: &Template<'_>, at: Location) {
    assert_eq!(
        template.validate(),
        Err(ArgumentError {
            location: at,
            failure: Failure::PromptPosition,
        })
    );
}

/// An unguarded last-word prompt stands right after the value of a flag listed as taking one
/// value for the line's program, both in one place: the shipped order, with the type sentence
/// pair before the prompt, passes. Every unlisted flag, a flag with no value, a dash-led
/// value and a plain word are refused. Control: make `after_one_value_flag` answer `true`
/// and every refused line passes.
#[test]
fn an_unguarded_prompt_follows_the_value_of_a_one_value_flag() {
    let prompt: [Argument<'_>; 1] = [&[Slot("prompt")]];
    let sentence = [Text("Your type is "), Slot("type"), Text(".")];
    let shipped_pair: [Argument<'_>; 2] = [&[Text("--append-system-prompt")], &sentence];
    let shipped = Template {
        before: "",
        components: &[
            required(&[&[Text("claude")]]),
            required(&shipped_pair),
            optional(&prompt),
        ],
    };
    assert_eq!(shipped.validate(), Ok(()));
    let in_one_place = Template {
        before: "",
        components: &[required(&[
            &[Text("claude")],
            &[Text("--append-system-prompt")],
            &[Slot("name")],
            &[Slot("prompt")],
        ])],
    };
    assert_eq!(in_one_place.validate(), Ok(()));

    for flag in [
        "--dangerously-load-development-channels",
        "--mcp-config",
        "--add-dir",
        "--name",
        "--model",
    ] {
        let pair: [Argument<'_>; 2] = [&[Text(flag)], &[Text("server:hylla_board")]];
        let template = Template {
            before: "",
            components: &[
                required(&[&[Text("claude")]]),
                required(&pair),
                optional(&prompt),
            ],
        };
        prompt_refused_at(&template, Location::Argument(2, 0));
    }
    let boolean = Template {
        before: "",
        components: &[
            required(&[&[Text("claude")], &[Text("--strict-mcp-config")]]),
            optional(&prompt),
        ],
    };
    prompt_refused_at(&boolean, Location::Argument(1, 0));
    let split = Template {
        before: "",
        components: &[
            required(&[&[Text("claude")], &[Text("--append-system-prompt")]]),
            required(&[&[Slot("model")]]),
            optional(&prompt),
        ],
    };
    prompt_refused_at(&split, Location::Argument(2, 0));
    let dashed_value = Template {
        before: "",
        components: &[
            required(&[
                &[Text("claude")],
                &[Text("--append-system-prompt")],
                &[Text("-v")],
            ]),
            optional(&prompt),
        ],
    };
    prompt_refused_at(&dashed_value, Location::Argument(1, 0));
    let attached = Template {
        before: "",
        components: &[
            required(&[&[Text("claude")], &[Text("--append-system-prompt=s")]]),
            optional(&prompt),
        ],
    };
    prompt_refused_at(&attached, Location::Argument(1, 0));
    let plain: [Argument<'_>; 3] = [&[Text("claude")], &[Text("x")], &[Slot("prompt")]];
    let after_a_plain_word = Template {
        before: "",
        components: &[required(&plain)],
    };
    prompt_refused_at(&after_a_plain_word, Location::Argument(0, 2));
    for flag in ["--x=a", "-"] {
        let words: [Argument<'_>; 4] = [
            &[Text("claude")],
            &[Text(flag)],
            &[Text("b")],
            &[Slot("prompt")],
        ];
        let after_no_flag = Template {
            before: "",
            components: &[required(&words)],
        };
        prompt_refused_at(&after_no_flag, Location::Argument(0, 3));
    }
}

/// Refusal control: a flag that may take several values, here `--inputs`, is on no list, so
/// a bare prompt after its value could be read as one more value and is refused; the same
/// line with a literal `--` before the prompt is accepted. Control: make `one_value_flag`
/// answer `true` for every literal dash-led word and the bare line passes.
#[test]
fn a_bare_prompt_after_an_unlisted_flag_is_refused_and_a_guard_lets_it_stand() {
    let bare: [Argument<'_>; 4] = [
        &[Text("claude")],
        &[Text("--inputs")],
        &[Text("notes.txt")],
        &[Slot("prompt")],
    ];
    let template = Template {
        before: "",
        components: &[required(&bare)],
    };
    prompt_refused_at(&template, Location::Argument(0, 3));
    let guarded: [Argument<'_>; 5] = [
        &[Text("claude")],
        &[Text("--inputs")],
        &[Text("notes.txt")],
        &[Text("--")],
        &[Slot("prompt")],
    ];
    let template = Template {
        before: "",
        components: &[required(&guarded)],
    };
    assert_eq!(template.validate(), Ok(()));
}

/// Positive control: the listed pair `claude`, `--append-system-prompt`, then its value and
/// the bare prompt, is accepted and fills as typed. Control: drop that pair from
/// `ONE_VALUE_FLAGS` and this line is refused.
#[test]
fn a_bare_prompt_after_a_listed_pair_is_accepted() {
    let words: [Argument<'_>; 4] = [
        &[Text("claude")],
        &[Text("--append-system-prompt")],
        &[Text("Be brief.")],
        &[Slot("prompt")],
    ];
    let template = Template {
        before: "",
        components: &[required(&words)],
    };
    let values = Values {
        prompt: Some("Read your card."),
        ..Values::default()
    };
    assert_eq!(
        typed(&template, &values).unwrap(),
        [
            "claude",
            "--append-system-prompt",
            "Be brief.",
            "Read your card."
        ]
    );
}

/// Pair control: a flag listed for `claude` gives nothing to `codex`, so the same words run
/// by `codex` with the bare prompt after the value are refused. Control: make
/// `one_value_flag` match the flag alone, not the program and the flag, and this passes.
#[test]
fn a_flag_listed_for_claude_gives_nothing_to_codex() {
    let words: [Argument<'_>; 4] = [
        &[Text("codex")],
        &[Text("--append-system-prompt")],
        &[Text("Be brief.")],
        &[Slot("prompt")],
    ];
    let template = Template {
        before: "",
        components: &[required(&words)],
    };
    prompt_refused_at(&template, Location::Argument(0, 3));
}

/// A place that every fill keeps, here one with no slot, ends the left neighbour check:
/// the place before it is not read. Control: drop the `*mask & !present == 0` stop in
/// `after_one_value_flag` and the walk reads the boolean flag before it and refuses.
#[test]
fn a_place_every_fill_keeps_ends_the_left_neighbour_check() {
    let prompt: [Argument<'_>; 1] = [&[Slot("prompt")]];
    let fixed_pair: [Argument<'_>; 2] = [&[Text("--append-system-prompt")], &[Text("fixed")]];
    let template = Template {
        before: "",
        components: &[
            required(&[&[Text("claude")], &[Text("--strict")]]),
            optional(&fixed_pair),
            optional(&prompt),
        ],
    };
    assert_eq!(template.validate(), Ok(()));
}

/// A place that a fill may leave out is no safe left neighbour on its own: the place
/// before it is read too. Control: make `after_one_value_flag` stop at the first place
/// with words, and the second line passes.
#[test]
fn a_place_that_may_be_left_out_does_not_end_the_left_neighbour_check() {
    let prompt: [Argument<'_>; 1] = [&[Slot("prompt")]];
    let model: [Argument<'_>; 2] = [&[Text("--append-system-prompt")], &[Slot("model")]];
    let after_listed = Template {
        before: "",
        components: &[
            required(&[
                &[Text("claude")],
                &[Text("--append-system-prompt")],
                &[Slot("name")],
            ]),
            optional(&model),
            optional(&prompt),
        ],
    };
    assert_eq!(after_listed.validate(), Ok(()));
    let after_board = Template {
        before: "",
        components: &[
            required(&[
                &[Text("claude")],
                &[Text("--mcp-config")],
                &[Slot("board_config")],
            ]),
            optional(&model),
            optional(&prompt),
        ],
    };
    assert_eq!(
        after_board.validate(),
        Err(ArgumentError {
            location: Location::Argument(2, 0),
            failure: Failure::PromptPosition,
        })
    );
}

/// A last word of several slots whose first value starts with a dash is refused: the
/// filled word would read as a flag. Control: drop the `arg.starts_with('-')` refusal in
/// `Template::words` and the dash-led fill passes.
#[test]
fn a_last_word_of_several_slots_led_by_a_dashed_value_is_refused() {
    let last = [Slot("name"), Slot("prompt")];
    let words: [Argument<'_>; 1] = [&last];
    let template = Template {
        before: "",
        components: &[
            required(&[
                &[Text("claude")],
                &[Text("--append-system-prompt")],
                &[Text("s")],
            ]),
            optional(&words),
        ],
    };
    let mut values = Values {
        name: Some("-n"),
        prompt: Some("hi"),
        ..Values::default()
    };
    assert_eq!(
        template.words(&values).unwrap_err(),
        ArgumentError {
            location: Location::Argument(1, 0),
            failure: Failure::PromptPosition,
        }
    );
    values.name = Some("n");
    assert_eq!(
        typed(&template, &values).unwrap(),
        ["claude", "--append-system-prompt", "s", "nhi"]
    );
}

/// A `--` that comes from a value is no guard: a dash-led last prompt after it is still
/// refused. Control: let `Template::words` count a filled `--` as the guard and the
/// dash-led prompt passes.
#[test]
fn a_data_guard_does_not_let_a_dash_led_last_prompt_through() {
    let prompt: [Argument<'_>; 1] = [&[Slot("prompt")]];
    let template = Template {
        before: "",
        components: &[
            required(&[
                &[Text("claude")],
                &[Text("--append-system-prompt")],
                &[Slot("model")],
            ]),
            optional(&prompt),
        ],
    };
    let mut values = Values {
        model: Some("--"),
        prompt: Some("-p"),
        ..Values::default()
    };
    assert_eq!(
        template.words(&values).unwrap_err(),
        ArgumentError {
            location: Location::Argument(1, 0),
            failure: Failure::PromptPosition,
        }
    );
    values.prompt = Some("p");
    assert_eq!(
        typed(&template, &values).unwrap(),
        ["claude", "--append-system-prompt", "--", "p"]
    );
}

/// An empty prompt is a value: its place stays as one empty last word, while a missing
/// prompt leaves the place out. Control: treat an empty value as missing in the optional
/// check of `Template::words` and the empty word goes.
#[test]
fn an_empty_prompt_stays_as_an_empty_last_word() {
    let prompt: [Argument<'_>; 1] = [&[Slot("prompt")]];
    let template = Template {
        before: "",
        components: &[
            required(&[
                &[Text("claude")],
                &[Text("--append-system-prompt")],
                &[Slot("name")],
            ]),
            optional(&prompt),
        ],
    };
    let mut values = Values {
        name: Some("b1"),
        prompt: Some(""),
        ..Values::default()
    };
    assert_eq!(
        typed(&template, &values).unwrap(),
        ["claude", "--append-system-prompt", "b1", ""]
    );
    values.prompt = None;
    assert_eq!(
        typed(&template, &values).unwrap(),
        ["claude", "--append-system-prompt", "b1"]
    );
}

/// Extra words go at the first word of what guards the prompt. A `--flag={prompt}` word has
/// no guard, so the place is the prompt word itself; a `--` before a listed flag pair wins
/// over the flag. Control: in `Template::fill`, change `.unwrap_or(here)` to
/// `.unwrap_or(0)`, or `first_separator.or(flag)` to `flag.or(first_separator)`, and this
/// fails.
#[test]
fn extra_words_go_at_the_first_word_of_the_prompt_guard() {
    let values = Values {
        prompt: Some("go"),
        ..Values::default()
    };
    let attached = Template {
        before: "",
        components: &[required(&[
            &[Text("codex")],
            &[Text("--x="), Slot("prompt")],
            &[Text("--last")],
        ])],
    };
    assert_eq!(attached.fill(&values).unwrap().extra_at, Some(1));

    let both = Template {
        before: "",
        components: &[required(&[
            &[Text("claude")],
            &[Text("--")],
            &[Text("--append-system-prompt")],
            &[Text("v")],
            &[Slot("prompt")],
        ])],
    };
    assert_eq!(both.fill(&values).unwrap().extra_at, Some(1));
}

/// A first place may hold wrapper words before its program word: one, a literal word in
/// fragments, two in order, or names that hold each sign a wrapper may hold and start with
/// `_` or a digit. The fill gives every word in order and says how many are wrappers.
///
/// Red: in `Template::leading_wrappers`, change `.take_while(|word| wrapper_word(word))` to
/// `.take_while(|_| false)`. Also red: change `WRAPPER_SIGNS` to `b""`, or in
/// `wrapper_word` change `is_some_and(word_byte)` to
/// `is_some_and(|b| b.is_ascii_alphabetic())`.
#[test]
fn a_first_place_may_hold_wrapper_words_before_its_program() {
    let one: [Argument<'_>; 3] = [&[Text("ful")], &[Text("claude")], &[Text("--x")]];
    let fragments: [Argument<'_>; 2] = [&[Text("f"), Text("ul")], &[Text("codex")]];
    let two: [Argument<'_>; 4] = [
        &[Text("ful")],
        &[Text("ocx")],
        &[Text("claude")],
        &[Text("--x")],
    ];
    let signs: [Argument<'_>; 6] = [
        &[Text("a.b")],
        &[Text("x-y")],
        &[Text("g++")],
        &[Text("_w")],
        &[Text("1w")],
        &[Text("codex")],
    ];
    let cases: [(&[Argument<'_>], usize, &[&str]); 4] = [
        (&one, 1, &["ful", "claude", "--x"]),
        (&fragments, 1, &["ful", "codex"]),
        (&two, 2, &["ful", "ocx", "claude", "--x"]),
        (&signs, 5, &["a.b", "x-y", "g++", "_w", "1w", "codex"]),
    ];
    for (words, wrappers, line) in cases {
        let template = Template {
            before: "A=1",
            components: &[required(words)],
        };
        assert_eq!(template.validate(), Ok(()), "{line:?}");
        assert_eq!(template.wrappers(), wrappers, "{line:?}");
        let filled = template.fill(&Values::default()).unwrap();
        assert_eq!(filled.wrappers, wrappers, "{line:?}");
        assert_eq!(typed(&template, &Values::default()).unwrap(), line);
    }
}

/// A word before the program word is a wrapper only when it is a plain program name, as
/// literal text: a word with a slot, a path, a flag, a word led by a dot and an empty word are
/// refused with the program failure. So is a first place of plain names with no program word
/// after them, alone or before a word that is not one.
///
/// Red: in `wrapper_word`, change `bytes.next().is_some_and(word_byte) && bytes.all(plain)` to
/// `bytes.next().is_some()`. Also red: there, drop
/// `!word.iter().all(|part| matches!(part, Part::Text(_))) ||`.
#[test]
fn a_word_before_the_program_must_be_a_plain_program_name() {
    let claude: Argument<'_> = &[Text("claude")];
    let slotted: Argument<'_> = &[Text("ful"), Slot("model")];
    let cases: [[Argument<'_>; 2]; 9] = [
        [slotted, claude],
        [&[Text("f/ul")], claude],
        [&[Text("-x")], claude],
        [&[Text(".x")], claude],
        [&[Text("")], claude],
        [&[Text("ful x")], claude],
        [&[Text("ful")], &[Text("ocx")]],
        [&[Text("ful")], &[Text("Claude")]],
        [&[Text("ful")], &[Text("/usr/bin/claude")]],
    ];
    for words in &cases {
        let template = Template {
            before: "A=1",
            components: &[required(words)],
        };
        assert_eq!(
            template.validate(),
            Err(ArgumentError {
                location: Location::Argument(0, 0),
                failure: Failure::Program,
            })
        );
        assert_eq!(template.wrappers(), 0);
    }
}

/// Behind a wrapper the program keeps its prompt guard: a last prompt right after the value of
/// `--append-system-prompt` is accepted, as for `claude` alone, and the place for extra words
/// moves by the wrapper count.
///
/// Red: in `Template::program_at`, change
/// `let program = words.get(wrappers).copied().and_then(program_of)?;` to
/// `let program = words.get(wrappers).copied().and_then(program_of).map(|_| "ful")?;`.
#[test]
fn a_wrapped_line_keeps_its_programs_prompt_guard() {
    let values = Values {
        prompt: Some("go"),
        ..Values::default()
    };
    let plain: [Argument<'_>; 4] = [
        &[Text("claude")],
        &[Text("--append-system-prompt")],
        &[Text("v")],
        &[Slot("prompt")],
    ];
    let wrapped: [Argument<'_>; 5] = [
        &[Text("ful")],
        &[Text("claude")],
        &[Text("--append-system-prompt")],
        &[Text("v")],
        &[Slot("prompt")],
    ];
    let alone = Template {
        before: "",
        components: &[required(&plain)],
    };
    let behind = Template {
        before: "",
        components: &[required(&wrapped)],
    };
    assert_eq!(behind.validate(), Ok(()));
    assert_eq!(alone.fill(&values).unwrap().extra_at, Some(1));
    assert_eq!(behind.fill(&values).unwrap().extra_at, Some(2));
    assert_eq!(
        typed(&behind, &values).unwrap(),
        ["ful", "claude", "--append-system-prompt", "v", "go"]
    );
}
