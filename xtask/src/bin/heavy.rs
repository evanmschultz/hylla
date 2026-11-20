//! `heavy`: the heavy queue's thin client. It sends one request over the service's socket and
//! turns the reply into output and an exit code; it decides nothing itself.
//!
//! Every command but `serve` sends the requester's credential, read from `HEAVY_CREDENTIAL`. The
//! environment hides it no better than an argument from this user's own processes (`ps -E` shows
//! it on macOS), and every caller here is this user; a production issuer must choose a private
//! delivery, such as an inherited file descriptor or an owner-only file. This build has no trusted
//! issuer, so nothing issues a credential, those commands refuse to run without one, and `serve`
//! refuses to start.
//!
//! Exit codes: a run's own code for an ok or failed run; 70 for a run that ended without one; 69
//! for no service, or a service gone before the end; 75 for a result of a run not yet finished; 77
//! for a denial; 124 for a wait that timed out; 64 for a usage error; 1 for a service error. A
//! program may return any of these itself, so the last stderr line, `heavy: r<N> <state> exit
//! <code>`, is the authoritative result.

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    cli::main()
}

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    eprintln!("heavy: macOS only");
    std::process::ExitCode::from(69)
}

#[cfg(target_os = "macos")]
mod cli {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::process::ExitCode;

    use xtask::heavy_queue::identity::Credential;
    use xtask::heavy_queue::outbox::EventId;
    use xtask::heavy_queue::protocol::{self, Client, ListView, Op, Reply, RunRow, exit};
    use xtask::heavy_queue::store::RunId;

    /// The socket in the state folder the queue's config names on this Mac; `--socket` points
    /// elsewhere.
    const DEFAULT_SOCKET: &str = "/Volumes/HyllaBuild/heavy-queue/sock";

    /// Where the requester's credential comes from.
    const CREDENTIAL_ENV: &str = "HEAVY_CREDENTIAL";

    const USAGE: &str = "usage: heavy [--socket <path>] <command>
  serve
  submit --holder <h> --key <k> --checkout <abs> [--env K=V]... -- <program> [args...]
  run    --holder <h> --key <k> --checkout <abs> [--env K=V]... [--timeout S] [--json] -- <program> [args...]
  wait   <id> [--timeout S] [--json]
  result <id> [--json]
  list   [--json]
  notices --holder <h> [--claim]
  notice-ack <event id> --holder <h> --item <board entry id>
  notice-uncertain <event id> --holder <h> --reason <text>
Every command but serve needs the requester's credential in HEAVY_CREDENTIAL.";

    pub fn main() -> ExitCode {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let code = match run(&args) {
            Ok(code) => code,
            Err(Stop::Usage(usage)) => {
                eprintln!("heavy: {usage}\n{USAGE}");
                exit::USAGE
            }
            Err(Stop::NoCredential) => {
                eprintln!(
                    "heavy: no credential in {CREDENTIAL_ENV}; no trusted issuer in this build \
                     issues one"
                );
                exit::ERROR
            }
        };
        ExitCode::from(u8::try_from(code.clamp(0, 255)).unwrap_or(u8::MAX))
    }

    /// Why a command stopped before it reached the service.
    enum Stop {
        Usage(String),
        NoCredential,
    }

    impl From<String> for Stop {
        fn from(usage: String) -> Self {
            Stop::Usage(usage)
        }
    }

    impl From<&str> for Stop {
        fn from(usage: &str) -> Self {
            Stop::Usage(usage.into())
        }
    }

    /// The requester's credential from [`CREDENTIAL_ENV`].
    fn credential() -> Result<Credential, Stop> {
        match std::env::var(CREDENTIAL_ENV) {
            Ok(text) if !text.is_empty() => Ok(Credential::new(text)),
            _ => Err(Stop::NoCredential),
        }
    }

