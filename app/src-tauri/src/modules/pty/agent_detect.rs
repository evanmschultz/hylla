const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
const OSC_INTRO: u8 = b']';
const ST_FINAL: u8 = b'\\';

const OSC_MAX: usize = 2048;

const DEFAULT_AGENTS: &[&str] = &["claude", "codex", "gemini"];

// OSC 777 marker our agent hooks emit: 3-field `<marker><event>` (Claude) or
// 4-field `<marker><agent>;<event>` (Codex/Gemini). One source with the hook
// writer, so what is installed is what is parsed.
const HOOK_MARKER: &[u8] = crate::modules::agent::MARKER.as_bytes();
const IDLE_EVENT: &[u8] = crate::modules::agent::IDLE_EVENT.as_bytes();

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Ground,
    Esc,
    Osc,
    OscEsc,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Status {
    Working,
    Waiting,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Transition {
    Started {
        agent: String,
    },
    Working,
    Attention,
    /// A wait the agent's hook marked as its idle prompt: the turn ended and
    /// nothing was asked.
    Idle,
    Finished,
    Exited,
}

#[derive(Clone, serde::Serialize)]
pub struct AgentSignal {
    pub id: u32,
    pub kind: &'static str,
    pub agent: Option<String>,
    /// An `attention` that is the agent's idle prompt.
    pub idle: bool,
}

impl Transition {
    pub fn into_signal(self, id: u32) -> AgentSignal {
        let (kind, agent, idle) = match self {
            Transition::Started { agent } => ("started", Some(agent), false),
            Transition::Working => ("working", None, false),
            Transition::Attention => ("attention", None, false),
            Transition::Idle => ("attention", None, true),
            Transition::Finished => ("finished", None, false),
            Transition::Exited => ("exited", None, false),
        };
        AgentSignal {
            id,
            kind,
            agent,
            idle,
        }
    }
}

/// Where the agent in one terminal stands, as its signals so far leave it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentNow {
    agent: String,
    /// `working`, `attention` or `finished`: the last signal's kind.
    state: &'static str,
    idle: bool,
    /// Read from the history the terminal was attached with; no live signal
    /// has moved it since.
    replayed: bool,
}

impl AgentNow {
    /// `now` once `signal` has happened: `None` while no agent runs.
    pub fn after(now: Option<Self>, signal: &AgentSignal) -> Option<Self> {
        match (signal.kind, &signal.agent) {
            ("started", Some(agent)) => Some(Self {
                agent: agent.clone(),
                state: "working",
                idle: false,
                replayed: false,
            }),
            ("exited", _) => None,
            (state, _) => now.map(|now| Self {
                state,
                idle: signal.idle,
                replayed: false,
                ..now
            }),
        }
    }
}

/// The whole of where terminal `id`'s agent stands, for a listener that
/// missed the signals that put it there.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AgentNowSignal {
    pub id: u32,
    /// Always `now`, apart from every live signal's kind.
    pub kind: &'static str,
    /// `None` while no agent runs in the terminal.
    pub agent: Option<String>,
    pub state: Option<&'static str>,
    pub idle: bool,
    /// Read from the history the terminal was attached with, and told once
    /// before its live signals: the page shows it as a notice only.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub replayed: bool,
}

impl AgentNowSignal {
    pub fn of(id: u32, now: Option<&AgentNow>) -> Self {
        Self {
            id,
            kind: "now",
            agent: now.map(|n| n.agent.clone()),
            state: now.map(|n| n.state),
            idle: now.is_some_and(|n| n.idle),
            replayed: false,
        }
    }

    /// Where terminal `id`'s agent stands, marked `replayed` while that is
    /// where its attached history left it and no live signal has come since.
    pub fn standing(id: u32, now: Option<&AgentNow>) -> Self {
        Self {
            replayed: now.is_some_and(|n| n.replayed),
            ..Self::of(id, now)
        }
    }
}

pub struct AgentDetector {
    agents: Vec<String>,
    state: State,
    osc: Vec<u8>,
    armed: bool,
    status: Status,
    /// The person typed into this terminal while it waited.
    answered: bool,
    /// A command started or ended since this was last taken.
    program_changed: bool,
}

impl AgentDetector {
    pub fn new() -> Self {
        Self::with_agents(DEFAULT_AGENTS.iter().map(|s| s.to_string()).collect())
    }

