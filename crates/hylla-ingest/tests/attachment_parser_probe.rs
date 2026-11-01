use bage::inspect;
use bage::parser::{Adapter, Node};
use camino::Utf8Path;
use hylla_ingest::FileParser;

struct Fixture {
    path: &'static str,
    source: &'static str,
    attachments: &'static [&'static str],
    declarations: &'static [&'static str],
}

const FIXTURES: &[Fixture] = &[
    Fixture {
        path: "stacked.py",
        source: "@register(\"handle\")\r\n@trace(level=2)\r\ndef handle():\r\n    return \"é\"\r\n\r\n@register(\"Box\")\r\n@trace(level=3)\r\nclass Box:\r\n    pass\r\n\r\ndef plain():\r\n    return 0\r\n",
        attachments: &[
            "@register(\"handle\")",
            "@trace(level=2)",
            "@register(\"Box\")",
            "@trace(level=3)",
        ],
        declarations: &[
            "def handle():\r\n    return \"é\"",
            "class Box:\r\n    pass",
            "def plain():\r\n    return 0",
        ],
    },
    Fixture {
        path: "doc_attribute_body.rs",
        source: "/// Returns the next value.\n#[inline]\n#[must_use]\npub fn next_value() -> u32 { 1 }\n\nfn plain() {}\n",
        attachments: &["/// Returns the next value.", "#[inline]", "#[must_use]"],
        declarations: &["pub fn next_value() -> u32 { 1 }", "fn plain() {}"],
    },
    Fixture {
        path: "attribute_doc_attribute_body.rs",
        source: "#[inline]\n/// Returns the next value.\n#[must_use]\npub fn next_value() -> u32 { 1 }\n\nfn plain() {}\n",
        attachments: &["#[inline]", "/// Returns the next value.", "#[must_use]"],
        declarations: &["pub fn next_value() -> u32 { 1 }", "fn plain() {}"],
    },
    Fixture {
        path: "attribute_trivia.rs",
        source: "#[inline]\n// ordinary é comment\n\n#[must_use]\n/* another ordinary comment */\n\npub fn bridged() -> u32 { 1 }\n\nfn plain() {}\n",
        attachments: &["#[inline]", "#[must_use]"],
        declarations: &["pub fn bridged() -> u32 { 1 }", "fn plain() {}"],
    },
    Fixture {
        path: "inner_scope.rs",
        source: "#![allow(dead_code)]\nmod nested {\n    #![allow(unused_variables)]\n    fn scoped() {\n        #![allow(unused_mut)]\n        let mut value = 1;\n    }\n    fn plain() {}\n}\nfn outside() {}\n",
        attachments: &[
            "#![allow(dead_code)]",
            "#![allow(unused_variables)]",
            "#![allow(unused_mut)]",
        ],
        declarations: &["fn plain() {}", "fn outside() {}"],
    },
    Fixture {
        path: "Modifiers.java",
        source: "class Modifiers {\n    public @Deprecated static int value() { return 1; }\n    public static int plain() { return 0; }\n}\n",
        attachments: &["@Deprecated"],
        declarations: &[
            "public @Deprecated static int value() { return 1; }",
            "public static int plain() { return 0; }",
        ],
    },
    Fixture {
        path: "member.ts",
        source: "class C {\n    @logged\n    value(): number { return 1; }\n    plain(): number { return 0; }\n}\n",
        attachments: &["@logged"],
        declarations: &[
            "value(): number { return 1; }",
            "plain(): number { return 0; }",
        ],
    },
];

fn literal_span(source: &str, literal: &str) -> std::ops::Range<usize> {
    let mut matches = source.match_indices(literal);
    let (start, _) = matches.next().expect("fixture literal must exist");
    assert!(
        matches.next().is_none(),
        "ambiguous fixture literal {literal:?}"
    );
    start..start + literal.len()
}

fn syntax_slice<'a>(fixture: &Fixture, source: &'a str, node: &Node) -> &'a str {
    assert!(
        node.start_byte <= node.end_byte,
        "{}: {}",
        fixture.path,
        node.kind
    );
    source
        .get(node.start_byte..node.end_byte)
        .unwrap_or_else(|| {
            panic!(
                "{}: {} invalid UTF-8 byte range {}..{}",
                fixture.path, node.kind, node.start_byte, node.end_byte
            )
        })
}

fn attachment_kind(kind: &str) -> bool {
    kind.contains("decorator") || kind.contains("attribute") || kind.contains("annotation")
}

fn declaration_kind(kind: &str) -> bool {
    kind.contains("function") || kind.contains("method") || kind.contains("class")
}

fn visit(
    fixture: &Fixture,
    node: &Node,
    parent: Option<&Node>,
    parent_path: &str,
    counts: &mut [usize; 2],
) {
    let slice = syntax_slice(fixture, fixture.source, node);
    assert_ne!(node.kind, "ERROR", "{}: {slice:?}", fixture.path);
    assert!(
        !node.missing,
        "{}: missing {} at {}",
        fixture.path, node.kind, node.start_byte
    );
    if let Some(parent) = parent {
        assert!(
            parent.start_byte <= node.start_byte && node.end_byte <= parent.end_byte,
            "{}: {} outside {}",
            fixture.path,
            node.kind,
            parent.kind
        );
    }
    if node.named {
        counts[0] += usize::from(attachment_kind(&node.kind));
        counts[1] += usize::from(declaration_kind(&node.kind));
        let relevant = attachment_kind(&node.kind)
            || declaration_kind(&node.kind)
            || node.kind.contains("comment")
            || node.kind == "modifiers"
            || node.kind == "mod_item"
            || node.kind == "block"
            || node.kind == "declaration_list";
        if relevant {
            println!(
                "syntax fixture={} kind={} start={} end={} parent={} slice={:?}",
                fixture.path, node.kind, node.start_byte, node.end_byte, parent_path, slice
            );
        }
    }
    let path = if parent_path.is_empty() {
        format!("{}[{}..{}]", node.kind, node.start_byte, node.end_byte)
    } else {
        format!(
            "{parent_path}/{}[{}..{}]",
            node.kind, node.start_byte, node.end_byte
        )
    };
    for child in &node.children {
        visit(fixture, child, Some(node), &path, counts);
    }
}