    /// Runs one command; `Err` stops it before the service.
    fn run(args: &[String]) -> Result<i32, Stop> {
        let (socket, args) = match args {
            [flag, path, rest @ ..] if flag == "--socket" => (PathBuf::from(path), rest),
            _ => (PathBuf::from(DEFAULT_SOCKET), args),
        };
        let Some((command, rest)) = args.split_first() else {
            return Err("no command".into());
        };
        match command.as_str() {
            "serve" => {
                eprintln!("heavy: serve: no trusted issuer in this build");
                Ok(exit::ERROR)
            }
            "submit" => {
                let submit = parse_submit(rest)?;
                if submit.timeout.is_some() || submit.json {
                    return Err("submit takes no --timeout or --json".into());
                }
                Ok(with_client(&socket, |client| {
                    match client.call(&submit.op) {
                        Ok(reply) => print_submitted(&reply),
                        Err(e) => client_error(&e),
                    }
                }))
            }
            "run" => {
                let submit = parse_submit(rest)?;
                let credential = submit.credential.clone();
                Ok(with_client(&socket, |client| {
                    let reply = match client.call(&submit.op) {
                        Ok(reply) => reply,
                        Err(e) => return client_error(&e),
                    };
                    let Reply::Submitted { id, .. } = reply else {
                        return print_submitted(&reply);
                    };
                    print_submitted(&reply);
                    wait_for(client, &credential, id, submit.timeout, submit.json)
                }))
            }
            "wait" => {
                let (id, flags) = id_and_flags(rest)?;
                let flags = Flags::parse(flags, &["--timeout", "--json"])?;
                let credential = credential()?;
                Ok(with_client(&socket, |client| {
                    wait_for(client, &credential, id, flags.timeout, flags.json)
                }))
            }
            "result" => {
                let (id, flags) = id_and_flags(rest)?;
                let flags = Flags::parse(flags, &["--json"])?;
                let credential = credential()?;
                Ok(with_client(&socket, |client| {
                    match client.call(&Op::RunResult { credential, id }) {
                        Ok(reply) => print_result(&reply, flags.json),
                        Err(e) => client_error(&e),
                    }
                }))
            }
            "list" => {
                let flags = Flags::parse(rest, &["--json"])?;
                let credential = credential()?;
                Ok(with_client(&socket, |client| {
                    match client.call(&Op::List { credential }) {
                        Ok(Reply::List { view }) => {
                            if flags.json {
                                print_json(&view);
                            } else {
                                print_list(&view);
                            }
                            0
                        }
                        Ok(other) => print_other(&other),
                        Err(e) => client_error(&e),
                    }
                }))
            }
            "notices" => {
                let flags = Flags::parse(rest, &["--holder", "--claim"])?;
                let holder = flags.holder.ok_or("notices needs --holder")?;
                let credential = credential()?;
                // A claim marks each pending notice maybe sent; a plain look marks nothing.
                let op = if flags.claim {
                    Op::NoticesClaim { credential, holder }
                } else {
                    Op::Notices { credential, holder }
                };
                Ok(with_client(&socket, |client| match client.call(&op) {
                    Ok(Reply::Notices { records }) => {
                        for record in &records {
                            print_json(record);
                        }
                        0
                    }
                    Ok(other) => print_other(&other),
                    Err(e) => client_error(&e),
                }))
            }
            "notice-ack" | "notice-uncertain" => {
                let Some((event, flags)) = rest.split_first() else {
                    return Err(format!("{command} needs an event id").into());
                };
                let event = EventId(event.clone());
                let op = if command == "notice-ack" {
                    let flags = Flags::parse(flags, &["--holder", "--item"])?;
                    let holder = flags.holder.ok_or("notice-ack needs --holder")?;
                    let item = flags.item.ok_or("notice-ack needs --item")?;
                    Op::NoticeAck {
                        credential: credential()?,
                        event,
                        holder,
                        item,
                    }
                } else {
                    let flags = Flags::parse(flags, &["--holder", "--reason"])?;
                    let holder = flags.holder.ok_or("notice-uncertain needs --holder")?;
                    let reason = flags.reason.ok_or("notice-uncertain needs --reason")?;
                    Op::NoticeUncertain {
                        credential: credential()?,
                        event,
                        holder,
                        reason,
                    }
                };
                Ok(with_client(&socket, |client| match client.call(&op) {
                    Ok(Reply::NoticeSettled { event, delivery }) => {
                        print_json(&serde_json::json!({ "event": event, "delivery": delivery }));
                        0
                    }
                    Ok(other) => print_other(&other),
                    Err(e) => client_error(&e),
                }))
            }
            other => Err(format!("unknown command {other:?}").into()),
        }
    }

