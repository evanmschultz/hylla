# Security Policy

## Reporting a vulnerability

Report it privately on GitHub: open the repository's **Security** tab and choose **Report a
vulnerability**. Do not open a public issue. Include:

1. What the issue is and what it lets an attacker do.
2. Steps to reproduce (a small PoC is great).
3. Hylla version, OS, and architecture.

You'll get an acknowledgment within a few days. Credit in release notes unless you prefer to
stay anonymous.

## Supported versions

Pre-1.0: only the latest release receives security fixes.

## In scope

- The Rust workspace (`crates/`): storage, ingest, MCP surface, GDD edit leg, LLM adapters,
  workflow engine and its sandboxed hook runtime.
- The Tauri app (`app/src-tauri/` and its IPC surface).
- Prompt-injection paths: anything that lets corpus content escape the ⟪HYLLA_DATA⟫ fence or
  steer an agent's tool calls.
- The harness-runner isolation boundary (a spawned agent reading config/MCP servers it was not
  given, escaping its lagom-pinned branch/snapshot bounds, bypassing the built-in-tool/git
  deny, or reaching files outside the GDD MCP surface).

## Not in scope

- Bugs in upstream dependencies (bage, SQLite/rusqlite, rmcp, pdfium, tauri, rquickjs) — report those
  upstream; tell us too if Hylla's usage makes them exploitable.
- Vulnerabilities in the external agent harnesses themselves (Claude Code, or any other you declare).
- Issues requiring an already-compromised machine or user account.

## What we do to keep things safe

- The hosted merge gate (`.github/workflows/hosted-gate.yml`): clippy `-D warnings`, the tests a
  change reaches, against real storage. The 70% coverage floor is NOT a hard gate locally:
  `cargo xtask coverage` runs it, and when `cargo-llvm-cov` is absent it degrades to a reported
  SKIP (`coverage()` in `xtask/src/main.rs`). The nightly `.github/workflows/coverage.yml` IS
  blocking where it runs.
- No behavioral mocks in storage tests — real embedded SQLite, real parsing.
- Workflow hooks run in a capability-scoped, no-JIT JS sandbox (no fs/net/env; ops, memory, and
  time limits).
> **⚠ STATUS OF THE FOUR BULLETS BELOW (2026-08-07, stated rather than implied).** They describe
> Hylla's **shipped default profile and its DESIGN**, not proven runtime behaviour. `hylla-harness`
> and `hylla-workflow` — the crates that would enforce them — currently have **ZERO production
> callers**, so none of these properties is reachable or canary-proven today. They are written here
> as intent; treat any of them as a guarantee only once the isolation canary is green: a
> real-binary test that plants sentinel strings in every context source (user and project memory,
> skills, hooks, output styles) and proves none reaches the spawned agent. We would rather understate a security property than publish one we cannot demonstrate.

- Our shipped default profile runs spawned agents headless in isolated directories with generated
  settings and gate-kept MCP servers. **Caveat: `--settings` MERGES rather than replaces, so keys
  the generated file omits still inherit from user/project scope — "their own settings" is a
  target, not a proven property.** Isolation is our default workflow, tested to prove it hardens;
  it is not policy Hylla imposes. Users may run agents wherever they choose.
- Lagom gating is dual-purpose by design: context minimality (everything the agent needs) AND
  authority gating (structurally nothing more — reads included). Orchestrators/users minting
  policies correctly IS the security model. **Designed; the gate (`hylla-harness/src/gate.rs`) is
  not yet reached by any production call path.**
- Our shipped default profile routes file access through the gated GDD MCP, with `hylla_gdd_commit`
  as the commit surface. **Deny-by-name is NOT a capability boundary** — a measured bypass showed a
  shell-executing tool surviving a `Read,Bash,Grep,Glob` denylist. **What actually ships today is a
  DENYLIST** (`crates/hylla-harness/src/adapters/claude.rs:38,88`;
  `adapters/omp.rs:60`), which is deliberate and serves CONTEXT MINIMALITY — keeping tools out of an
  agent's context window — **not** authority.
  **Claude Code is the only harness MVP supports; the omp adapter is unproven code, named here
  only for its limit.**
  **The context-minimality benefit is CLAUDE-ONLY.** `adapters/omp.rs:52-58`: omp offers no per-tool
  disable, so its denied tools **STAY ADVERTISED** to the model and fail closed at the approval gate.
  On omp the denylist removes nothing from context, and a removal declaration is unenforceable there
  and must fail loud rather than pretend. The authority boundary is the lagom seal plus
  pinned-argument policy, and it is **designed, not yet demonstrated** — see the status note above.
  Dirty-git-tree ingest is a typed reject by default (explicit `allow_dirty` override) — the
  declare-and-enforce shape we want everywhere.
  **REMOVED as an outward claim: an optional `hylla gdd install-hooks` pre-commit guard.** It has
  **zero bytes of implementation** (`rg -in 'install.hook|install_hooks|hooksPath' crates/`
  → no matches) and is filed as roadmap RM16 in `docs/DEFERRED.md`. A security policy must state only
  what exists. **Note the pattern is deliberately narrow: adding `pre-commit` to it returns 8 hits of
  ordinary prose in `crates/hylla-mcp/src/tools/gdd.rs` and would contradict the sentence it is cited
  to support. A reproducible claim whose command does not reproduce breaks the evidence rule
  (constitution rule `shared-distinguish-claims-proof-and-inference`).**