fn has_attachment_literal(node: &Node, source: &str, literal: &str) -> bool {
    let relevant = attachment_kind(&node.kind) || node.kind.contains("comment");
    (node.named
        && relevant
        && source
            .get(node.start_byte..node.end_byte)
            .is_some_and(|text| text.trim_end() == literal))
        || node
            .children
            .iter()
            .any(|child| has_attachment_literal(child, source, literal))
}

#[test]
fn attachment_parser_probe_raw_syntax_ranges() {
    let adapter = Adapter::new();
    for fixture in FIXTURES {
        for (role, literals) in [
            ("attachment", fixture.attachments),
            ("declaration", fixture.declarations),
        ] {
            for literal in literals {
                let span = literal_span(fixture.source, literal);
                assert_eq!(&fixture.source[span.clone()], *literal);
                println!(
                    "literal fixture={} role={} start={} end={} slice={:?}",
                    fixture.path, role, span.start, span.end, literal
                );
            }
        }
        let opened = inspect::open_bytes(&adapter, fixture.path, fixture.source.as_bytes())
            .unwrap_or_else(|error| panic!("{}: {error}", fixture.path));
        assert_ne!(
            opened.lang,
            bage::parser::Lang::Text,
            "{}: fallback",
            fixture.path
        );
        let mut counts = [0, 0];
        visit(fixture, &opened.tree.root, None, "", &mut counts);
        assert!(
            counts[0] > 0,
            "{}: no attachment syntax found",
            fixture.path
        );
        assert!(
            counts[1] > 0,
            "{}: no declaration syntax found",
            fixture.path
        );
        for literal in fixture.attachments {
            assert!(
                has_attachment_literal(&opened.tree.root, fixture.source, literal),
                "{}: no exact attachment/comment syntax for {literal:?}",
                fixture.path,
            );
        }
    }
}

#[test]
fn attachment_parser_probe_parsed_block_ranges() {
    let parser = FileParser::new();
    for fixture in FIXTURES {
        let parsed = parser
            .parse_bytes(Utf8Path::new(fixture.path), fixture.source.as_bytes())
            .unwrap_or_else(|error| panic!("{}: {error}", fixture.path));
        assert_eq!(parsed.content.as_deref(), Some(fixture.source));
        assert!(
            !parsed.blocks.is_empty(),
            "{}: no parsed blocks",
            fixture.path
        );
        for (index, block) in parsed.blocks.iter().enumerate() {
            let start = usize::try_from(block.locator.start_byte).expect("start fits usize");
            let end = usize::try_from(block.locator.end_byte).expect("end fits usize");
            let slice = fixture
                .source
                .get(start..end)
                .expect("in-bounds UTF-8 block");
            assert!(
                !slice.is_empty(),
                "{}: empty block {}",
                fixture.path,
                block.kind
            );
            assert_eq!(block.content.as_deref(), Some(slice));
            // Containment candidates are observations, not an attachment ownership rule.
            let containers: Vec<_> = parsed
                .blocks
                .iter()
                .enumerate()
                .filter_map(|(other, candidate)| {
                    let loc = &candidate.locator;
                    (other != index
                        && loc.start_byte <= block.locator.start_byte
                        && block.locator.end_byte <= loc.end_byte)
                        .then_some(other)
                })
                .collect();
            println!(
                "block fixture={} index={} kind={} name={:?} start={} end={} parent_candidates={:?} slice={:?}",
                fixture.path, index, block.kind, block.name, start, end, containers, slice
            );
        }
        for declaration in fixture.declarations {
            let span = literal_span(fixture.source, declaration);
            assert!(
                parsed.blocks.iter().any(|block| {
                    let start =
                        usize::try_from(block.locator.start_byte).expect("start fits usize");
                    let end = usize::try_from(block.locator.end_byte).expect("end fits usize");
                    let text = fixture
                        .source
                        .get(start..end)
                        .expect("checked declaration range");
                    start <= span.start
                        && span.end <= end
                        && text.trim_end().ends_with(declaration)
                        && declaration_kind(&block.kind)
                        && (declaration.starts_with("class ") == block.kind.contains("class"))
                }),
                "{}: no declaration block covers {declaration:?}",
                fixture.path
            );
        }
        for gap in &parsed.gaps {
            let start = usize::try_from(gap.locator.start_byte).expect("gap start fits usize");
            let end = usize::try_from(gap.locator.end_byte).expect("gap end fits usize");
            let slice = fixture.source.get(start..end).expect("in-bounds UTF-8 gap");
            assert_eq!(gap.content.as_deref(), Some(slice));
            println!(
                "gap fixture={} start={} end={} parent={:?} slice={:?}",
                fixture.path, start, end, gap.parent, slice
            );
        }
    }
}
