# EV-3m — CORRECTION. The concern is real, and my earlier description of it was wrong.

**SUPERSEDES `docs/evidence/EV_3M_RULING.md`, which framed this as a policy question about whether QA
should review unfinished work.** That is not what the droplet is about, and the developer's objection
to that framing was correct: reading does not disturb writing, agents read graphs through Hylla MCP,
and reading a partially built graph harms nobody. Had the question been what I said it was, the answer
would have been "this is not a problem."

## What the droplet actually says, from its own record

`VersionPin` parses `snapshot:<i64>` with **NO BAND VALIDATION**
(`crates/hylla-mcp/src/authority.rs` ~:51-63). `resolve_pin` passes the value through verbatim
(`authority_gate.rs` ~:176). GDD working states are scaled i64 (`N*SCALE+seq`, SCALE ~10^6), so a pin
of `snapshot:1000001` IS `working(1,1)`. It becomes `BoundedRead.at = At(working(1,1))` (~:157-161),
and `hylla_read_node` (`tools/read.rs` ~:129) plus the link tools (`tools/link.rs` ~:190, ~:216)
return another session's in-flight state.

The property had an enforcer and lost it: `EV-3d` correctly deleted `read_node_at`'s Rust-side band
test because storage owns the band rule, but the docstring it removed stated a PRODUCT property — *a
bound read must never surface another session's in-flight keystrokes* — and nothing replaced it.

## Why this is a different KIND of problem than I described

**It is a bounds escape in the authority model, not a preference about work-in-progress reads.**
HYLLA §1 is explicit that the boundary IS the pinned argument: *"policies pin branch +
snapshot/version bounds as fixed tool args, so agents structurally cannot read OR write other
branches."* An agent whose lagom policy pins it to committed state can reach working state by
ARITHMETIC on the pin value. If a pin can be crafted past its own bound, the pin is not a bound, and
the sentence above is describing something the code does not do.

The developer's own observation sharpens rather than dissolves this: agents read through the Hylla MCP
surface, and `hylla_read_node` and the link tools are exactly where the escape lands.

## What is actually owed, and what is NOT

OWED: band validation where the pin is parsed, so a committed-band policy cannot resolve to a
working-band row. The fix belongs at the parse/resolve boundary — the point that claims to enforce the
bound — not spread across each tool.

NOT OWED, and the earlier ruling wrongly implied both: a policy debate about whether readers may see
work in progress, and any branch-discipline requirement. Those were my framing, not the droplet's.
**The roadmap "look in" capability the developer described is unaffected and remains wanted** — being
able to deliberately inspect an in-flight session is a FEATURE someone may declare. This is about an
agent reaching that state WITHOUT it being declared, which is the opposite case.

*Falsifiable: a bounded read policy pinned to a committed snapshot that resolves to a working-band row
after this lands; band validation implemented per-tool rather than at the pin boundary.*
