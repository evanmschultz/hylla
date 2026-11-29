//! `hylla launch`: one agent program started in this terminal under one saved record that
//! holds its name and short id.
//!
//! The command reads its arguments, this folder, the home folder and the search path it was
//! started with, hands them to the core's launch, and prints what the core answers. The core
//! makes every decision and reads no environment, so the values it needs come from here.
//!
//! A person starts a new agent with its type, and may name it with `--name`. The core starts an
//! agent a workflow saved with `--saved`, in the tab it made. `--name` with no type is refused.
//! With none of a type, `--name` and `--saved`, the launch screen asks for each value instead
//! ([`crate::cmd::launch_screen`]).

use std::path::PathBuf;

use clap::{ArgGroup, Args};
use serde::Serialize;

use crate::cmd::common::HostEnv;

/// `hylla launch`: a new agent of a type, the starting record a workflow saved, or, with
/// neither, the launch screen.
#[derive(Debug, Args)]
#[command(group(
    ArgGroup::new("who")
        .args(["agent_type", "name", "saved"])
        .multiple(true)
))]
pub struct LaunchArgs {
    /// Starts a new agent of this stored agent type in this folder. Its short id is drawn, and
    /// its name too unless --name gives it, by the type's naming rule. With none of TYPE,
    /// --name and --saved, a screen opens to pick the type, write the first prompt and the extra
    /// words, give the name or leave it to the naming rule, and read the whole call first.
    #[arg(value_name = "TYPE")]
    pub agent_type: Option<String>,
    /// The new agent's name. Without it the name is drawn by the type's naming rule.
    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,
    /// Starts the agent whose starting record holds this name, saved before by a workflow. The
    /// core types this; a person names a new agent with TYPE and --name.
    #[arg(long, value_name = "NAME", conflicts_with_all = ["agent_type", "name"])]
    pub saved: Option<String>,
    /// The first prompt. The program gets it as one argument.
    #[arg(
        long,
        value_name = "TEXT",
        conflicts_with = "prompt_file",
        requires = "who"
    )]
    pub prompt: Option<String>,
    /// A file that holds the first prompt: yours, mode 600, with one name. It is read whole and
    /// removed.
    #[arg(long, value_name = "PATH", requires = "who")]
    pub prompt_file: Option<PathBuf>,
    /// Prints every word of the start line with the row it came from, and the file it would
    /// start: the program, or the first wrapper and the words it is handed. Saves and starts
    /// nothing. Exits 1 when that file is not found.
    #[arg(long, requires = "who")]
    pub preview: bool,
    /// Asks each step of the launch screen as a plain numbered line prompt: no cursor moves and
    /// no colour. This is also the way when input or output is not a terminal.
    #[arg(long, conflicts_with = "who")]
    pub plain: bool,
    /// Words added to the start line, given after `--`. They go where the line says they may.
    #[arg(last = true, value_name = "EXTRA", requires = "who")]
    pub extra: Vec<String>,
    /// The stored start profile this one launch uses in place of its type's own. A name no
    /// stored profile has stops the launch before anything is saved.
    #[arg(long, value_name = "PROFILE", requires = "who")]
    pub profile: Option<String>,
}

/// What `hylla launch` answers: a preview, a program that ran and ended, or a stop.
#[derive(Debug, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum LaunchReport {
    /// What a launch would start. Nothing was saved or started.
    Preview {
        /// The agent type's name.
        type_name: String,
        /// The agent type's naming rule, as stored.
        naming_rule: String,
        /// The start profile whose words make the line: the one --profile named, else the
        /// type's own.
        profile: String,
        /// The type's own start profile, as stored; empty when the type names none.
        type_profile: String,
        /// Every word of the start line, in order, each with its row.
        words: Vec<PreviewWord>,
        /// The index in `words` where extra words go; `None` puts them at the end.
        extra_at: Option<usize>,
        /// The slots whose values are made only when the launch saves.
        made_at_save: Vec<&'static str>,
        /// The name given to the new agent; `None` when the save draws it by the naming rule,
        /// and on a saved start.
        name: Option<String>,
        /// The file the prompt is read from when the launch runs, when one was given.
        prompt_from_file: Option<PathBuf>,
        /// The absolute path of the file the launch would start: the program, or the first
        /// wrapper when the line is wrapped; `None` when none would start.
        program: Option<PathBuf>,
        /// The words the launch hands `program` before the program's own arguments when it is a
        /// wrapper, in order: the later wrapper words, then the program word, as stored. Empty
        /// when the line has no wrapper.
        handed_on: Vec<String>,
        /// The core's words for why no program was found; `None` when one was.
        no_program: Option<String>,
        /// The lines a person reads, in the core's words.
        #[serde(skip)]
        lines: Vec<String>,
        /// This command's exit status, as the core gives it for the preview.
        #[serde(skip)]
        exit: u8,
    },
    /// The program ran and ended.
    Ended {
        /// The core's end line: the name, how the program ended, and a failed end write.
        words: String,
        /// The agent's name, as its record holds it.
        name: String,
        /// The record's short id.
        short_id: String,
        /// How the program ended, in the core's words: `exit N`, `signal N`, or that neither was
        /// read.
        end: String,
        /// This command's exit status, as the core gives it for the program's end.
        exit: u8,
        /// Why the record was not marked ended, when that write failed.
        end_write_error: Option<String>,
    },
    /// The core stopped the launch, with the step, the reason and what it left, or this command
    /// refused the line.
    Stopped {
        /// The core's own words for the stop, or this command's words for a line it refuses.
        stop: String,
        /// This command's exit status: as the core gives it for the stop, 128 and the signal's
        /// number for a launch a terminal signal stopped and 1 for every other stop; 2 for a
        /// line this command refuses, as for its other usage errors.
        exit: u8,
        /// The core's words when the given name is taken: the launch screen then asks for the
        /// name again. `None` for every other stop.
        #[serde(skip)]
        name_taken: Option<String>,
    },
}

