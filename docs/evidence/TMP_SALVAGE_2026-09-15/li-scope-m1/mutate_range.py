import pathlib, sys

p = pathlib.Path("/tmp/li-scope-m1/ws/crates/hylla-ingest/src/parser.rs")
s = p.read_text()
anchor = "            .map(|block| {\n                let start_col = byte_col(&src, block.start_byte);"
if s.count(anchor) != 1:
    sys.exit(f"anchor count {s.count(anchor)} != 1")
# Range mutant: shrink EVERY bage block by one trailing byte BEFORE both the
# locator and the content slice read it (drops a decl's closing brace).
mutant = (
    "            .map(|mut block| {\n"
    "                if block.end_byte > block.start_byte + 1 { block.end_byte -= 1; }\n"
    "                let start_col = byte_col(&src, block.start_byte);"
)
p.write_text(s.replace(anchor, mutant))
print("MUTATED 1 site")
