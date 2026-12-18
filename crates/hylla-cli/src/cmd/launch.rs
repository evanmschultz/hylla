//! `hylla launch`: one agent program started in this terminal under one saved record that
//! holds its name and short id.
//!
//! The command reads its arguments, this folder, the home folder and the search path it was
//! started with, hands them to the core's launch, and prints what the core answers. The core
//! makes every decision and reads no environment, so the values it needs come from here.
//!
//! A person starts a new agent with its type, and may name it with `--name`. The core starts an
//! agent a workflow saved with `--saved`, in the tab it made. `--name` with no type is refused.
//! With none of a type, `--name` and `--saved`, the launch screen asks for each value instead:
//! the type, the start profile, the changes to its call, the prompt and the name
//! ([`crate::cmd::launch_screen`]).
//!
//! `--save-profile` and `--save-component` hand the core a save of the edited call; the core
//! saves it and, unless `--start` is given too, starts nothing. With `--start` the launch is
//! previewed first: a launch the preview refuses, no program found among them, saves nothing and
//! stops as the plain launch stops. A refusal the preview cannot see, such as a taken name or an
//! unreadable prompt file, still comes after the save.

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
#[command(group(
    ArgGroup::new("save")
        .args(["save_profile", "save_component"])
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
    /// Starts the agent whose starting record holds this name, saved before by a workflow; a
    /// record of an earlier boot that holds the name is taken back. The core types this; a
    /// person names a new agent with TYPE and --name.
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
    /// Prints every word of the start line with the row it came from, where each row was found
    /// (this project's rows or your own rows), and the file it would start: the program, or the
    /// first wrapper and the words it is handed. Saves and starts nothing. Exits 1 when that file
    /// is not found.
    #[arg(long, requires = "who")]
    pub preview: bool,
    /// Asks each step of the launch screen as a plain numbered line prompt: no cursor moves and
    /// no colour. This is also the way when input or output is not a terminal.
    #[arg(long, conflicts_with = "who")]
    pub plain: bool,
    /// Words added to the start line, given after `--`. They go where the line says they may.
    #[arg(last = true, value_name = "EXTRA", requires = "who")]
    pub extra: Vec<String>,
    /// The stored start profile this launch uses in place of its type's own. Each start row is
    /// found by its name in this project's rows, then your own rows. A name neither has stops
    /// the launch before anything is saved. Like every change below, it is
    /// kept on the agent's record, so a later --saved start of the same agent asks the same.
    /// A --saved start replaces only the parts it gives, each whole: the profile, the model,
    /// the before text (--set and --unset) or the components (--use, --word, --add and
    /// --drop); the rest stay as kept. Kept component changes count places of the profile as it
    /// stood; when its places, a component at one, or a component --use or --add put in have
    /// changed since, the start is refused
    /// until the component changes are given again or --reset-call is given. A kept call that
    /// no longer makes a line that can start (its profile is gone, a name it unsets is no
    /// longer set), or that this build cannot read, refuses the start the same way and leaves
    /// the record.
    #[arg(long, value_name = "PROFILE", requires = "who")]
    pub profile: Option<String>,
    /// The model that fills the line's {model} slot for this launch, before the start profile's
    /// default model and the agent type's own.
    #[arg(long, value_name = "MODEL", requires = "who")]
    pub model: Option<String>,
    /// Sets NAME=VALUE in the line's before text for this launch: a name it sets already takes
    /// the new value, a new name goes at its end. May be given more than once.
    #[arg(long, value_name = "NAME=VALUE", requires = "who")]
    pub set: Vec<String>,
    /// Takes NAME out of the line's before text for this launch. May be given more than once.
    #[arg(long, value_name = "NAME", requires = "who")]
    pub unset: Vec<String>,
    /// Puts the stored component COMPONENT at PLACE in place of the profile's own, for this
    /// launch. A place is a component's place in the start profile, counted from one.
    #[arg(long = "use", value_name = "PLACE=COMPONENT", requires = "who")]
    pub use_component: Vec<String>,
    /// Gives word WORD of the component at PLACE the literal TEXT for this launch, both counted
    /// from one.
    #[arg(long, value_name = "PLACE.WORD=TEXT", requires = "who")]
    pub word: Vec<String>,
    /// Puts the stored component COMPONENT in before PLACE for this launch; one past the last
    /// place puts it at the end.
    #[arg(long, value_name = "PLACE=COMPONENT", requires = "who")]
    pub add: Vec<String>,
    /// Takes the component at PLACE out of the line for this launch. After every change the
    /// whole line meets each rule a stored profile meets, and one that cannot start is refused
    /// with the reason; --preview shows each changed word tagged so, and each part the changes
    /// take out whole (a dropped place, a before text left empty).
    #[arg(long, value_name = "PLACE", requires = "who")]
    pub drop: Vec<String>,
    /// With --saved: leave out the call the agent's record keeps and start from its type's own
    /// line, with only the changes this launch gives. The record then keeps those.
    #[arg(long, requires = "saved", conflicts_with_all = ["agent_type", "name"])]
    pub reset_call: bool,
    /// Saves this launch's whole edited call (its profile, model and every change above) as
    /// the new start profile NAME, and starts nothing unless --start is given too. Each
    /// component whose words --word gave is first saved as a new start component named
    /// NAME-COMPONENT (COMPONENT is its own name), and the new profile names it at its place; a place a
    /// --save-component saves names that component instead. The default model is --model,
    /// else the profile's own. A --saved start saves the call its record keeps with this
    /// launch's changes laid over it.
    #[arg(
        long,
        value_name = "NAME",
        requires = "who",
        conflicts_with = "preview"
    )]
    pub save_profile: Option<String>,
    /// Saves the edited words of the component at PLACE, a place of the start profile counted
    /// from one, with every --use and --word there applied, as the new start component NAME.
    /// Starts nothing unless --start is given too. May be given more than once.
    #[arg(
        long,
        value_name = "PLACE:NAME",
        requires = "who",
        conflicts_with = "preview"
    )]
    pub save_component: Vec<String>,
    /// With --save-profile or --save-component: a name a stored row already holds is replaced
    /// in place of refused. Without it a taken name is refused and nothing is saved; a start
    /// profile an agent type starts with is refused naming those types. A save for the project
    /// counts a name the project or your own rows hold as taken: with --replace its row stands
    /// in their place in this project, and yours are unchanged.
    #[arg(long, requires = "save")]
    pub replace: bool,
    /// With --save-profile or --save-component: save the rows in your own rows, which every
    /// project reads. Without it they are saved for the project this folder is in (its git
    /// repository, shared by every worktree of it, else this folder), and only launches in that
    /// project read them. A --saved start whose folder Hylla made for it, or a folder that is
    /// not there, is in no project a later launch finds, so its save needs --user.
    #[arg(long, requires = "save")]
    pub user: bool,
    /// With --save-profile or --save-component: start the launch after the save. The launch is
    /// previewed first: a launch the preview refuses, no program found among them, saves nothing.
    /// A refusal the preview cannot see, such as a taken name or an unreadable prompt file, still
    /// comes after the save.
    #[arg(long, requires = "save")]
    pub start: bool,
}

