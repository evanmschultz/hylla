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
Wait+Screen /Hylla ingests source repositories/
Sleep 400ms
Screenshot "__SHOT_DIR__/01-main-menu.png"

Enter
Wait+Screen /Chat options/
Sleep 300ms
Screenshot "__SHOT_DIR__/02-chat-menu.png"

Enter
Wait+Screen /Chat provider/
Sleep 300ms
Screenshot "__SHOT_DIR__/03-chat-provider.png"

Enter
Wait+Screen /Chat model/
Sleep 300ms
Screenshot "__SHOT_DIR__/04-chat-model.png"

Enter
Wait+Screen /MCP server required/
Sleep 300ms
Screenshot "__SHOT_DIR__/05-chat-mcp-required.png"

Enter

Escape
Wait+Screen /Chat options/
Sleep 250ms
Screenshot "__SHOT_DIR__/06-chat-options-return.png"

Type "j"
Type "j"
Enter
Wait+Screen /API keys/
Sleep 300ms
Screenshot "__SHOT_DIR__/07-chat-env.png"

Escape
Wait+Screen /Chat options/
Escape
Wait+Screen /Hylla ingests source repositories/

Type "j"
Enter
Wait+Screen /GitHub repo URL/
Sleep 350ms
Screenshot "__SHOT_DIR__/08-inspect.png"

Escape
Wait+Screen /Hylla ingests source repositories/
Type "j"
Enter
Wait+Screen /MCP action/
Sleep 350ms
Screenshot "__SHOT_DIR__/09-mcp.png"

Escape
Wait+Screen /Hylla ingests source repositories/
Type "j"
Enter
Wait+Screen /Dgraph Docker settings/
Sleep 350ms
Screenshot "__SHOT_DIR__/10-dgraph.png"

Escape
Wait+Screen /Hylla ingests source repositories/
Type "j"
Enter
Wait+Screen /Running instances/
Sleep 350ms
Screenshot "__SHOT_DIR__/11-status.png"

Escape
Wait+Screen /Hylla ingests source repositories/
Type "j"
Enter
Wait+Screen /LLM config \(resolved\)/
Sleep 300ms
Screenshot "__SHOT_DIR__/12-llm-config.png"

Escape
Wait+Screen /Hylla ingests source repositories/
Type "j"
Enter
Wait+Screen /Hylla Getting Started/
Sleep 300ms
Screenshot "__SHOT_DIR__/13-readme.png"

Escape
Wait+Screen /Hylla ingests source repositories/
Type "?"
Wait+Screen /Keyboard shortcuts/
Sleep 300ms
Screenshot "__SHOT_DIR__/14-shortcuts-modal.png"
Enter
Wait+Screen /Hylla ingests source repositories/

Ctrl+C
Wait+Screen /Exit Hylla/
Sleep 250ms
Screenshot "__SHOT_DIR__/15-quit-modal.png"
Enter

Wait+Screen /Hylla exited cleanly/
Sleep 200ms