    /// A detector that has read `replay`, the history a terminal was attached
    /// with, telling no signal, and where terminal `id`'s agent stood at its
    /// end. The live feed goes on from there, so a wait the history ends in
    /// is closed by the next live `working`.
    pub fn from_replay(replay: &[u8], id: u32) -> (Self, Option<AgentNow>) {
        let mut detector = Self::new();
        let mut now = None;
        detector.process(replay, |t| {
            now = AgentNow::after(now.take(), &t.into_signal(id))
        });
        // A command the history saw start or end is no change to tell now.
        detector.take_program_change();
        let now = now.map(|now| AgentNow {
            replayed: true,
            ..now
        });
        (detector, now)
    }

    pub fn with_agents(agents: Vec<String>) -> Self {
        Self {
            agents,
            state: State::Ground,
            osc: Vec::new(),
            armed: false,
            status: Status::Working,
            answered: false,
            program_changed: false,
        }
    }

    /// True once after the shell marked a command starting or ending: the
    /// program in the terminal's foreground is another one now.
    pub fn take_program_change(&mut self) -> bool {
        std::mem::take(&mut self.program_changed)
    }

    /// The person typed into this terminal. A wait they answered is over, so
    /// the agent asking again is a new wait: it reads as working first. That
    /// is what separates a second approval prompt in one turn from a hook
    /// repeating the first one, which carries no answer in between.
    pub fn person_answered(&mut self) {
        if self.armed && self.status == Status::Waiting {
            self.answered = true;
        }
    }

    /// Feed a chunk of raw PTY output. Transitions come only from OSC sequences
    /// (`133` prompt boundaries, our `777` hook marker), never from raw output,
    /// so a TUI agent that repaints continuously never flaps working/waiting.
    pub fn process<F: FnMut(Transition)>(&mut self, input: &[u8], mut emit: F) {
        if self.state == State::Ground && !input.contains(&ESC) {
            return;
        }

        for &b in input {
            match self.state {
                State::Ground => {
                    if b == ESC {
                        self.state = State::Esc;
                    }
                }
                State::Esc => match b {
                    OSC_INTRO => {
                        self.state = State::Osc;
                        self.osc.clear();
                    }
                    ESC => {}
                    _ => self.state = State::Ground,
                },
                State::Osc => match b {
                    BEL => {
                        self.finish_osc(&mut emit);
                        self.state = State::Ground;
                    }
                    ESC => self.state = State::OscEsc,
                    _ => {
                        if self.osc.len() < OSC_MAX {
                            self.osc.push(b);
                        } else {
                            self.osc.clear();
                            self.state = State::Ground;
                        }
                    }
                },
                State::OscEsc => match b {
                    ST_FINAL => {
                        self.finish_osc(&mut emit);
                        self.state = State::Ground;
                    }
                    ESC => {}
                    _ => {
                        self.osc.clear();
                        self.state = State::Ground;
                    }
                },
            }
        }
    }

