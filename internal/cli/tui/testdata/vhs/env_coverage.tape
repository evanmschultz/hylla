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

Enter
Wait+Screen /Chat options/
Type "j"
Type "j"
Enter
Wait+Screen /API keys/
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

Wait+Screen /API keys/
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

Wait+Screen /API keys/
Escape
Wait+Screen /Chat options/
Escape
Wait+Screen /Hylla ingests source repositories/
Ctrl+C
Wait+Screen /Exit Hylla/
Enter
Wait+Screen /Hylla exited cleanly/
Sleep 200ms