- Branch confinement: lagom policies pin branch + snapshot/version bounds as fixed tool args
  per spawn, so an agent's declared authority cannot reach other branches (one db, branch as
  filterable; never artifact-copy-per-branch). **Designed, not yet demonstrated — see the status
  note above; "structurally cannot" is exactly the unfalsifiable phrasing we are retiring.**
- Untrusted corpus content is fenced (⟪HYLLA_DATA⟫) before reaching any model prompt.
- Dependency policy: latest stable everything; the pins themselves are `Cargo.toml` and
  `Cargo.lock`, and no prose file mirrors them.
- Advisory scanning in CI:
  - `.github/workflows/security.yml` runs osv-scanner and cargo-deny (`cargo xtask ci-job
    deps-security`) over every lockfile we ship: known vulnerabilities, malicious packages, yanked
    crates, licences and sources. It runs on every pull request, every push to `main`, and daily.
  - `.github/workflows/upstream-advisories.yml` runs weekly. It reads the security advisories of
    each repository in `.github/upstream-advisories.toml`, which no advisory database may hold, and
    fails when one covers a version in our lockfiles. A failed scheduled run opens an issue.
  - `.github/workflows/coverage.yml` runs `cargo-llvm-cov` with the 70% floor nightly, and is
    blocking where it runs.
- Deviation rationale: `docs/constitution/dependencies.md` requires every pin that departs from
  latest stable to record its observed failure, rejected alternatives, advisory/yank status and
  re-evaluation trigger on a card with the evidence. Which of the workspace's current pins
  actually carry that record has not been audited — a named gap, not a claim.

## Valv: planned, not built

Valv is Hylla's planned key vault. It is MVP, and Hylla's MVP waits on it. None of the
points below is a property of today's code.

- It will be a crate inside Hylla's process, not a separate process.
- It will be the only holder of keys. Each key is stored once. Agents see only a key's name and
  description, never its value.
- It will redact known keys and personal data from outgoing calls by default.
- Seeing an unredacted value will take biometrics. Each model call will get one audit record.
- Until Valv ships, a spawned agent gets its keys from its environment.

## Pairing

The phone app reaches the desktop over one WebSocket port: the listen address in Settings > Pairing,
stored in settings.db (`phone_link`). After the
handshake, every message is a Noise transport record: `Noise_IK_25519_ChaChaPoly_BLAKE2s` to resume,
`Noise_IKpsk1_…` to pair with the one-time secret in the pairing QR code or link
(`crates/hylla-remote-link`). The Noise library is `snow`, pinned exactly. Its README says it is
unaudited; the primitives it calls (RustCrypto, curve25519-dalek) are separately audited crates.

**Threat model.** Someone on the same network, or a compromised Tailscale peer, who can see, time,
drop, replay, reorder and inject packets, and open connections to the port. Out of scope: a
compromised phone or desktop, someone holding the unlocked phone, and anyone who saw a pairing QR
code or link before it was used or expired. Anyone who saw it can pair in your place.

**What it protects, and the test that locks each property:**

