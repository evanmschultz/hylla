# Using tmux with Hylla

Agent alerts (working, needs you, finished) work inside tmux.
They need a few tmux settings first.

## Setup

1. Add these lines to `~/.tmux.conf`:

   ```tmux
   set -g allow-passthrough all
   set -g set-clipboard on
   set -g set-titles on
   set -as terminal-features ",xterm-256color:osc7:progressbar:extkeys"
   set -s extended-keys on
   set -ga update-environment HYLLA_TERMINAL
   ```

2. Reload: `tmux source-file ~/.tmux.conf`
3. In Hylla, turn agent alerts on again (bell menu), so the hooks pick up tmux.

## What each line does

- `allow-passthrough all` — lets alerts out of tmux, from hidden panes too.
- `update-environment` — when you attach from Hylla, new panes know they are in Hylla.
  Panes opened before the attach stay silent, unless the tmux was started from Hylla.
- The rest — clipboard, tab title, progress and Shift+Enter reach Hylla.

## Starting Hylla from inside tmux

Works. A Hylla tab is never inside that outer tmux:
Hylla drops `TMUX` and `TMUX_PANE` from every tab.
Alerts go to Hylla, not to the tmux pane you launched it from.
Run tmux inside a Hylla tab and the setup above applies as normal.

## What still does not work

- Command blocks (OSC 133): no per-command blocks, and Hylla cannot see an agent exit.
- Folder tracking: a tmux started from a Hylla prompt does not update the tab's folder.

## More detail

tmux drops the alert escape sequence (OSC 777).
Inside tmux, the hook wraps it in tmux passthrough and writes it to the pane's tty.
Claude Code will not send a wrapped sequence itself: its `terminalSequence` accepts only
notification and title sequences (Claude Code hook docs, `SyncHookJSONOutput.terminalSequence`).
