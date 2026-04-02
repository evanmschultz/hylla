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
Sleep 200ms
Type "j"
Type "j"
Type "j"
Type "j"
Type "j"
Type "j"
Type "j"
Type "j"
Type "j"
Type "j"
Wait+Screen /> Manage processes \(workspace\)/
Type "j"
Wait+Screen /> Start Dgraph \(custom\)/
Type "j"
Wait+Screen /> View running instances \(workspace\)/
Type "j"
Wait+Screen /> Print LLM config/
Type "j"
Wait+Screen /> Manage API keys/
Enter

Wait+Screen /API keys|Select an API key variable/
Sleep 250ms
Screenshot "__SHOT_DIR__/01-env-key-select.png"

Enter
Wait+Screen /Use existing OPENAI_API_KEY\?/
Sleep 250ms
Screenshot "__SHOT_DIR__/02-env-use-existing.png"

Enter
Wait+Screen /Using existing key/
Sleep 250ms
Screenshot "__SHOT_DIR__/03-env-using-existing-modal.png"
Enter

Wait+Screen /API keys|Select an API key variable/
Enter
Wait+Screen /Use existing OPENAI_API_KEY\?/
Type "l"
Enter
Wait+Screen /Enter OPENAI_API_KEY value/
Type "sk-vhs-replacement"
Enter

Wait+Screen /Saved key/
Sleep 250ms
Screenshot "__SHOT_DIR__/04-env-saved-modal.png"
Enter

Wait+Screen /API keys|Select an API key variable/
Escape
Wait+Screen /Graph explorer \(local\)|Artifacts|Search phrase/
Ctrl+C
Wait+Screen /Exit Hylla/
Enter
Wait+Screen /Hylla exited cleanly/
Sleep 200ms
