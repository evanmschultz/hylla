//! Throwaway probe: what the parser actually mints per declared language.

use camino::Utf8PathBuf;
use hylla_ingest::FileParser;

const FIXTURES: &[(&str, &str)] = &[
    (
        "lib.rs",
        r#"
pub const LIMIT: usize = 4;
pub static NAME: &str = "hylla";
pub type Alias = usize;
pub union U { a: usize }
pub struct Holder { pub field: usize }
pub enum Choice { One, Two }
pub trait Speak { fn speak(&self) -> usize; }
impl Speak for Holder { fn speak(&self) -> usize { self.field } }
pub mod inner { pub fn nested() -> usize { 1 } }
unsafe extern "C" { pub fn ext(); }
pub fn free() -> usize { LIMIT }
macro_rules! shout { () => { 1 }; }
"#,
    ),
    (
        "sample.py",
        r#"
class Holder:
    def speak(self):
        return 1


def free():
    return 2
"#,
    ),
    (
        "sample.go",
        r#"
package main

type Holder struct{ Field int }

type Speaker interface {
	Speak() int
}

func (h Holder) Speak() int { return h.Field }

func Free() int { return 1 }
"#,
    ),
    (
        "sample.ts",
        r#"
export type Alias = number;
export enum Choice { One, Two }
export interface Speaker { speak(): number; readonly n: number; new (x: number): Speaker; }
export abstract class Base { abstract speak(): number; static { Base.n = 1; } static n = 0; }
export class Holder extends Base { speak(): number { return 1; } }
export function free(): number { return 1; }
export const arrow = (): number => 2;
export const expr = function (): number { return 3; };
export function* gen(): Generator<number> { yield 1; }
export declare function decl(): number;
namespace Inner { export const x = 1; }
declare module "m" { const y: number; }
"#,
    ),
    (
        "sample.tsx",
        r#"
export function View(): JSX.Element { return <div />; }
export class C { m(): number { return 1; } }
"#,
    ),
    (
        "sample.js",
        r#"
export class Holder { speak() { return 1; } static { Holder.n = 1; } }
export function free() { return 1; }
export const arrow = () => 2;
export const expr = function () { return 3; };
export function* gen() { yield 1; }
"#,
    ),
    (
        "sample.css",
        r#"
.a { color: red; }
.b { color: blue; }
"#,
    ),
    (
        "config.toml",
        r#"
bare = 1

[table]
inner = "value"
"#,
    ),
    ("data.json", r#"{ "outer": { "inner": 1 }, "other": 2 }"#),
    ("page.html", "<html><body><p>hi</p></body></html>\n"),
    ("doc.xml", "<root><child>hi</child></root>\n"),
    ("conf.yaml", "outer:\n  inner: 1\nother: 2\n"),
    (
        "README.md",
        "# Title\n\nbody text\n\n## Section\n\n- item one\n- item two\n\n[ref]: http://example.com\n",
    ),
    ("notes", "first line\nsecond line\n"),
];

#[test]
fn probe_minted_kinds() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
    let parser = FileParser::new();
    for (name, body) in FIXTURES {
        let path = root.join(name);
        std::fs::write(&path, body).expect("write");
        let parsed = parser
            .parse_file(&path)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut kinds: Vec<&str> = parsed.blocks.iter().map(|b| b.kind.as_str()).collect();
        kinds.sort_unstable();
        kinds.dedup();
        println!(
            "PROBE lang={lang} file={name} kinds={kinds:?}",
            lang = parsed.lang.name()
        );
    }
}
