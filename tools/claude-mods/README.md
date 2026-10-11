# Claude Code mods for Hylla

Two mods (function-hook plugins) for Claude Code, built against Claude Code 2.1.296.
The mod API is early access and can change between releases.

## hylla-usage

**Band above the prompt** (one line, always there):

- `Context 42%` — how full the context window is.
- `5h 31%, resets in 2h 10m` — the 5-hour limit.
- `Week 12%, resets in 3d 4h` — the weekly limit.
- A `Details` button (hotkey `d` once the band has focus) opens the pane.

At the warn level a figure turns the warning colour and says `(high)`.
At the critical level it turns the error colour and says `(very high)`.
A failed read shows a plain line in red, never nothing.
Off a subscription Claude Code reports no limits; the band then says `Limits: none reported`.

**Pane**: run `/usage-detail`, or press `Details`.

- Tabs (hotkeys `1` to `6`): Context, MCP, Memory, Skills, Agents, Commands. `r` refreshes.
- **MCP**: each server with its schema tokens, tool count and calls. Press a server to see each tool's tokens and calls.
- Calls are counted from when the mod loaded. Calls before that are not known.
- **Commands**: Claude Code gives one token total for slash commands, not one per command.
- The pane reads the full breakdown (as `/context` does) when it opens, on `r`, and at most every 20 s while it is open.

| Option | Default | What it does |
| --- | --- | --- |
| `warn_percent` | 70 | Warn colour at or above this percent |
| `critical_percent` | 90 | Error colour at or above this percent; must be above warn |

## hylla-machine

**Status line**: `Load 4.2  ·  / 120 GiB free`, refreshed on a timer.

- Load is the 1-minute load average, read with `sysctl -n vm.loadavg` (falls back to `uptime`).
- Free space is read with `df -k -P <volume>`, one call per volume.
- Every call has a 3 s timeout. No shell, no network, no secrets.

**Alert to the model, only past a limit**: while load is over the alert level, or a listed volume is under the floor,
the model's system prompt gets one short line, for example
`Machine under strain: load 40.1 is over 36; / has 12.3 GiB free, under 20 GiB.`
A toast shows once when a limit is first passed. Below the limits nothing is added.

| Option | Default | What it does |
| --- | --- | --- |
| `interval_seconds` | 5 | How often to read |
| `volumes` | `/` | Volumes to show, split by commas, such as `/,/Volumes/HyllaBuild` |
| `load_alert` | 36 | Alert above this load |
| `free_floor_gib` | 20 | Alert below this many GiB free |

## Install from this repo

This folder is a marketplace named `hylla-mods`. Add it from the **main checkout**, not a lane:
a marketplace added from a folder is read from that folder, so a reaped lane would take the mods with it.

In a Claude Code session:

```
/plugin marketplace add /Users/evanschultz/Developer/hylla/hylla/main/tools/claude-mods
/plugin install hylla-usage@hylla-mods
/plugin install hylla-machine@hylla-mods
```

Or from a shell:

```
claude plugin marketplace add /Users/evanschultz/Developer/hylla/hylla/main/tools/claude-mods
claude plugin install hylla-usage@hylla-mods
claude plugin install hylla-machine@hylla-mods --config volumes=/,/Volumes/HyllaBuild
```

After editing a mod, run `/reload-plugins` to pick up the change.

To try one for a single session without installing:

```
claude --plugin-dir tools/claude-mods/hylla-usage --plugin-dir tools/claude-mods/hylla-machine
```

Change options in `/config`; each option is a row there.

## Checks

```
claude plugin validate tools/claude-mods
claude plugin validate tools/claude-mods/hylla-usage
claude plugin validate tools/claude-mods/hylla-machine
claude plugin test tools/claude-mods/hylla-usage
claude plugin test tools/claude-mods/hylla-machine
```

Type-check with `tsc -p <mod dir>` once Claude Code has loaded the mod and laid its types in
`<mod dir>/.claude-plugin/types/`. Before that, use a `tsconfig.json` kept outside the mod folder whose
`include` names the bundled `claude-code.d.ts` and the mod's `hooks`, `types` and `tests` folders.

## Not yet seen live

The tests drive the mods through Claude Code's own test kit. These have not been watched in a real session yet:
how the band and pane look in the terminal, the `/config` rows, and the install flow above.
