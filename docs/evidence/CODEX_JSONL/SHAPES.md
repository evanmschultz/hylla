# codex exec --json event shapes, captured by execution

## Probe: codex-cli 0.153.4, one shell command + one file edit
```
{"type":"thread.started","item_type":null}
{"type":"turn.started","item_type":null}
{"type":"item.completed","item_type":"agent_message"}
{"type":"item.started","item_type":"command_execution"}
{"type":"item.completed","item_type":"command_execution"}
{"type":"item.started","item_type":"file_change"}
{"type":"item.completed","item_type":"file_change"}
{"type":"item.completed","item_type":"agent_message"}
{"type":"turn.completed","item_type":null}
```

## Item inventory across all captures this session (9 runs)
```
 354 command_execution
  42 file_change
  27 agent_message
   2 error
```

## command_execution, started then completed
```json
{"id":"item_1","type":"command_execution","command":"/bin/zsh -lc 'wc -l probe.txt'","aggregated_output":"","exit_code":null,"status":"in_progress"}
{"id":"item_1","type":"command_execution","command":"/bin/zsh -lc 'wc -l probe.txt'","aggregated_output":"       1 probe.txt\n","exit_code":0,"status":"completed"}
```

## file_change, started then completed
```json
{"id":"item_2","type":"file_change","changes":[{"path":"/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/fcf05181-429b-441a-bb91-2ac868aa1179/scratchpad/codexprobe/probe.txt","kind":"update"}],"status":"in_progress"}
{"id":"item_2","type":"file_change","changes":[{"path":"/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/fcf05181-429b-441a-bb91-2ac868aa1179/scratchpad/codexprobe/probe.txt","kind":"update"}],"status":"completed"}
```