/// One word of a previewed start line.
#[derive(Debug, Serialize)]
pub struct PreviewWord {
    /// The component the word came from; `None` for the before text.
    pub component: Option<String>,
    /// The word, or the whole before text. A value made at the save shows as its slot name in
    /// braces.
    pub text: String,
}

impl LaunchReport {
    /// The process exit status: the program's own on an end, the core's on a preview, and the
    /// one [`Self::Stopped`] holds on a stop.
    #[must_use]
    pub fn exit_status(&self) -> u8 {
        match self {
            Self::Preview { exit, .. } | Self::Ended { exit, .. } | Self::Stopped { exit, .. } => {
                *exit
            }
        }
    }

    /// Whether the human words go on stderr: an end or a stop shares the terminal with the
    /// program's own output. A preview is the command's answer, so it goes on stdout.
    #[must_use]
    pub fn on_stderr(&self) -> bool {
        !matches!(self, Self::Preview { .. })
    }

    /// The words a person reads.
    #[must_use]
    pub fn human(&self) -> String {
        match self {
            Self::Preview { lines, .. } => format!("hylla launch: {}", lines.join("\n")),
            Self::Ended { words, .. } => format!("hylla launch: {words}"),
            Self::Stopped { stop, .. } => format!("hylla launch: {stop}"),
        }
    }
}

/// Runs `hylla launch` against this process's folder, home folder and search path. It refuses
/// `--name` with no type before it opens anything. With none of a type, `--name` and `--saved`
/// it runs the launch screen.
///
/// # Errors
/// The data root, the settings store, the running binary, this folder or the prompt file's path
/// cannot be read, or the launch screen cannot use the terminal. A launch the core stops, and
/// `--name` with no type, are no error: each is [`LaunchReport::Stopped`].
#[cfg(unix)]
pub async fn run(env: &HostEnv, args: LaunchArgs) -> anyhow::Result<LaunchReport> {
    use hylla_runtime::launch_preview;

    /// The refusal of `--name` with no type, after the command's `hylla launch: `.
    const NAME_NEEDS_TYPE: &str = "--name names a new agent and needs its type: hylla launch \
                                   <TYPE> --name=<NAME>. To start an agent a workflow saved, \
                                   the word is --saved=<NAME>.";

    if args.name.is_some() && args.agent_type.is_none() {
        return Ok(LaunchReport::Stopped {
            stop: NAME_NEEDS_TYPE.to_owned(),
            exit: 2,
            name_taken: None,
        });
    }
    if args.agent_type.is_none() && args.saved.is_none() {
        return crate::cmd::launch_screen::run(env, args.plain).await;
    }
    let preview = args.preview;
    let ask = unix::ask(env, args).await?;
    if preview {
        return Ok(match launch_preview(&ask).await {
            Ok(previewed) => unix::preview(previewed),
            Err(err) => unix::stopped(&err),
        });
    }
    Ok(unix::start(ask).await)
}

/// Refuses: a launch needs the unix process and signal calls the core makes.
///
/// # Errors
/// Always.
#[cfg(not(unix))]
#[expect(clippy::unused_async, reason = "the unix run awaits")]
pub async fn run(_env: &HostEnv, _args: LaunchArgs) -> anyhow::Result<LaunchReport> {
    anyhow::bail!("hylla launch runs only on macOS and Linux")
}

/// The steps the command and the launch screen share: building the core's ask, starting it,
/// and putting the core's answers into a report.
#[cfg(unix)]
pub(crate) mod unix {
    use std::io::Write as _;

    use anyhow::Context as _;
    use hylla_runtime::{
        LaunchAsk, LaunchCalls, LaunchError, LaunchPreview, LaunchWho, Launched, PreviewProgram,
        PromptFrom, Starting, StopSignal, launch_agent,
    };
    use hylla_settings::{LineSource, SettingsDb};

    use super::{LaunchArgs, LaunchReport, PreviewWord};
    use crate::cmd::common::{self, HostEnv};

    /// What the core takes for `args`, from the data root `env` names and this process.
    pub(super) async fn ask(env: &HostEnv, args: LaunchArgs) -> anyhow::Result<LaunchAsk> {
        ask_with(common::open_settings_db(env).await?, env, args)
    }

