Output "__OUTPUT_GIF__"

Set Width 1600
Set Height 900
Set TypingSpeed 0ms

Hide
Type "cd __REPO_ROOT__"
Enter
Show

Type "__HYLLA_BIN__ --config __HYLLA_CONFIG__ --log-level debug"
Enter
Wait+Screen /Hylla ingests source repositories/
Sleep 400ms
Screenshot "__SHOT_DIR__/01-main-menu.png"

Type "j"
Type "j"
Enter
Wait+Screen /MCP server/
Sleep 300ms
Screenshot "__SHOT_DIR__/02-mcp-form.png"

Enter
Enter
Enter
Wait+Screen /MCP logs/
Sleep 1200ms
Screenshot "__SHOT_DIR__/03-mcp-logs.png"

Escape
Escape
Escape
Wait+Screen /Hylla ingests source repositories/

Enter
Wait+Screen /Chat options/
Enter
Wait+Screen /Chat provider/
Enter
Wait+Screen /Chat model/
Enter
Wait+Screen /MCP selection/
Sleep 400ms
Screenshot "__SHOT_DIR__/04-chat-mcp-selection.png"

Enter
Wait+Screen /Graph chat/
Sleep 500ms
Screenshot "__SHOT_DIR__/05-chat-screen.png"

Escape
Wait+Screen /Chat options/
Sleep 250ms
Screenshot "__SHOT_DIR__/06-chat-options-resume.png"

Type "j"
Type "j"
Type "j"
Enter
Wait+Screen /Graph chat/
Sleep 400ms
Screenshot "__SHOT_DIR__/07-chat-resumed.png"

Escape
Wait+Screen /Chat options/
Escape
Wait+Screen /Hylla ingests source repositories/

Type "j"
Enter
Wait+Screen /Repo source/
Sleep 350ms

Enter
Wait+Screen /Repo directory/
Type "__REPO_ROOT__"
Enter
Wait+Screen /Dgraph graph/
Enter
Wait+Screen /Run enrichment after ingest/
Enter
Wait+Screen /Configure advanced overrides/
Enter
Wait+Screen /Ingest logs/
Sleep 1800ms
Screenshot "__SHOT_DIR__/08-ingest-logs.png"

Escape
Escape
Wait+Screen /Hylla ingests source repositories/

Type "j"
Type "j"
Type "j"
Enter
Wait+Screen /Running instances/
Sleep 400ms
Screenshot "__SHOT_DIR__/09-status-running.png"

Ctrl+C
Wait+Screen /Exit Hylla/
Enter
Wait+Screen /Hylla exited cleanly/
Sleep 200ms
