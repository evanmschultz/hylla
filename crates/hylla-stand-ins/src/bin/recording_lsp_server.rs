//! A language server stand-in that records the `initialize` params it is sent.
//!
//! Run as `recording_lsp_server <dump>`. It speaks LSP over stdio: it appends each
//! `initialize` request's params to `<dump>`, one JSON value per line, answers it with empty
//! capabilities, answers `shutdown`, and leaves on `exit` or when its input ends. It also exits
//! with code 32 if it tries to reply after its output pipe closes. Every other message gets no answer.
//! Tests read the dump to check which declarations reached the wire. They do not need an
//! installed language server.

use std::io::{BufRead, BufReader, Write};

use serde_json::{Value, json};

fn main() {
    let dump = std::env::args_os()
        .nth(1)
        .expect("usage: recording_lsp_server <dump>");
    let mut input = BufReader::new(std::io::stdin().lock());
    let mut output = std::io::stdout().lock();
    while let Some(message) = read(&mut input) {
        let id = message.get("id").cloned();
        match message.get("method").and_then(Value::as_str) {
            Some("initialize") => {
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                let mut file = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&dump)
                    .expect("open the dump");
                record(&mut file, &params);
                write(
                    &mut output,
                    &json!({"jsonrpc": "2.0", "id": id, "result": {"capabilities": {}}}),
                );
            }
            Some("shutdown") => {
                write(
                    &mut output,
                    &json!({"jsonrpc": "2.0", "id": id, "result": null}),
                );
            }
            Some("exit") => break,
            _ => {}
        }
    }
}

/// Appends `params` and its newline to `dump` in one write call.
///
/// Several servers of one test share the dump. On a file opened to append, each write lands
/// whole at the end, so one write per record keeps every line one JSON value; formatting the
/// value straight into the file would write it piece by piece, and the pieces of two servers
/// would mix.
fn record(dump: &mut impl Write, params: &Value) {
    let mut line = params.to_string().into_bytes();
    line.push(b'\n');
    dump.write_all(&line).expect("record the params");
}

/// The next framed message, or `None` when the input has ended.
fn read(input: &mut impl BufRead) -> Option<Value> {
    let mut length = 0;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).expect("read a header") == 0 {
            return None;
        }
        let line = line.trim();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().expect("a numeric Content-Length");
        }
    }
    let mut body = vec![0; length];
    input.read_exact(&mut body).expect("read the body");
    Some(serde_json::from_slice(&body).expect("a JSON body"))
}

fn write(output: &mut impl Write, message: &Value) {
    let body = message.to_string();
    if let Err(error) =
        write!(output, "Content-Length: {}\r\n\r\n{body}", body.len()).and_then(|()| output.flush())
    {
        if error.kind() == std::io::ErrorKind::BrokenPipe {
            std::process::exit(32);
        }
        panic!("send a reply: {error}");
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use serde_json::json;

    /// A writer that keeps each write call apart.
    #[derive(Default)]
    struct Calls(Vec<Vec<u8>>);

    impl Write for Calls {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.push(buf.to_vec());
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_record_is_one_whole_line_in_one_write() {
        let params =
            json!({"processId": 1234, "rootUri": "file:///a", "capabilities": {"x": [1, 2]}});
        let mut dump = Calls::default();
        super::record(&mut dump, &params);
        assert_eq!(dump.0.len(), 1, "one write call per record: {:?}", dump.0);
        let line = dump.0[0].strip_suffix(b"\n").expect("ends in a newline");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(line).expect("one JSON value"),
            params
        );

        // Control: formatting the value straight into the writer, as the dump was written
        // before, takes many write calls, which two servers sharing the dump interleave.
        let mut piecewise = Calls::default();
        writeln!(piecewise, "{params}").expect("format");
        assert!(
            piecewise.0.len() > 1,
            "the control no longer splits: {:?}",
            piecewise.0
        );
    }
}
