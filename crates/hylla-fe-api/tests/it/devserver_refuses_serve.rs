//! A `{hylla}` route names the host's own binary as its agents' MCP server. The devserver serves
//! no MCP, so asked to `serve` it must exit at once naming the fix — never start its HTTP server
//! under an MCP client that then waits for a handshake that never comes.

use std::process::Stdio;
use std::time::{Duration, Instant};

/// Far past a refusal's exit; a devserver that started instead is still running here.
const CEILING: Duration = Duration::from_secs(30);

mod real_program {
    use super::*;

    #[test]
    fn asked_to_serve_it_exits_naming_the_fix_before_starting_anything() {
        let data = tempfile::tempdir().expect("tempdir");
        let mut child = crate::devserver_command()
            .arg("serve")
            .env("HYLLA_DATA_DIR", data.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn the devserver");
        let started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().expect("poll the devserver") {
                break status;
            }
            if started.elapsed() > CEILING {
                // The kill is the cleanup; the panic below is the verdict.
                let _ = child.kill();
                let _ = child.wait();
                panic!("the devserver was still running after {CEILING:?}: it started instead");
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let output = child.wait_with_output().expect("collect output");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!status.success(), "a refusal exits non-zero: {stderr}");
        assert!(
            stderr.contains("does not serve MCP") && stderr.contains("upstream_command"),
            "the refusal must say why and what to change: {stderr}"
        );
        assert!(
            output.stdout.is_empty(),
            "stdout is the MCP client's channel; nothing may reach it: {:?}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert!(
            std::fs::read_dir(data.path())
                .expect("read the data dir")
                .next()
                .is_none(),
            "the refusal wrote state before refusing"
        );
    }
}
