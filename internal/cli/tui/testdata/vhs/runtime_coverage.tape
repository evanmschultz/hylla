Output "__OUTPUT_GIF__"

Set Width 1600
Set Height 900
Set TypingSpeed 0ms
Set WaitTimeout 60s

Hide
Type "cd __REPO_ROOT__"
Enter
Show

Type "HYLLA_TUI_DEFAULT_MCP_LISTEN_ADDR=__MCP_LISTEN_ADDR__ __HYLLA_BIN__ --config __HYLLA_CONFIG__ --log-level debug"
Enter
Wait+Screen /Global navigation and quick actions\./
Sleep 350ms
Screenshot "__SHOT_DIR__/01-home-modal.png"

Down
Sleep 150ms
Down
Sleep 150ms
Down
Sleep 150ms
Down
Sleep 150ms
Down
Sleep 150ms
Down
Sleep 150ms
Enter
Wait+Screen /Starting MCP/
Sleep 400ms
Screenshot "__SHOT_DIR__/02-start-mcp-work-screen.png"

Wait+Screen /Graph explorer \(local\)|Artifacts|Search phrase/
Sleep 600ms

Ctrl+K
Wait+Screen /Global navigation and quick actions\./
Down
Sleep 150ms
Enter
Wait+Screen /enter send|Graph chat|Send a message/
Sleep 400ms
Screenshot "__SHOT_DIR__/03-graph-chat-screen.png"

Type "what did keyword search return"
Enter
Wait+Screen /Assistant:/
Sleep 300ms
Screenshot "__SHOT_DIR__/04-graph-chat-response.png"

Tab
Tab
Type "m"
Wait+Screen /Choose a workspace management target\./
Sleep 250ms
Screenshot "__SHOT_DIR__/05-manage-root-modal.png"
Type "j"
Enter
Wait+Screen /Select a process action\./
Sleep 250ms
Screenshot "__SHOT_DIR__/06-manage-processes-modal.png"
Sleep 200ms
Escape

Type "?"
Wait+Screen /Press enter or esc to close\./
Sleep 250ms
Screenshot "__SHOT_DIR__/07-shortcuts-modal.png"
Sleep 200ms
Enter

Type "h"
Type "x"
Wait+Screen /Close chat\?/
Sleep 250ms
Screenshot "__SHOT_DIR__/08-close-chat-modal.png"
Sleep 200ms
Enter

Wait+Screen /Graph explorer \(local\)|Artifacts|Search phrase/
Sleep 350ms
Screenshot "__SHOT_DIR__/09-explorer-workspace.png"

Ctrl+K
Wait+Screen /Global navigation and quick actions\./
Wait+Screen /> Open graph explorer/
Sleep 250ms
Down
Sleep 80ms
Down
Sleep 80ms
Down
Sleep 80ms
Down
Sleep 80ms
Down
Sleep 80ms
Down
Sleep 80ms
Down
Sleep 80ms
Down
Sleep 80ms
Down
Sleep 80ms
Down
Sleep 80ms
Down
Sleep 80ms
Down
Wait+Screen /> View running instances \(workspace\)/
Enter
Wait+Screen /MCP mcp-01 \(running\)|Filter logs:/
Sleep 350ms
Screenshot "__SHOT_DIR__/10-status-screen.png"

Escape
Wait+Screen /Graph explorer \(local\)|Artifacts|Search phrase/
Ctrl+C
Wait+Screen /Exit Hylla/
Sleep 250ms
Screenshot "__SHOT_DIR__/11-quit-modal.png"
Enter

Wait+Screen /Hylla exited cleanly/
Sleep 200ms