    struct SubmitArgs {
        op: Op,
        credential: Credential,
        timeout: Option<u64>,
        json: bool,
    }

    fn parse_submit(args: &[String]) -> Result<SubmitArgs, Stop> {
        let Some(split) = args.iter().position(|a| a == "--") else {
            return Err("the program goes after `--`".into());
        };
        let argv = args[split + 1..].to_vec();
        if argv.is_empty() {
            return Err("no program after `--`".into());
        }
        let flags = Flags::parse(
            &args[..split],
            &[
                "--holder",
                "--key",
                "--checkout",
                "--env",
                "--timeout",
                "--json",
            ],
        )?;
        let holder = flags.holder.ok_or("--holder is required")?;
        let key = flags.key.ok_or("--key is required")?;
        let checkout = flags.checkout.ok_or("--checkout is required")?;
        let credential = credential()?;
        Ok(SubmitArgs {
            op: Op::Submit {
                credential: credential.clone(),
                holder,
                key,
                checkout,
                argv,
                env: flags.env,
            },
            timeout: flags.timeout,
            json: flags.json,
            credential,
        })
    }

    #[derive(Default)]
    struct Flags {
        holder: Option<String>,
        key: Option<String>,
        checkout: Option<PathBuf>,
        env: BTreeMap<String, String>,
        timeout: Option<u64>,
        json: bool,
        claim: bool,
        item: Option<String>,
        reason: Option<String>,
    }

    impl Flags {
        /// Reads the flags in `allowed`; any other argument is a usage error.
        fn parse(args: &[String], allowed: &[&str]) -> Result<Self, String> {
            let mut flags = Flags::default();
            let mut args = args.iter();
            while let Some(arg) = args.next() {
                if !allowed.contains(&arg.as_str()) {
                    return Err(format!("unexpected argument {arg:?}"));
                }
                if arg == "--json" {
                    flags.json = true;
                    continue;
                }
                if arg == "--claim" {
                    flags.claim = true;
                    continue;
                }
                let value = args
                    .next()
                    .cloned()
                    .ok_or_else(|| format!("{arg} needs a value"))?;
                match arg.as_str() {
                    "--holder" => flags.holder = Some(value),
                    "--key" => flags.key = Some(value),
                    "--checkout" => flags.checkout = Some(PathBuf::from(value)),
                    "--env" => {
                        let (k, v) = value
                            .split_once('=')
                            .ok_or_else(|| format!("--env {value:?} is not K=V"))?;
                        flags.env.insert(k.to_string(), v.to_string());
                    }
                    "--timeout" => {
                        flags.timeout =
                            Some(value.parse().map_err(|_| {
                                format!("--timeout {value:?} is not whole seconds")
                            })?);
                    }
                    "--item" => flags.item = Some(value),
                    "--reason" => flags.reason = Some(value),
                    _ => return Err(format!("unexpected argument {arg:?}")),
                }
            }
            Ok(flags)
        }
    }

    fn id_and_flags(args: &[String]) -> Result<(RunId, &[String]), String> {
        let Some((id, flags)) = args.split_first() else {
            return Err("a run id is required".into());
        };
        let number = id.strip_prefix('r').unwrap_or(id);
        let id = number
            .parse()
            .map(RunId)
            .map_err(|_| format!("{id:?} is not a run id"))?;
        Ok((id, flags))
    }

    fn with_client(socket: &std::path::Path, act: impl FnOnce(&mut Client) -> i32) -> i32 {
        match Client::connect(socket) {
            Ok(mut client) => act(&mut client),
            Err(e) => client_error(&e),
        }
    }

    fn client_error(e: &protocol::ClientError) -> i32 {
        eprintln!("heavy: {e}");
        e.exit_code()
    }

    fn print_submitted(reply: &Reply) -> i32 {
        match reply {
            Reply::Submitted { id, state, dedup } => {
                let again = if *dedup { " (same key, same run)" } else { "" };
                println!("{id} {state}{again}");
                0
            }
            other => print_other(other),
        }
    }

