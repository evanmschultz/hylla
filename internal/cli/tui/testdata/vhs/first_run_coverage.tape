Output "__OUTPUT_GIF__"

Set Width 1600
Set Height 900
Set TypingSpeed 0ms
Set WaitTimeout 30s

Hide
Type "cd __REPO_ROOT__"
Enter
Show

Type "__HYLLA_BIN__ --config __HYLLA_CONFIG__ --log-level debug"
Enter
Wait+Screen /First time in Hylla\?/
Sleep 300ms
Screenshot "__SHOT_DIR__/01-first-run-modal.png"

Enter
Wait+Screen /Chat provider/
Sleep 300ms
Screenshot "__SHOT_DIR__/02-first-run-chat-provider.png"

Escape
Wait+Screen /Hylla ingests source repositories/
Sleep 250ms
Screenshot "__SHOT_DIR__/03-first-run-main-menu.png"

Enter
Wait+Screen /Chat options/
Sleep 250ms
Screenshot "__SHOT_DIR__/04-first-run-chat-options.png"

Escape
Wait+Screen /Hylla ingests source repositories/

Ctrl+C
Wait+Screen /Exit Hylla/
Enter
Wait+Screen /Hylla exited cleanly/
Sleep 200ms
