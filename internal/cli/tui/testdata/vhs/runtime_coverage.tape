Output "__OUTPUT_GIF__"

Set Width 1600
Set Height 900
Set TypingSpeed 0ms
Set WaitTimeout 45s

Hide
Type "cd __REPO_ROOT__"
Enter
Show

Type "HYLLA_TUI_DEFAULT_MCP_LISTEN_ADDR=__MCP_LISTEN_ADDR__ __HYLLA_BIN__ --config __HYLLA_CONFIG__ --log-level debug"
Enter
Wait+Screen /Hylla ingests source repositories/
Sleep 400ms
Screenshot "__SHOT_DIR__/01-main-menu.png"

Type "j"
Type "j"
Enter
Wait+Screen /MCP action/
Sleep 300ms
Screenshot "__SHOT_DIR__/02-mcp-form.png"

Enter
Enter
Enter
Enter
Wait+Screen /s stop/
Sleep 1200ms
Screenshot "__SHOT_DIR__/03-mcp-logs.png"

Escape
Escape
Escape
Wait+Screen /Hylla ingests source repositories/

Enter
Wait+Screen /MCP action/
Type "j"
Enter
Wait+Screen /Running instances/
Sleep 350ms
Screenshot "__SHOT_DIR__/04-mcp-manage-status.png"

Escape
Escape
Wait+Screen /Hylla ingests source repositories/

Type "k"
Type "k"
Enter
Wait+Screen /Chat options/
Enter
Wait+Screen /Chat provider/
Enter
Wait+Screen /Chat model/
Enter
Wait+Screen /MCP selection/
Sleep 350ms
Screenshot "__SHOT_DIR__/05-chat-mcp-selection.png"

Enter
Wait+Screen /enter send • tab next pane/
Sleep 500ms
Screenshot "__SHOT_DIR__/06-chat-graph-screen.png"

Type "what did keyword search return"
Enter
Wait+Screen /Planner/
Sleep 250ms
Screenshot "__SHOT_DIR__/07a-chat-graph-progress-history.png"
Wait+Screen /Assistant:/
Sleep 250ms
Screenshot "__SHOT_DIR__/07-chat-graph-response.png"

Tab
Type "?"
Wait+Screen /Sidebar/
Sleep 300ms
Screenshot "__SHOT_DIR__/08-chat-shortcuts-modal.png"
Enter
Sleep 200ms

Type "j"
Enter
Wait+Screen /Close chat\?/
Sleep 250ms
Screenshot "__SHOT_DIR__/09-chat-close-modal.png"
Enter

Sleep 300ms
Screenshot "__SHOT_DIR__/10-chat-no-sessions.png"

Escape
Wait+Screen /Chat options/
Sleep 250ms
Screenshot "__SHOT_DIR__/11-chat-options-resume-empty.png"

Type "j"
Enter
Wait+Screen /Chat provider/
Enter
Wait+Screen /Chat model/
Enter
Wait+Screen /enter send • tab next pane/
Type "hello hylla"
Enter
Wait+Screen /Assistant:/
Sleep 250ms
Screenshot "__SHOT_DIR__/12-chat-getting-started-response.png"

Escape
Wait+Screen /Chat options/
Escape
Wait+Screen /Hylla ingests source repositories/

Type "j"
Enter
Wait+Screen /GitHub repo URL/
Sleep 350ms
Enter
Sleep 200ms
Type "__INGEST_REPO__"
Enter
Enter
Enter
Enter
Wait+Screen /running inspect ingest/
Sleep 400ms
Screenshot "__SHOT_DIR__/13-ingest-logs.png"

Escape
Escape
Escape
Wait+Screen /Hylla ingests source repositories/

Type "j"
Type "j"
Type "j"
Enter
Wait+Screen /Dgraph containers:/
Wait+Screen /Back to main menu/
Screenshot "__SHOT_DIR__/14-status-running.png"

Type "j"
Enter
Wait+Screen /Select MCP server/
Enter
Wait+Screen /s stop/
Sleep 900ms
Screenshot "__SHOT_DIR__/15-status-mcp-logs.png"

Escape
Wait+Screen /Dgraph containers:/
Escape
Wait+Screen /Hylla ingests source repositories/

Enter
Wait+Screen /Dgraph containers:/

Type "j"
Type "j"
Type "j"
Enter
Wait+Screen /Select MCP server/
Enter
Wait+Screen /Select ingest run/
Enter
Wait+Screen /inspect-01:/
Sleep 400ms
Screenshot "__SHOT_DIR__/16-status-ingest-logs.png"

Escape
Wait+Screen /Dgraph containers:/
Escape
Wait+Screen /Hylla ingests source repositories/

Ctrl+C
Wait+Screen /Exit Hylla/
Sleep 250ms
Screenshot "__SHOT_DIR__/17-quit-modal.png"
Enter

Wait+Screen /Hylla exited cleanly/
Sleep 200ms
