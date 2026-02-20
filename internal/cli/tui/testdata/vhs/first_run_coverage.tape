Output "__OUTPUT_GIF__"

Set Width 1600
Set Height 900
Set TypingSpeed 0ms
Set WaitTimeout 45s

Hide
Type "cd __REPO_ROOT__"
Enter
Show

Type "__HYLLA_BIN__ --config __HYLLA_CONFIG__ --log-level debug"
Enter
Wait+Screen /Runtime setup assistant/
Sleep 300ms
Screenshot "__SHOT_DIR__/01-startup-setup-modal.png"

Type "j"
Type "j"
Type "j"
Type "j"
Enter
Wait+Screen /Startup updated/
Sleep 300ms
Screenshot "__SHOT_DIR__/02-startup-disabled-modal.png"
Enter

Wait+Screen /Chats|No chats yet/
Ctrl+K
Wait+Screen /Global navigation and quick actions\./
Sleep 250ms
Screenshot "__SHOT_DIR__/03-home-modal.png"

Type "j"
Enter
Wait+Screen /Chat provider/
Sleep 250ms
Screenshot "__SHOT_DIR__/04-chat-provider-screen.png"

Escape
Wait+Screen /Chats|No chats yet/
Ctrl+C
Wait+Screen /Exit Hylla/
Enter
Wait+Screen /Hylla exited cleanly/
Sleep 200ms
