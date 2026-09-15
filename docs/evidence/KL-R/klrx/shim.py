#!/usr/bin/env python3
"""KL-R stdio capture shim. Pipes only (no socket). Sits between the MCP client
(Claude Code) and the real `hylla serve` child, copying every newline-delimited
JSON-RPC frame byte-for-byte and appending it, tagged by direction, to a JSONL log.
Usage: shim.py <logfile> <child argv...>"""
import json, subprocess, sys, threading, time

log_path = sys.argv[1]
child_argv = sys.argv[2:]
lock = threading.Lock()
logf = open(log_path, "a", encoding="utf-8")


def record(direction, raw):
    with lock:
        logf.write(json.dumps({"t": time.time(), "dir": direction,
                               "raw": raw.decode("utf-8", "replace")}) + "\n")
        logf.flush()


child = subprocess.Popen(child_argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
cin, cout = child.stdin, child.stdout
assert cin is not None and cout is not None
record("meta", ("child_pid=%d argv=%s" % (child.pid, json.dumps(child_argv))).encode())


def c2s():
    for line in sys.stdin.buffer:
        record("client->server", line)
        try:
            cin.write(line)
            cin.flush()
        except BrokenPipeError:
            break
    try:
        cin.close()
    except Exception:
        pass
    record("meta", b"client stdin EOF")


threading.Thread(target=c2s, daemon=True).start()
for line in cout:
    record("server->client", line)
    sys.stdout.buffer.write(line)
    sys.stdout.buffer.flush()
record("meta", b"server stdout EOF")
record("meta", ("child exit=%d" % child.wait()).encode())
