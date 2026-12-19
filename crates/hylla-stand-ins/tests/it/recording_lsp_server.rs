//! Many `recording_lsp_server` processes at once share one dump and each leaves one whole line.
//!
//! This test may pass on a writer that splits a record, when the processes happen not to
//! overlap; the unit test in the program's own file pins the one write per record.

mod real_program {
    use std::io::Write;
    use std::process::{Command, Stdio};

    use serde_json::{Value, json};

    const SERVERS: usize = 8;

    #[test]
    fn servers_sharing_one_dump_each_record_one_whole_line() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let dump = dir.path().join("initialize.json");
        // Many members, so a record split into pieces has many places to mix.
        let members: serde_json::Map<String, Value> = (0..200)
            .map(|i| (format!("member{i}"), json!([i, "value"])))
            .collect();
        let mut servers: Vec<_> = (0..SERVERS)
            .map(|_| {
                Command::new(env!("CARGO_BIN_EXE_recording_lsp_server"))
                    .arg(&dump)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .spawn()
                    .expect("start a server")
            })
            .collect();
        for (server, n) in servers.iter_mut().zip(0..) {
            let mut input = server.stdin.take().expect("its stdin");
            for message in [
                json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                       "params": {"server": n, "initializationOptions": members}}),
                json!({"jsonrpc": "2.0", "method": "exit"}),
            ] {
                let body = message.to_string();
                write!(input, "Content-Length: {}\r\n\r\n{body}", body.len()).expect("send");
            }
        }
        for server in &mut servers {
            assert!(server.wait().expect("wait").success(), "a server failed");
        }

        let text = std::fs::read_to_string(&dump).expect("read the dump");
        let mut seen: Vec<u64> = text
            .lines()
            .map(|line| {
                let params: Value = serde_json::from_str(line)
                    .unwrap_or_else(|e| panic!("a line is not one JSON value ({e}): {line}"));
                params["server"].as_u64().expect("its server")
            })
            .collect();
        seen.sort_unstable();
        assert_eq!(seen, (0..SERVERS as u64).collect::<Vec<_>>());
    }
}
