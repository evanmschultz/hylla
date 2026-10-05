# shellcheck shell=bash
# Sourced by self-pair.sh and declare.sh, never run: the one way both call a
# Tauri command from outside the app, through its embedded WebDriver server.

wd_invoke() { # wd_invoke <port> <session-id> <command-name> [<args-json>]
  local port=$1 sid=$2 cmd=$3 args=${4-} body
  [[ -n "$args" ]] || args='{}'
  body=$(jq -n --arg cmd "$cmd" --argjson args "$args" '{
    script: "const d=arguments[arguments.length-1];window.__TAURI_INTERNALS__.invoke(arguments[0],arguments[1]).then(v=>d({view:v})).catch(e=>d({error:e}));",
    args: [$cmd, $args]
  }')
  curl -fsS -m 30 -X POST "http://127.0.0.1:$port/session/$sid/execute/async" \
    -H 'content-type: application/json' -d "$body"
}