impl LaunchArgs {
    /// The launch's own call as the core takes it, each change as typed.
    #[must_use]
    pub fn call(&self) -> hylla_settings::LaunchCall {
        hylla_settings::LaunchCall {
            reset: self.reset_call,
            profile: self.profile.clone(),
            model: self.model.clone(),
            set: self.set.clone(),
            unset: self.unset.clone(),
            uses: self.use_component.clone(),
            words: self.word.clone(),
            adds: self.add.clone(),
            drops: self.drop.clone(),
        }
    }

    /// What the launch saves of its edited call, each as typed.
    #[must_use]
    pub fn save(&self) -> hylla_settings::CallSave {
        hylla_settings::CallSave {
            profile: self.save_profile.clone(),
            components: self.save_component.clone(),
            replace: self.replace,
            user: self.user,
        }
    }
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
        /// The type's own start profile in this project; empty when none names one.
        type_profile: String,
        /// The project the launch runs in and where each row of the line was found.
        #[serde(flatten)]
        rows: Box<PreviewRows>,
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
        /// The record of an earlier boot whose name a saved start takes back; `None` when it
        /// takes none back. When `no_program` is set (`exit_status` is 1, no program found), the
        /// launch stops before it takes the name back and the record is left as it was, so read
        /// `exit_status` together with this field.
        takes_back: Option<Box<TakesBack>>,
        /// The lines a person reads, in the core's words.
        #[serde(skip)]
        lines: Vec<String>,
        /// This command's exit status, as the core gives it for the preview.
        #[serde(skip)]
        exit: u8,
    },
    /// The edited call was saved as start rows, and nothing was started.
    Saved {
        /// Each start component written, in the order written.
        components: Vec<SavedRow>,
        /// The start profile written, when one was asked for.
        profile: Option<SavedRow>,
        /// The lines a person reads, in the core's words.
        #[serde(skip)]
        lines: Vec<String>,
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
        /// The core's line when the launch took the name over from a record of an earlier boot
        /// before it stopped: that record stays ended. `None` when it took over none.
        #[serde(skip_serializing_if = "Option::is_none")]
        took_over: Option<String>,
    },
}