    /// What the core takes for `args`, with `settings` already open.
    pub(crate) fn ask_with(
        settings: SettingsDb,
        env: &HostEnv,
        args: LaunchArgs,
    ) -> anyhow::Result<LaunchAsk> {
        let who = match (args.agent_type, args.saved) {
            (Some(name), None) => LaunchWho::Type {
                name,
                start_folder: std::env::current_dir().context("read this folder")?,
                agent_name: args.name,
            },
            (None, Some(name)) => LaunchWho::Saved { name },
            (None, None) => unreachable!("a caller gives TYPE or --saved"),
            (Some(_), Some(_)) => unreachable!("the parser refuses TYPE with --saved"),
        };
        let prompt = match (args.prompt, args.prompt_file) {
            (Some(text), None) => Some(PromptFrom::Text(text)),
            (None, Some(path)) => Some(PromptFrom::File(
                std::path::absolute(&path)
                    .with_context(|| format!("read the prompt file's path {}", path.display()))?,
            )),
            (None, None) => None,
            (Some(_), Some(_)) => unreachable!("the parser refuses both prompt flags"),
        };
        Ok(LaunchAsk {
            settings,
            dirs: common::root_dirs(env)?,
            who,
            prompt,
            extra: args.extra,
            home: hylla_config::login_shell::account_home(),
            program: common::own_gate()?,
            search_path: hylla_config::login_shell::search_path(),
            profile: args.profile,
        })
    }

    /// Starts what `ask` names in this terminal and reports how it ended, or why the core
    /// stopped it.
    pub(crate) async fn start(ask: LaunchAsk) -> LaunchReport {
        start_after(ask, || None).await
    }

    /// [`start`] for a caller that watched the terminal's signals itself until now:
    /// `heard_before` gives the one it heard since it stopped, asked once the launch listens.
    /// The caller asks a watch it made before its own waiting watch and before any start, so a
    /// signal that watch took is still there.
    pub(crate) async fn start_after(
        ask: LaunchAsk,
        heard_before: impl FnOnce() -> Option<StopSignal> + Send,
    ) -> LaunchReport {
        let calls = LaunchCalls {
            starting: Box::new(print_starting),
            stopping: Box::new(print_stopping),
            heard_before: Box::new(heard_before),
        };
        match launch_agent(ask, calls).await {
            Ok(launched) => ended(launched),
            Err(err) => stopped(&err),
        }
    }

    /// Prints the line a person reads just before the program starts.
    pub(super) fn print_starting(starting: &Starting) {
        // WHY ignored: a closed stderr must not stop the program from starting.
        let _ = writeln!(
            std::io::stderr(),
            "hylla launch: {} (short id {}), type {}, in {}",
            starting.name,
            starting.short_id,
            starting.type_name,
            starting.folder.display()
        );
    }

    /// Prints, at once, the core's line for a terminal signal that arrived before the program
    /// started, as the command's other lines are printed.
    fn print_stopping(words: &str) {
        // WHY ignored: a closed stderr must not stop the launch from stopping.
        let _ = writeln!(std::io::stderr(), "hylla launch: {words}");
    }

    /// The report of a preview, with the core's lines and exit status.
    pub(super) fn preview(previewed: LaunchPreview) -> LaunchReport {
        let lines = previewed.lines();
        let exit = previewed.exit_status();
        let (program, handed_on, no_program) = match previewed.program {
            PreviewProgram::Found(path) => (Some(path), Vec::new(), None),
            PreviewProgram::Wrapped { wrapper, hands_on } => (Some(wrapper), hands_on, None),
            PreviewProgram::NoProgram(words) => (None, Vec::new(), Some(words)),
        };
        let words = previewed
            .words
            .into_iter()
            .map(|word| PreviewWord {
                component: match word.source {
                    LineSource::Before => None,
                    LineSource::Component(name) => Some(name.as_str().to_owned()),
                },
                text: word.text,
            })
            .collect();
        LaunchReport::Preview {
            type_name: previewed.type_name,
            naming_rule: previewed.naming_rule,
            profile: previewed.profile,
            type_profile: previewed.type_profile,
            words,
            extra_at: previewed.extra_at,
            made_at_save: previewed.made_at_save,
            name: previewed.given_name,
            prompt_from_file: previewed.prompt_from_file,
            program,
            handed_on,
            no_program,
            lines,
            exit,
        }
    }

    /// The report of a program that ran and ended, in the core's words.
    pub(super) fn ended(launched: Launched) -> LaunchReport {
        LaunchReport::Ended {
            words: launched.to_string(),
            end: launched.end.to_string(),
            exit: launched.end.exit_status(),
            end_write_error: launched.end_write_words(),
            short_id: launched.short_id.to_string(),
            name: launched.name,
        }
    }

    /// The report of a stop, in the core's words.
    pub(super) fn stopped(err: &LaunchError) -> LaunchReport {
        LaunchReport::Stopped {
            stop: err.to_string(),
            exit: err.exit_status(),
            name_taken: err.name_taken(),
        }
    }
}
