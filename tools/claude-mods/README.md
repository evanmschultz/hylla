# Claude Code mods for Hylla

One mod (a function-hook plugin) for Claude Code, built against Claude Code 2.1.296.
The mod API is early access and can change between releases.

## hylla-usage

**One band above the prompt**, for example:

```
▸ ctx 43% · 5h 8% · wk 56% · load 6.7 · 235G
```

- `ctx` — how full the context window is.
- `5h` and `wk` — the 5-hour and weekly limits, with reset times when there is room.
- `load` — the 1-minute load average.
- `235G` — free space on `/`. Other listed volumes show their last path part, such as `HyllaBuild 120G`.

**On a narrow band** it shortens, one step at a time, and never cuts a word:

1. Reset times go.
2. `(high)` becomes `!`.
3. Labels go: `▸ 43% · 8% · 56% · 6.7 · 235G`.
4. Whole figures go, calm ones before marked ones. `ctx` always stays.

**Past a level only:**

- Warn level: the warning colour and `(high)`. Critical level: the error colour and `(very high)`.
- Load over the alert level: error colour and `(high)`. A volume under the floor: error colour and `(low)`.
- On a narrow band each mark is `!`.
- Below every level there is no colour, no mark and no warning sign.
- A failed read shows `?` in the error colour. The pane says why.

**Tap or click the band to open the pane. Tap or click it again to close it.**

- The whole line is one button. `▸` means a press opens the pane; `▾` means it closes it.
- Keyboard: `ctrl+x tab` moves to the band, then Enter. Or run `/usage-detail`, which also toggles.
- Esc closes the pane once it has the keys. After a band press the band keeps the keys, so the first Esc
  hands them back to the prompt and the second closes the pane.
- Clicks reach the band only where Claude Code reports clicks (the fullscreen terminal).

**Pane tabs** (hotkeys `1` to `7` once the pane has the keys; `r` refreshes):

- **Context**: rate limits with reset times, then each category's tokens.
- **MCP**: each server with its schema tokens, tool count and calls. Press a server to see each tool.
  Calls are counted from when the mod loaded.
- **Memory**, **Skills**, **Agents**.
- **Commands**: Claude Code gives one token total for slash commands, not one per command.
- **Machine**: load, and each listed volume's free and total space.

The pane reads the full context breakdown (as `/context` does) when it opens, on `r`, and at most every 20 s while open.

**Machine reads**: `sysctl -n vm.loadavg` (falls back to `uptime`) and `df -k -P <volume>`. Each call has a 3 s
timeout. No shell, no network, no secrets.

**Alert to the model, only past a machine limit**: the system prompt gets one short line, such as
`Machine under strain: load 40.1 is over 36; / has 12.3 GiB free, under 20 GiB.`
A toast shows once when a limit is first passed. Below the limits nothing is added.

The mod does not use the status line under the prompt. Claude Code draws every pinned status line there with
a `⚠` and the warning colour, whatever its text, so a calm reading looked like a warning.

| Option | Default | What it does |
| --- | --- | --- |
| `warn_percent` | 70 | Warning colour and `(high)` at or above this percent |
| `critical_percent` | 90 | Error colour and `(very high)` at or above this percent; must be above warn |
| `interval_seconds` | 5 | How often load and free space are read |
| `volumes` | `/` | Volumes to show, split by commas, such as `/,/Volumes/HyllaBuild` |
| `load_alert` | 36 | Mark load and alert the model above this load |
| `free_floor_gib` | 20 | Mark a volume and alert the model below this many GiB free |

## Install from this repo

This folder is a marketplace named `hylla-mods`. Add it from the **main checkout**, not a lane:
a marketplace added from a folder is read from that folder, so a reaped lane would take the mod with it.

In a Claude Code session:

```
/plugin marketplace add /Users/evanschultz/Developer/hylla/hylla/main/tools/claude-mods
/plugin install hylla-usage@hylla-mods
```

Or from a shell:

```
claude plugin marketplace add /Users/evanschultz/Developer/hylla/hylla/main/tools/claude-mods
claude plugin install hylla-usage@hylla-mods --config volumes=/,/Volumes/HyllaBuild
```

**Coming from the two-mod version?** `hylla-machine` is now part of `hylla-usage`. Remove it:

```
claude plugin uninstall hylla-machine@hylla-mods
```

After editing the mod, run `/reload-plugins` to pick up the change.

To try it for a single session without installing:

```
claude --plugin-dir tools/claude-mods/hylla-usage
```

Change options in `/config`; each option is a row there.

**Uninstall:**

```
claude plugin uninstall hylla-usage@hylla-mods
claude plugin marketplace remove hylla-mods
```

## Checks

```
claude plugin validate tools/claude-mods
claude plugin validate tools/claude-mods/hylla-usage
claude plugin test tools/claude-mods/hylla-usage
```

Type-check with `tsc -p <mod dir>` once Claude Code has loaded the mod and laid its types in
`<mod dir>/.claude-plugin/types/`. Before that, use a `tsconfig.json` kept outside the mod folder whose
`include` names the bundled `claude-code.d.ts` and the mod's `hooks`, `types` and `tests` folders.

## Not yet seen live

The tests drive the mod through Claude Code's own test kit. These have not been watched in a real session yet:
how the band and pane look in the terminal, a real click or phone tap on the band, the `/config` rows, and the
install flow above.