/// One start row a save wrote.
#[derive(Debug, Serialize)]
pub struct SavedRow {
    /// The row's name.
    pub name: String,
    /// Whether a row of that name was replaced.
    pub replaced: bool,
    /// The project it was saved for; `None` for your own rows.
    pub project: Option<String>,
}

/// The project a previewed launch runs in and where each row of its line was found.
#[derive(Debug, Serialize)]
pub struct PreviewRows {
    /// Where the start profile was found: `project`, `repository_file` or `user`.
    pub profile_home: &'static str,
    /// Each component of the line, once each, in line order, with where it was found.
    pub component_homes: Vec<ComponentHome>,
    /// The project the launch runs in, by its key: the real path of its repository's common git
    /// folder, else of its root folder; `None` for none.
    pub project: Option<String>,
    /// The project's repository file when the launch read one. No launch reads it until a
    /// trust step for its rows is ruled, so it is `None`.
    pub repo_file: Option<PathBuf>,
}

/// The record of an earlier boot whose name a previewed saved start takes back.
#[derive(Debug, Serialize)]
pub struct TakesBack {
    /// The name the record holds.
    pub name: String,
    /// The record's short id.
    pub from: String,
    /// The start folder the record keeps, where the new agent starts.
    pub start_folder: String,
}

/// One component of a previewed line and where it was found.
#[derive(Debug, Serialize)]
pub struct ComponentHome {
    /// The component's name.
    pub component: String,
    /// Where it was found: `project`, `repository_file` or `user`.
    pub home: &'static str,
}