    fn wait_for(
        client: &mut Client,
        credential: &Credential,
        id: RunId,
        timeout: Option<u64>,
        json: bool,
    ) -> i32 {
        let reply = client.wait(credential, id, timeout, |progress| {
            if let Reply::Waiting { id, state, hold } = progress {
                match hold {
                    Some(hold) => eprintln!("heavy: {id} {state}: {hold}"),
                    None => eprintln!("heavy: {id} {state}"),
                }
            }
        });
        match reply {
            Ok(reply @ Reply::End { .. }) => {
                if json {
                    print_json(&reply);
                }
                let Reply::End {
                    id, state, reason, ..
                } = &reply
                else {
                    return exit::ERROR;
                };
                if let Some(reason) = reason {
                    eprintln!("heavy: {id} {reason}");
                }
                let code = protocol::exit_code(&reply);
                eprintln!("{}", protocol::end_line(*id, *state, code));
                code
            }
            Ok(Reply::Timeout { id, state }) => {
                eprintln!("heavy: {id} still {state} at the timeout");
                exit::TIMEOUT
            }
            Ok(other) => print_other(&other),
            Err(e) => client_error(&e),
        }
    }

    fn print_result(reply: &Reply, json: bool) -> i32 {
        match reply {
            Reply::RunResult { meta } => {
                if json {
                    print_json(meta);
                }
                if let Some(reason) = &meta.reason {
                    eprintln!("heavy: {} {reason}", meta.id);
                }
                let code = protocol::exit_code(reply);
                eprintln!("{}", protocol::end_line(meta.id, meta.state, code));
                code
            }
            Reply::NotFinished { id, state } => {
                eprintln!("heavy: {id} still {state}");
                exit::NOT_FINISHED
            }
            other => print_other(other),
        }
    }

    fn print_other(reply: &Reply) -> i32 {
        match reply {
            Reply::Denied { reason } => eprintln!("heavy: denied: {reason}"),
            Reply::Error { message } => eprintln!("heavy: error: {message}"),
            Reply::Refused { reason } => eprintln!("heavy: refused: {reason}"),
            other => {
                eprintln!("heavy: unexpected reply {other:?}");
                return exit::ERROR;
            }
        }
        protocol::exit_code(reply)
    }

    fn print_json<T: serde::Serialize>(value: &T) {
        match serde_json::to_string(value) {
            Ok(line) => println!("{line}"),
            Err(e) => eprintln!("heavy: cannot encode a reply: {e}"),
        }
    }

    fn print_list(view: &ListView) {
        println!(
            "serving pid {}, {} waiting clients",
            view.serving_pid, view.waiters
        );
        match &view.scheduler {
            Some(down) => println!("scheduler: {down}"),
            None => println!("scheduler: running"),
        }
        match &view.hold {
            Some(hold) => println!("held: {hold}"),
            None => println!("held: no"),
        }
        for (title, rows) in [
            ("running", &view.running),
            ("queued", &view.queued),
            ("lost", &view.lost),
            ("held", &view.held),
            ("finished", &view.finished),
        ] {
            println!("{title}: {}", rows.len());
            for row in rows {
                println!("  {}", row_line(row));
            }
        }
        let others = &view.others;
        println!(
            "other sessions' runs: {} running, {} queued, {} lost, {} held, {} finished",
            others.running, others.queued, others.lost, others.held, others.finished
        );
        if view.broken_notices > 0 {
            println!(
                "broken notices files: {} (the service's audit log names each)",
                view.broken_notices
            );
        }
    }

    fn row_line(row: &RunRow) -> String {
        let mut line = format!(
            "{} {} {} age {}s {} {}",
            row.id,
            row.holder,
            row.state,
            row.age_secs,
            row.checkout.display(),
            row.argv.join(" ")
        );
        if let Some(slot) = &row.slot {
            line.push_str(&format!(" slot {}", slot.display()));
        }
        if let (Some(pid), Some(pgid)) = (row.child_pid, row.pgid) {
            line.push_str(&format!(" pid {pid} pgid {pgid}"));
        }
        if let Some(code) = row.code {
            line.push_str(&format!(" exit {code}"));
        }
        if let Some(reason) = &row.reason {
            line.push_str(&format!(" ({reason})"));
        }
        if let Some(held) = &row.held {
            line.push_str(&format!(" slot held: {held}"));
        }
        line
    }
}
