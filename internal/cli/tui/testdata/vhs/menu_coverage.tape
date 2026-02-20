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
Wait+Screen /Global navigation and quick actions\./
Ctrl+K
Wait+Screen /Global navigation and quick actions\./
Sleep 400ms
Screenshot "__SHOT_DIR__/01-home-modal.png"

Type "j"
Enter
Wait+Screen /Chat provider/
Sleep 300ms
Screenshot "__SHOT_DIR__/02-chat-provider.png"

Enter
Wait+Screen /Chat model|Choose a model/
Sleep 300ms
Screenshot "__SHOT_DIR__/03-chat-model.png"

Enter
Wait+Screen /MCP selection|Select MCP servers to chat with\./
Sleep 300ms
Screenshot "__SHOT_DIR__/04-chat-mcp-select.png"

Enter
Wait+Screen /Send a message|Graph chat/
Sleep 300ms
Screenshot "__SHOT_DIR__/05-chat-workspace.png"

Tab
Type "m"
Wait+Screen /Choose a workspace management target\./
Type "j"
Enter
Wait+Screen /Manage processes|Select a process action\./
Sleep 300ms
Screenshot "__SHOT_DIR__/06-manage-processes-modal.png"
Escape

Type "?"
Wait+Screen /Press enter or esc to close\./
Sleep 250ms
Screenshot "__SHOT_DIR__/07-shortcuts-modal.png"
Enter

Ctrl+C
Wait+Screen /Exit Hylla/
Sleep 250ms
Screenshot "__SHOT_DIR__/08-quit-modal.png"
Enter

Wait+Screen /Hylla exited cleanly/
Sleep 200ms