    /// Called when the underlying PTY closes. Reports the agent as exited so the
    /// UI doesn't leave a stale entry if the shell died mid-command.
    pub fn finish<F: FnMut(Transition)>(&mut self, mut emit: F) {
        if self.armed {
            self.disarm();
            emit(Transition::Exited);
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
        self.status = Status::Working;
        self.answered = false;
    }

    fn attention<F: FnMut(Transition)>(&mut self, emit: &mut F) {
        self.wait(Transition::Attention, emit);
    }

    /// A wait, reported as `wait`: an answered one before it is over, so this
    /// one reads as working first.
    fn wait<F: FnMut(Transition)>(&mut self, wait: Transition, emit: &mut F) {
        if std::mem::take(&mut self.answered) {
            emit(Transition::Working);
        }
        self.status = Status::Waiting;
        emit(wait);
    }

    fn finish_osc<F: FnMut(Transition)>(&mut self, emit: &mut F) {
        let body = std::mem::take(&mut self.osc);
        let (ps, pt) = match body.iter().position(|&c| c == b';') {
            Some(i) => (&body[..i], &body[i + 1..]),
            None => (&body[..], &body[0..0]),
        };
        match ps {
            b"133" => self.handle_osc133(pt, emit),
            // OSC 9;4 is taskbar progress, not a notification.
            b"9" if !pt.starts_with(b"4;") && pt != b"4" => self.generic_attention(emit),
            b"777" => self.handle_osc777(pt, emit),
            _ => {}
        }
    }

    fn handle_osc777<F: FnMut(Transition)>(&mut self, pt: &[u8], emit: &mut F) {
        if let Some(tail) = pt.strip_prefix(HOOK_MARKER) {
            // PTY output is untrusted: only self-arm for known agents.
            let (agent, event) = match tail.iter().position(|&c| c == b';') {
                Some(i) => {
                    let Ok(name) = std::str::from_utf8(&tail[..i]) else {
                        return;
                    };
                    if !self.agents.iter().any(|a| a == name) {
                        return;
                    }
                    (name, &tail[i + 1..])
                }
                None => ("claude", tail),
            };
            // Self-arms when no shell preexec fired (bash, Windows, tmux).
            match event {
                b"working" => {
                    self.ensure_armed(agent, emit);
                    self.set_working(emit);
                }
                b"attention" => {
                    self.ensure_armed(agent, emit);
                    self.attention(emit);
                }
                e if e == IDLE_EVENT => {
                    self.ensure_armed(agent, emit);
                    self.wait(Transition::Idle, emit);
                }
                b"finished" => {
                    self.ensure_armed(agent, emit);
                    self.status = Status::Waiting;
                    self.answered = false;
                    emit(Transition::Finished);
                }
                _ => {}
            }
            return;
        }
        self.generic_attention(emit);
    }

    fn handle_osc133<F: FnMut(Transition)>(&mut self, pt: &[u8], emit: &mut F) {
        if matches!(pt.first(), Some(b'C' | b'D')) {
            self.program_changed = true;
        }
        match pt.first() {
            Some(b'C') => {
                if self.armed {
                    return;
                }
                let cmd = pt.strip_prefix(b"C;").unwrap_or(b"");
                if let Some(agent) = self.match_agent(cmd) {
                    self.armed = true;
                    self.status = Status::Working;
                    emit(Transition::Started { agent });
                }
            }
            Some(b'D') if self.armed => {
                self.disarm();
                emit(Transition::Exited);
            }
            _ => {}
        }
    }

    fn ensure_armed<F: FnMut(Transition)>(&mut self, agent: &str, emit: &mut F) {
        if !self.armed {
            self.armed = true;
            self.status = Status::Working;
            emit(Transition::Started {
                agent: agent.to_string(),
            });
        }
    }

    fn set_working<F: FnMut(Transition)>(&mut self, emit: &mut F) {
        self.answered = false;
        if self.status != Status::Working {
            self.status = Status::Working;
            emit(Transition::Working);
        }
    }

    fn generic_attention<F: FnMut(Transition)>(&mut self, emit: &mut F) {
        if self.armed {
            self.attention(emit);
        }
    }

    fn match_agent(&self, cmd: &[u8]) -> Option<String> {
        let cmd = std::str::from_utf8(cmd).ok()?;
        for token in cmd.split_whitespace() {
            if token.starts_with('-') {
                continue;
            }
            let base = token.rsplit(['/', '\\']).next().unwrap_or(token);
            if let Some(agent) = self.agents.iter().find(|a| {
                base.strip_prefix(a.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
            }) {
                return Some(agent.clone());
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(d: &mut AgentDetector, input: &[u8]) -> Vec<Transition> {
        let mut out = Vec::new();
        d.process(input, |t| out.push(t));
        out
    }

    fn osc(body: &str) -> Vec<u8> {
        let mut v = vec![ESC, OSC_INTRO];
        v.extend_from_slice(body.as_bytes());
        v.extend_from_slice(&[ESC, ST_FINAL]);
        v
    }

    fn started(agent: &str) -> Transition {
        Transition::Started {
            agent: agent.into(),
        }
    }

    /// The shell's command start and end marks change which program a
    /// terminal's list entry names, agent or not, and an armed agent's own
    /// start too; prompts, plain output and other marks do not.
    #[test]
    fn a_command_starting_or_ending_is_a_program_change_and_nothing_else_is() {
        let mut d = AgentDetector::new();
        let mut seen = Vec::new();
        for input in [
            b"plain output".to_vec(),
            osc("133;A"),
            osc("133;B"),
            osc("7;file://host/tmp"),
            osc("133;C;sleep 5"),
            osc("133;D;0"),
            osc("133;C;claude"),
            osc("133;C;claude again"),
            osc("133;D;0"),
        ] {
            run(&mut d, &input);
            seen.push(d.take_program_change());
        }
        let again = d.take_program_change();
        assert_eq!(
            (seen, again),
            (
                vec![false, false, false, false, true, true, true, true, true],
                false
            )
        );
    }

    /// Where the agent stands after each signal, told as a late listener
    /// hears it: an idle prompt stays idle, and an exit leaves no agent.
    #[test]
    fn where_an_agent_stands_follows_every_signal_and_ends_with_its_exit() {
        use crate::modules::agent::MARKER;
        let idle = format!("777;{MARKER}{}", crate::modules::agent::IDLE_EVENT);
        let finished = format!("777;{MARKER}finished");
        let marks = ["133;C;claude", idle.as_str(), finished.as_str(), "133;D"];
        let mut d = AgentDetector::new();
        let mut now = None;
        let mut told = Vec::new();
        for mark in marks {
            d.process(&osc(mark), |t| {
                now = AgentNow::after(now.take(), &t.into_signal(7));
                told.push(AgentNowSignal::of(7, now.as_ref()));
            });
        }
        let at = |state: &'static str, idle| AgentNowSignal {
            id: 7,
            kind: "now",
            agent: Some("claude".into()),
            state: Some(state),
            idle,
            replayed: false,
        };
        assert_eq!(
            (
                told,
                AgentNow::after(None, &Transition::Attention.into_signal(7))
            ),
            (
                vec![
                    at("working", false),
                    at("attention", true),
                    at("finished", false),
                    AgentNowSignal::of(7, None),
                ],
                None,
            )
        );
    }

    /// A terminal attached with history stands where that history left its
    /// agent: a wait it ends in is told once, a wait it moved past is not,
    /// and the live feed goes on from that standing.
    #[test]
    fn a_replay_leaves_the_agent_where_its_history_ended() {
        let mark = |event: &str| osc(&format!("777;{}{event}", crate::modules::agent::MARKER));
        let at = |state: &'static str, idle| {
            Some(AgentNow {
                agent: "claude".into(),
                state,
                idle,
                replayed: true,
            })
        };
        let cases = [
            ("a wait", vec![mark("attention")], at("attention", false)),
            ("an idle prompt", vec![mark("idle")], at("attention", true)),
            (
                "a wait, then working, then a finished turn",
                vec![mark("attention"), mark("working"), mark("finished")],
                at("finished", false),
            ),
            (
                "a wait, then working",
                vec![mark("attention"), mark("working")],
                at("working", false),
            ),
            (
                "an agent that exited",
                vec![osc("133;C;claude"), mark("attention"), osc("133;D;0")],
                None,
            ),
            ("no agent", vec![b"plain output\r\n".to_vec()], None),
        ];
        for (name, marks, want) in cases {
            let replay = marks.concat();
            let (mut d, now) = AgentDetector::from_replay(&replay, 3);
            assert_eq!(now, want, "{name}");
            assert!(
                !d.take_program_change(),
                "{name}: the history changed no program"
            );
        }

        let (mut d, now) = AgentDetector::from_replay(&mark("attention"), 3);
        let told = AgentNowSignal::standing(3, now.as_ref());
        assert_eq!(
            serde_json::to_value(&told).expect("json"),
            serde_json::json!({"id": 3, "kind": "now", "agent": "claude",
                "state": "attention", "idle": false, "replayed": true}),
        );
        assert!(
            !AgentNowSignal::of(3, now.as_ref()).replayed,
            "a phone's listing is never a replay"
        );
        let moved = AgentNow::after(now, &Transition::Working.into_signal(3));
        assert_eq!(
            AgentNowSignal::standing(3, moved.as_ref()),
            AgentNowSignal::of(3, at("working", false).as_ref()),
            "a live signal ends the replayed standing"
        );
        assert_eq!(
            serde_json::to_value(AgentNowSignal::of(3, None)).expect("json"),
            serde_json::json!({"id": 3, "kind": "now", "agent": null, "state": null, "idle": false}),
            "a live listener's shape is unchanged"
        );
        assert_eq!(
            run(&mut d, &mark("working")),
            vec![Transition::Working],
            "the live feed closes the replayed wait"
        );
    }

    #[test]
    fn arms_on_agent_command() {
        let mut d = AgentDetector::new();
        assert_eq!(
            run(&mut d, &osc("133;C;claude -p hello")),
            vec![started("claude")]
        );
    }

    #[test]
    fn arms_on_pathed_and_wrapped_command() {
        let mut d = AgentDetector::new();
        assert_eq!(
            run(&mut d, &osc("133;C;/usr/local/bin/codex exec")),
            vec![started("codex")]
        );
        let mut d2 = AgentDetector::new();
        assert_eq!(
            run(&mut d2, &osc("133;C;npx claude")),
            vec![started("claude")]
        );
    }

    #[test]
    fn arms_on_dash_suffixed_alias() {
        let mut d = AgentDetector::new();
        assert_eq!(
            run(&mut d, &osc("133;C;claude-enigma")),
            vec![started("claude")]
        );
    }

    #[test]
    fn does_not_arm_on_other_commands() {
        let mut d = AgentDetector::new();
        assert!(run(&mut d, &osc("133;C;vim src/main.rs")).is_empty());
        assert!(run(&mut d, &osc("133;C;cat claude.txt")).is_empty());
        assert!(run(&mut d, &osc("133;C;claudexyz")).is_empty());
    }

    #[test]
    fn ignores_bell_and_plain_output() {
        let mut d = AgentDetector::new();
        run(&mut d, &osc("133;C;claude"));
        assert!(run(&mut d, &[BEL]).is_empty());
        assert!(run(&mut d, b"thinking...\x07more").is_empty());
    }

    #[test]
    fn hook_marker_drives_status() {
        let mut d = AgentDetector::new();
        run(&mut d, &osc("133;C;claude"));
        assert_eq!(
            run(&mut d, &osc("777;notify;Hylla;attention")),
            vec![Transition::Attention]
        );
        assert_eq!(
            run(&mut d, &osc("777;notify;Hylla;working")),
            vec![Transition::Working]
        );
        assert!(run(&mut d, &osc("777;notify;Hylla;working")).is_empty());
        assert_eq!(
            run(&mut d, &osc("777;notify;Hylla;finished")),
            vec![Transition::Finished]
        );
    }

    #[test]
    fn an_answer_separates_two_waits_and_nothing_else_does() {
        let mut d = AgentDetector::new();
        run(&mut d, &osc("133;C;claude"));
        let ask = osc("777;notify;Hylla;attention");

        // Typing while the agent works answers nothing.
        d.person_answered();
        assert_eq!(run(&mut d, &ask), vec![Transition::Attention]);
        assert_eq!(run(&mut d, &ask), vec![Transition::Attention]);

        d.person_answered();
        assert_eq!(
            run(&mut d, &ask),
            vec![Transition::Working, Transition::Attention]
        );
        assert_eq!(run(&mut d, &osc("9;done")), vec![Transition::Attention]);

        // A finished turn closes the wait the answer belonged to.
        d.person_answered();
        run(&mut d, &osc("777;notify;Hylla;finished"));
        assert_eq!(run(&mut d, &ask), vec![Transition::Attention]);
    }

    /// The idle prompt is a wait like any other, told apart only in the signal
    /// the page hears; an answered wait before it still reads as working first.
    #[test]
    fn the_idle_prompt_is_a_wait_the_page_hears_as_idle() {
        let mut d = AgentDetector::new();
        assert_eq!(
            run(&mut d, &osc("777;notify;Hylla;idle")),
            vec![started("claude"), Transition::Idle]
        );
        d.person_answered();
        assert_eq!(
            run(&mut d, &osc("777;notify;Hylla;idle")),
            vec![Transition::Working, Transition::Idle]
        );
        let idle = Transition::Idle.into_signal(4);
        assert_eq!((idle.kind, idle.idle), ("attention", true));
        let other = Transition::Attention.into_signal(4);
        assert_eq!((other.kind, other.idle), ("attention", false));
        assert_eq!(
            serde_json::to_value(idle).expect("json"),
            serde_json::json!({"id": 4, "kind": "attention", "agent": null, "idle": true}),
            "the page reads this shape"
        );
    }

    #[test]
    fn hook_marker_auto_arms_without_preexec() {
        let mut d = AgentDetector::new();
        assert_eq!(
            run(&mut d, &osc("777;notify;Hylla;attention")),
            vec![started("claude"), Transition::Attention]
        );
    }

    #[test]
    fn the_legacy_marker_is_not_a_second_spelling() {
        let legacy = crate::modules::agent::LEGACY_MARKERS[0];
        let mut d = AgentDetector::new();
        assert!(run(&mut d, &osc(&format!("777;{legacy}attention"))).is_empty());
        assert!(run(&mut d, &osc(&format!("777;{legacy}codex;working"))).is_empty());
    }

    #[test]
    fn detector_parses_exactly_what_the_hooks_emit() {
        let mut d = AgentDetector::new();
        let emitted = format!("777;{}gemini;finished", crate::modules::agent::MARKER);
        assert_eq!(
            run(&mut d, &osc(&emitted)),
            vec![started("gemini"), Transition::Finished]
        );
    }

    #[test]
    fn four_field_marker_self_arms_named_agent() {
        // Fresh arm already implies Working, so `working` emits only Started.
        let mut d = AgentDetector::new();
        assert_eq!(
            run(&mut d, &osc("777;notify;Hylla;codex;working")),
            vec![started("codex")]
        );
        let mut g = AgentDetector::new();
        assert_eq!(
            run(&mut g, &osc("777;notify;Hylla;gemini;finished")),
            vec![started("gemini"), Transition::Finished]
        );
    }

    #[test]
    fn four_field_marker_ignores_unknown_agent() {
        let mut d = AgentDetector::new();
        assert!(run(&mut d, &osc("777;notify;Hylla;evil;attention")).is_empty());
        // A known agent in the same chunk still works.
        assert_eq!(
            run(&mut d, &osc("777;notify;Hylla;codex;attention")),
            vec![started("codex"), Transition::Attention]
        );
    }

    #[test]
    fn four_field_marker_drives_status_after_preexec() {
        let mut d = AgentDetector::new();
        run(&mut d, &osc("133;C;gemini"));
        assert_eq!(
            run(&mut d, &osc("777;notify;Hylla;gemini;attention")),
            vec![Transition::Attention]
        );
        assert_eq!(
            run(&mut d, &osc("777;notify;Hylla;gemini;working")),
            vec![Transition::Working]
        );
        assert_eq!(
            run(&mut d, &osc("777;notify;Hylla;gemini;finished")),
            vec![Transition::Finished]
        );
    }

    #[test]
    fn generic_osc777_and_osc9_attention_only_when_armed() {
        let mut d = AgentDetector::new();
        assert!(run(&mut d, &osc("777;notify;Other;ready")).is_empty());
        run(&mut d, &osc("133;C;codex"));
        assert_eq!(
            run(&mut d, &osc("777;notify;Codex;ready")),
            vec![Transition::Attention]
        );
        assert_eq!(
            run(&mut d, &osc("9;needs you")),
            vec![Transition::Attention]
        );
        assert!(run(&mut d, &osc("9;4;1;50")).is_empty());
    }

    #[test]
    fn exits_on_133d() {
        let mut d = AgentDetector::new();
        run(&mut d, &osc("133;C;claude"));
        assert_eq!(run(&mut d, &osc("133;D;0")), vec![Transition::Exited]);
        assert!(run(&mut d, &osc("133;D;0")).is_empty());
    }

    #[test]
    fn bel_terminator_inside_osc_is_not_attention() {
        let mut d = AgentDetector::new();
        run(&mut d, &osc("133;C;claude"));
        let mut seq = vec![ESC, OSC_INTRO];
        seq.extend_from_slice(b"0;set title");
        seq.push(BEL);
        assert!(run(&mut d, &seq).is_empty());
    }

    #[test]
    fn started_split_across_chunks() {
        let mut d = AgentDetector::new();
        assert!(run(&mut d, &[ESC, OSC_INTRO]).is_empty());
        assert!(run(&mut d, b"133;C;cla").is_empty());
        let mut out = run(&mut d, b"ude");
        out.extend(run(&mut d, &[ESC, ST_FINAL]));
        assert_eq!(out, vec![started("claude")]);
    }

    #[test]
    fn finish_reports_exited_when_armed() {
        let mut d = AgentDetector::new();
        run(&mut d, &osc("133;C;claude"));
        let mut out = Vec::new();
        d.finish(|t| out.push(t));
        assert_eq!(out, vec![Transition::Exited]);
        let mut out2 = Vec::new();
        d.finish(|t| out2.push(t));
        assert!(out2.is_empty());
    }

    #[test]
    fn oversized_osc_does_not_panic() {
        let mut d = AgentDetector::new();
        run(&mut d, &osc("133;C;claude"));
        let mut seq = vec![ESC, OSC_INTRO];
        seq.extend(std::iter::repeat_n(b'x', OSC_MAX + 100));
        seq.extend_from_slice(&[ESC, ST_FINAL]);
        assert!(run(&mut d, &seq).is_empty());
        assert_eq!(
            run(&mut d, &osc("777;notify;Hylla;attention")),
            vec![Transition::Attention]
        );
    }
}