| Property | Test |
|---|---|
| Both ends prove their keys; a wrong key, wrong pairing secret or flipped mode fails | `a_flipped_mode_byte_wrong_psk_or_foreign_desktop_key_fails_and_the_genuine_pair_agrees_on_the_handshake_hash` |
| A replayed first handshake message cannot complete admission | `a_replayed_message_1_cannot_produce_a_valid_confirm` |
| A replayed, reordered, truncated or bit-flipped record ends the link | `a_4_mib_frame_round_trips_in_fragments_and_a_replayed_reordered_or_bit_flipped_record_is_refused` |
| Our handshake interoperates with an independent Noise implementation and derives the same handshake hash | `our_pair_and_resume_handshakes_interoperate_with_noise_protocol_and_derive_the_same_handshake_hash` |
| Hostile handshake and record bytes are refused with an error, never a panic | `responder_hello_corpus_replays_without_panic` |
| A hello without a MAC keyed by the desktop's public key is dropped before any Diffie-Hellman | `a_hello_with_a_wrong_mac1_is_closed_before_any_dh_and_a_correct_one_proceeds` |
| Unfinished handshakes and per-address handshake rate are capped at declared limits | `the_n_plus_first_pending_handshake_is_refused_until_one_ends`, `a_source_past_its_declared_handshake_rate_is_refused_until_its_window_passes`, `the_n_plus_first_concurrent_unadmitted_handshake_is_refused_and_logged` |
| Every record is padded to a declared size bucket; nonzero padding is refused | `every_sealed_record_length_is_a_declared_bucket_and_nonzero_padding_is_refused` |
| While you type, the phone sends one fixed-size record per declared tick, real or dummy, and dummies for a random tail after the last key, so the typing rhythm does not reach the network | `while_typing_the_phone_emits_one_bucketed_record_per_tick_regardless_of_keystroke_timing` |
| While you type, the desktop's output, including the shell's echo, leaves only on that tick | `during_an_input_burst_desktop_output_records_leave_only_on_tick_boundaries` |
| A call marked quiet starts no burst and no dummies; inside a burst it rides a tick, and once the tail has run out and no typed call waits it cannot keep the burst going, however many wait | `linkquiet_quiet_timer_frames_send_one_record_each_and_no_chaff`, `quiet_frames_during_a_burst_neither_extend_it_nor_add_records_and_leave_at_once_after_it`, `a_run_of_quiet_frames_never_puts_the_desktop_into_a_burst`, `two_quiet_frames_as_the_tail_runs_out_end_the_burst_on_time_and_both_arrive_in_order`, `a_stream_of_quiet_frames_faster_than_the_tick_never_keeps_the_burst_going` |

Keystroke pacing follows OpenSSH 9.5's `ObscureKeystrokeTiming` ("sending interactive traffic at
fixed intervals (default: every 20ms) … fake "chaff" keystrokes for a random interval after the
last real keystroke", openssh.com/txt/release-9.5). The example settings use its defaults: 20 ms,
and a tail of 1024 to 3072 ms (`readconf.h`). The attack it answers is Song, Wagner and Tian,
"Timing Analysis of Keystrokes and Timing Attacks on SSH" (USENIX Security 2001). Every interval
and size is a desktop setting, carried to the phone sealed; none is compiled in, and a missing one
stops the server from starting.

**Added latency.** A keystroke waits under one tick, plus one tick for each keystroke queued ahead
of it. Its echo waits under one more tick. At 20 ms that is under 40 ms per round trip for steady
typing. A phone message too big for one paced record (a paste) is sent at once, without pacing.

**The caller's mark decides what starts the beat.** The phone's native layer goes by the mark on
each call, not by what caused it. An unmarked small call starts or extends the beat, whatever
caused it. A call marked quiet (`link_send` with the header `x-hylla-link-pace: quiet`) never
does, whatever caused it. The page marks a fixed, named set of calls that carry no typed text, and
sends every other call as typed. That list lives in `app/src/lib/remote/quietCalls.ts`, which
lands with the page half. So a forgotten mark costs speed, never privacy.

A quiet call outside a burst leaves at once, padded to its bucket, with no dummies. Inside a burst
it takes the next free tick in the same fixed-size record. Only typing keeps a burst going: once
the tail has run out and no typed call waits, the burst ends on that tick, whatever quiet calls
wait. The first one waiting rides the burst's last record. Every other one leaves right after it,
each padded to its bucket, as outside a burst. A quiet call queued ahead of a typed one takes the
tick the typed one would have had, so that key leaves one tick later and its tail ends one tick
later. So a quiet call can move a burst's end, by one tick for each one sent ahead of a key while
the burst runs.

The flow-control calls (`pty_pause`, `pty_resume`) are marked quiet. They follow terminal output
crossing a large threshold, and output can be the echo of typing, so their timing is not claimed
to be independent of typing.

**What it does not protect:**

- **Sizes, after bucketing.** An observer sees which bucket each record fits, how many records
  there are, and the total volume. Pastes, bulk output and file transfers are visible at bucket
  granularity.
