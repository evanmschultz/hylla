# Phone terminal input: how the best apps do it (research, 2026-09-18)

Research lens (Opus), sources accessed 2026-09-18. [BYTES] = read from source files; [FETCH] = vendor pages via fetch. Anything not backed is marked UNVERIFIED.

## Key findings

- Hylla pins `@xterm/xterm@6.0.0` (2025-12-22). The touch-scrolling fix (xterm PR #5685) merged 2026-03-11, after it; issue #5377 (touch scroll, pinch, touch selection, long-press, double-tap) is still open. Hylla must own every touch gesture.
- No surveyed app documents a mode for a remote terminal it cannot resize. tmux's `ignore-size` client flag is the precedent for "the desktop's size wins". Every app with pinch uses it to change FONT SIZE, which is what Hylla's grid fit does.
- xterm sets autocorrect/autocapitalize off and spellcheck false on its input; in WebKit main that also turns off smart quotes and dashes. Device behaviour needs a probe (type `"` and `--`).
- Dictation goes through a normal text field, not the raw terminal (Termius "Paste mode", Termux's second toolbar page).
- Blink Shell is GPL-3.0: design reference only, never code (HYLLA §2).

## What each app does

- **Termux** [BYTES]: default two rows `ESC / - HOME UP END PGUP` and `TAB CTRL ALT LEFT DOWN RIGHT PGDN`; customizable; swipe up on a key for its alternate; tap toggles a modifier, long-press locks it; arrows and backspace auto-repeat (80 ms); pinch steps font size; vertical drag sends mouse wheel when the app tracks the mouse, arrow keys in full-screen apps (less, vim), otherwise scrolls history; long-press selects; a text-input page sends a whole line.
- **Blink Shell** [BYTES]: one scrollable 44 pt row: Esc, Ctrl, Alt, arrow key, Tab, two-glyph symbol keys (`` ` ~ ``, `- _`, `[ {`, `\ |`, `/ ?` ...), hide-keyboard; swipe DOWN on a key for its second glyph; one arrow key drags in four directions and repeats (0.5 s, then 0.1 s, faster with distance); tap latches a modifier for one key, holding it chords; plays the keyboard click; the row hides when a hardware keyboard is attached; pinch changes font size; two-finger tap opens a shell; swipe switches shells.
- **Termius** [FETCH]: long-press and drag (or hold Space and slide) sends arrow keys with speed settings; double-tap sends Tab; pinch sets text size; long-press a word to select, Copy; three-finger tap to paste; customizable key groups above the keyboard; the bar hides with a hardware keyboard; Paste mode + keyboard mic for dictation (recommended for AI agents).
- **Prompt 3** (Panic) [FETCH]: an extra key row above the keyboard (16 customizable keys on iPhone): arrows, Esc, Delete, Tab, Control, Meta, F1-F16, Page Up/Down, Home, End; suppresses autocorrect; hides the row with an external keyboard; Shift-Tab and Shift-Return added by request.
- **a-Shell** [BYTES]: Tab, Control, Escape, Paste on the left, arrows on the right; editable file; Control is one-shot.
- **La Terminal** [FETCH/BYTES]: accessory with Esc and one-shot Ctrl ("the next letter entered will be turned into the equivalent control sequence ... and will then automatically revert"); pinch for font size; markets itself for Claude Code with native dictation.
- **Apple HIG** [BYTES]: controls at least 44x44 pt (28 pt minimum), about 12 pt padding around bezeled controls; custom controls above the keyboard must be relevant to the task and positioned with the keyboard layout guide; play the keyboard click.

## Recommendations for Hylla's phone terminal

1. **Key row**, one 44 pt scrollable row: `Esc · Ctrl · Alt · Tab · ⇧Tab · arrow pad · | · / · - · ~ · Paste · Compose · Hide`. ⇧Tab because Claude Code cycles permission modes with Shift+Tab. Keys at least 44 pt wide, wider spacing than today (40 pt keys, 4 px gaps).
2. **Modifiers**: tap = one-shot (releases after the next key), long-press = locked until tapped again; three visible states; also applies to letters typed on the iOS keyboard (Ctrl then c sends ^C).
3. **Arrows**: hold to repeat (0.5 s, then 0.1 s, faster with drag); optionally one four-way drag key.
4. **Symbol keys** show two glyphs; swipe down for the second (swiping up fights the iOS home gesture; that reason is UNVERIFIED).
5. **Gestures on the terminal**: tap = keyboard; pinch = font size (saved); long-press = select a word with handles + Copy; one-finger vertical drag = mouse wheel / arrow keys in full-screen apps / scroll history (Termux's rule); pan when the desktop terminal is wider than the screen.
6. **Keyboard settings**: keep autocorrect/autocapitalize/spellcheck off; probe smart punctuation on the device.
7. **Compose field** (most valuable for driving Claude Code from the phone): a native text field with autocorrect and dictation on; Send delivers the text as one paste; Ctrl+J for newlines in Claude Code. Bracketed paste behaviour is UNVERIFIED; probe it.
8. **Show/hide**: keep Hide; keep the row visible when the keyboard is down; hide the row with a hardware keyboard (manual toggle until detection is proven).
9. **Desktop size wins**: keep readable/fit modes and the "Desktop size C×R" label; pinch zooms within the readable range and pans past it.
10. **Bar type**: keep the in-app bar (stays visible with the keyboard down, testable) rather than a native keyboard accessory, which needs swizzling through a Tauri plugin (UNVERIFIED). Revisit only if measured to fight the keyboard.

Probes owed on a device: smart punctuation, bracketed paste, whether iOS's own "^ v ✓" form bar stacks under ours, hardware-keyboard detection.

Sources: termux/termux-app (TermuxPropertyConstants, ExtraKeysView, ExtraKeysConstants, TermuxTerminalViewClient, TerminalView, TerminalToolbarViewPager); blinksh/blink `Blink/SmarterKeys/*`, docs.blink.sh; docs.termius.com/terminal/mobile-terminal and two Termius blog posts; help.panic.com Prompt pages and release notes; holzschu/a-shell defaultToolbar.txt and SceneDelegate.swift; docs.la-terminal.net keyboard-and-touch and the App Store page; Apple HIG accessibility, buttons, virtual keyboards; UIResponder.inputAccessoryView; WebKit WKContentViewInteraction.mm; xterm.js 6.0.0, PR #5685, issue #5377; tmux.1; code.claude.com interactive mode; Tauri mobile plugin docs. Full per-claim audit: research transcript, 2026-09-18.