/// One word of a previewed start line.
#[derive(Debug, Serialize)]
pub struct PreviewWord {
    /// The component the word came from; `None` for the before text.
    pub component: Option<String>,
    /// The word, or the whole before text. A value made at the save shows as its slot name in
    /// braces.
    pub text: String,
    /// Whether this launch's own call changed the word.
    pub changed: bool,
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
            Self::Saved { .. } => 0,
        }
    }

    /// Whether the human words go on stderr: an end or a stop shares the terminal with the
    /// program's own output. A preview is the command's answer, so it goes on stdout.
    #[must_use]
    pub fn on_stderr(&self) -> bool {
        !matches!(self, Self::Preview { .. } | Self::Saved { .. })
    }

    /// The words a person reads.
    #[must_use]
    pub fn human(&self) -> String {
        match self {
            Self::Preview { lines, .. } => format!("hylla launch: {}", lines.join("\n")),
            Self::Saved { lines, .. } => lines
                .iter()
                .map(|line| format!("hylla launch: {line}"))
                .collect::<Vec<_>>()
                .join("\n"),
            Self::Ended { words, .. } => format!("hylla launch: {words}"),
            Self::Stopped {
                stop, took_over, ..
            } => match took_over {
                Some(line) => format!("hylla launch: {stop}\nhylla launch: {line}"),
                None => format!("hylla launch: {stop}"),
            },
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
    use hylla_runtime::{launch_preview, save_call};

    /// The refusal of `--name` with no type, after the command's `hylla launch: `.
    const NAME_NEEDS_TYPE: &str = "--name names a new agent and needs its type: hylla launch \
                                   <TYPE> --name=<NAME>. To start an agent a workflow saved, \
                                   the word is --saved=<NAME>.";

    if args.name.is_some() && args.agent_type.is_none() {
        return Ok(LaunchReport::Stopped {
            stop: NAME_NEEDS_TYPE.to_owned(),
            exit: 2,
            name_taken: None,
            took_over: None,
        });
    }
    if args.agent_type.is_none() && args.saved.is_none() {
        return crate::cmd::launch_screen::run(env, args.plain).await;
    }
    let (preview, save, start) = (args.preview, args.save(), args.start);
    let ask = unix::ask(env, args).await?;
    if preview {
        return Ok(match launch_preview(&ask).await {
            Ok(previewed) => unix::preview(previewed),
            Err(err) => unix::stopped(&err),
        });
    }
    if !save.is_empty() {
        if start {
            match launch_preview(&ask).await {
                // The preview found no program: the plain start stops at the same search, and
                // its stop is the report.
                Ok(previewed) if previewed.exit_status() != 0 => {
                    return Ok(unix::start(ask).await);
                }
                Ok(_) => {}
                Err(err) => return Ok(unix::stopped(&err)),
            }
        }
        let saved = match save_call(&ask, &save).await {
            Ok(saved) => saved,
            Err(err) => return Ok(unix::stopped(&err)),
        };
        if !start {
            return Ok(unix::saved(&saved));
        }
        unix::print_saved(&saved);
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
    use hylla_settings::{CallSaved, LineSource, SettingsDb};

    use super::{
        ComponentHome, LaunchArgs, LaunchReport, PreviewRows, PreviewWord, SavedRow, TakesBack,
    };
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
        let call = args.call();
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
            artifact_id: None,
            settings,
            dirs: common::root_dirs(env)?,
            who,
            prompt,
            extra: args.extra,
            home: hylla_config::login_shell::account_home(),
            program: common::own_gate()?,
            search_path: hylla_config::login_shell::search_path(),
            call,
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

    /// Prints the lines a person reads just before the program starts: the core's line for a
    /// name taken over from a record of an earlier boot, when there is one, then what starts.
    pub(super) fn print_starting(starting: &Starting) {
        // A closed stderr must not stop a launch.
        let _ = writeln!(std::io::stderr(), "hylla launch: {}", starting.graph);
        if let Some(took_over) = &starting.took_over {
            // WHY ignored: a closed stderr must not stop the program from starting.
            let _ = writeln!(std::io::stderr(), "hylla launch: {took_over}");
        }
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
                changed: word.changed,
            })
            .collect();
        LaunchReport::Preview {
            type_name: previewed.type_name,
            naming_rule: previewed.naming_rule,
            profile: previewed.profile,
            type_profile: previewed.type_profile,
            rows: Box::new(PreviewRows {
                profile_home: previewed.profile_home.key(),
                component_homes: previewed
                    .component_homes
                    .iter()
                    .map(|(name, home)| ComponentHome {
                        component: name.as_str().to_owned(),
                        home: home.key(),
                    })
                    .collect(),
                project: previewed.project,
                repo_file: previewed.repo_file,
            }),
            words,
            extra_at: previewed.extra_at,
            made_at_save: previewed.made_at_save,
            name: previewed.given_name,
            prompt_from_file: previewed.prompt_from_file,
            program,
            handed_on,
            no_program,
            takes_back: previewed.takes_back.map(|back| {
                Box::new(TakesBack {
                    name: back.name,
                    from: back.from.as_str().to_owned(),
                    start_folder: back.start_folder,
                })
            }),
            lines,
            exit,
        }
    }

    /// The report of a save that started nothing, with the core's lines.
    pub(super) fn saved(saved: &CallSaved) -> LaunchReport {
        let row = |row: &hylla_settings::SavedRow| SavedRow {
            name: row.name.as_str().to_owned(),
            replaced: row.replaced,
            project: row.project.clone(),
        };
        LaunchReport::Saved {
            components: saved.components.iter().map(row).collect(),
            profile: saved.profile.as_ref().map(row),
            lines: saved.lines(),
        }
    }

    /// Prints the core's lines for a save, before the launch it was asked with starts.
    pub(super) fn print_saved(saved: &CallSaved) {
        for line in saved.lines() {
            // WHY ignored: a closed stderr must not stop the program from starting.
            let _ = writeln!(std::io::stderr(), "hylla launch: {line}");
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
            took_over: err.took_over_line(),
        }
    }
}