- **Timing, after chaff.** An observer sees that typing happened, when it started, and roughly when
  it stopped (the last key plus a random 1 to 3 s). A paste is sent unpaced, so its timing is
  visible. Idle traffic is visible as idle, for marked calls: quiet calls outside a burst show
  their own timing and bucket, and that no paced burst is running. That is not proof that no
  typing caused them: the mark is by call, not by cause. An automatic call that is not on the
  quiet list still starts the beat. Inside a burst a quiet call looks like any other record. The
  desktop sends no dummy records: during typing it holds output to the tick but sends nothing on a
  tick with no output. **Which ticks carry an echo is therefore visible, so the gaps
  between keystrokes can still be read from the echo, rounded to the tick (20 ms).** Only sub-tick
  timing is hidden on that side. Closing this needs the desktop to send a dummy record on every
  empty tick during typing, which is not built.
- **Denial of service on the LAN is reduced, not removed.** The pre-handshake MAC and the declared
  caps stop unauthenticated connections from making the desktop do key-exchange work, and bound how
  many can wait. Anyone on the network can still open connections up to those caps, use up one
  address's handshake allowance, or drop and reset your packets. Binding to a Tailscale address
  (below) removes the port from the LAN.
- **The library is unaudited.** The differential and hostile-input tests narrow that risk. They do
  not replace an audit.

**Network: use Tailscale under the link, not instead of it.** A direct LAN connection works and is
encrypted end to end by the link itself. **At home and on shared networks, we recommend setting
the listen address to this machine's Tailscale address** (Tailscale assigns addresses from
`100.64.0.0/10`). The port then is not on the LAN, and only devices on your tailnet can reach it.
**To use the phone away from home, Tailscale is required.** Never forward the port on your router.
Our encryption stays on top of Tailscale's, so a compromised tailnet peer still cannot read or
inject anything.

**Known gap: a VPN on this machine.** While another VPN tunnel is up on the desktop, Pairing may
not start on the home network address, and says "Can't listen on … It isn't this computer's home
network or Tailscale address now" although the address is this machine's. Turn the VPN off, then
switch Pairing on. A Tailscale listen address is the other thing to try; it is not tested with a
VPN up.

**The link listens on one specific address.** An address meaning every network — `0.0.0.0`, `::`,
or `::ffff:0.0.0.0` — is refused wherever the setting is written (the desktop app and MCP) and
again before the link starts (`every_way_of_writing_every_network_is_refused`,
`every_network_is_refused_at_the_point_of_use_too`).

**It also listens on this machine's Tailscale address, and on no other network.** When the address
order (Settings row `phone_link_address_order`, shipped as Tailscale then LAN) ranks Tailscale
before the listen address's kind, the port also opens on the Tailscale address, and the pairing
code lists it. Nothing else is ever added: not a second LAN, not a work VPN, not shared space
Tailscale does not claim. A Tailscale listen address never opens the port on the LAN. A loopback
address, or one this machine does not hold, gains nothing. To keep a LAN listen address off the
tailnet, put `lan` before `tailscale` in the order
(`a_listen_gains_only_the_tailnet_and_only_when_the_order_ranks_it_first`,
`a_further_address_is_served_and_listed_and_one_that_cannot_bind_is_left_out`).

**The phone tries each listed address until the real desktop answers.** Another host holding one of
those addresses cannot stop pairing: a handshake that fails before the desktop's key is proven moves
on to the next address with a fresh handshake. Once the key is proven, the desktop's refusal is
final and no other address is tried
(`an_impostor_at_the_first_address_does_not_stop_pairing_through_the_next`,
`a_refusal_from_the_proven_desktop_is_final`).

**What a paired phone may start is a list you set.** An empty list is a phone with no shell of its
own: it can list, watch and type into the terminals the desktop opened, and every other command is
refused by name (`an_empty_command_list_grants_viewing_and_typing_and_nothing_that_starts_a_process`).
Typing into a desktop terminal is still typing into a shell the desktop runs, so pairing remains
the gate. The shipped list is empty; "Allow the whole app" adds what the desktop app itself uses,
including commands that start processes.

## What we can't promise

Hylla orchestrates agents that run with **your** permissions through **your** harnesses and API
keys — an agent you point at your data can do what you can do. LLM providers you configure see
the content you send them. Local endpoints (Ollama, LM Studio) are trusted at the network
level. Prompt-injection hardening is an evolving defense, not an absolute one.
