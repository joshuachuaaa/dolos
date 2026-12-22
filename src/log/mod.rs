mod agy;
mod claude;
mod codex;
mod freehand;
mod opencode;
pub(crate) use codex::markdown_plan;

pub use agy::{ErrEvent, parse_err_line};
use serde_json::Value;
use std::{
    path::Path,
    time::{Duration, SystemTime},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Worker {
    Agy,
    Codex,
    OpenCode,
    Freehand,
    Claude,
}

impl Worker {
    pub fn label(self) -> &'static str {
        match self {
            Self::Agy => "agy",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
            Self::Freehand => "freehand",
            Self::Claude => "claude",
        }
    }

    /// Whether log lines carry wall times, so a replay needs no reconstruction.
    pub(crate) fn timed(self) -> bool {
        matches!(self, Self::OpenCode | Self::Freehand | Self::Claude)
    }
}

pub fn job_log(path: &Path) -> Option<(&str, Worker)> {
    let file = path.file_name()?.to_str()?;
    let (name, worker) = file.strip_suffix(".jsonl")?.rsplit_once('.')?;
    match worker {
        "agy" => Some((name, Worker::Agy)),
        "codex" => Some((name, Worker::Codex)),
        "opencode" => Some((name, Worker::OpenCode)),
        "freehand" => Some((name, Worker::Freehand)),
        "claude" => Some((name, Worker::Claude)),
        _ => None,
    }
}

pub struct Parser(Format);

enum Format {
    Agy,
    Codex(codex::Parser),
    OpenCode(opencode::Parser),
    Freehand(freehand::Parser),
    Claude(claude::Parser),
}

impl Parser {
    pub fn new(worker: Worker) -> Self {
        Self(match worker {
            Worker::Agy => Format::Agy,
            Worker::Codex => Format::Codex(Default::default()),
            Worker::OpenCode => Format::OpenCode(Default::default()),
            Worker::Freehand => Format::Freehand(Default::default()),
            Worker::Claude => Format::Claude(Default::default()),
        })
    }

    pub fn parse(&mut self, line: &str, cwd: Option<&str>) -> Option<LogEvent> {
        let v: Value = serde_json::from_str(line).ok()?;
        match &mut self.0 {
            Format::Agy => agy::parse(&v, cwd),
            Format::Codex(parser) => parser.parse(&v, cwd),
            Format::OpenCode(parser) => parser.parse(&v, cwd),
            Format::Freehand(parser) => parser.parse(&v, cwd),
            Format::Claude(parser) => parser.parse(&v, cwd),
        }
    }
}

pub enum LogEvent {
    Init {
        at: Option<SystemTime>,
        id: Option<String>,
        model: Option<String>,
        cwd: Option<String>,
    },
    Usage {
        charge: crate::stats::Charge,
        at: Option<SystemTime>,
        tokens: u64,
    },
    Step(Step),
    Result(Report),
}

#[derive(Clone, Default)]
pub struct Report {
    pub charge: crate::stats::Charge,
    pub at: Option<SystemTime>,
    pub id: Option<String>,
    pub status: String,
    pub response: String,
    pub duration: Option<Duration>,
    pub tokens: u64,
    pub denied: Vec<String>,
}

pub struct Step {
    pub at: Option<SystemTime>,
    pub index: u64,
    pub id: Option<String>,
    // Only item.completed consumes a rollout record. Plan updates can also be Done.
    pub(crate) completed_item: Option<String>,
    pub duration: Option<Duration>,
    pub action: Action,
    pub outcome: StepOutcome,
}

pub enum Action {
    Message(String, Option<u64>),
    FinalAnswer(String),
    Tool(String, String),
    Changes(Vec<(String, String)>),
    Plan(Vec<ChecklistItem>),
    Task(String, Option<(u64, bool)>),
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepOutcome {
    Running,
    Done,
    ExitCode(i32),
    Terminated,
    Interrupted,
    Error(String),
}

#[derive(Debug, Clone)]
pub struct ChecklistItem {
    pub title: String,
    pub status: ChecklistStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChecklistStatus {
    Done,
    InProgress,
    Pending,
    Skipped,
    Failed,
}

fn text(v: &Value, key: &str) -> Option<String> {
    v[key].as_str().map(clean)
}

fn message(v: &Value) -> Option<String> {
    v.as_str()
        .map(clean)
        .or_else(|| text(v, "message"))
        .or_else(|| text(v, "type"))
}

fn array(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn tokens(v: &Value) -> Option<u64> {
    let usage = &v["usage"];
    let output = usage["output_tokens"].as_u64().unwrap_or_default();
    let thinking = usage["thinking_tokens"]
        .as_u64()
        .or_else(|| usage["reasoning_output_tokens"].as_u64());
    usage
        .is_object()
        .then(|| output.saturating_add(thinking.unwrap_or_default()))
}

// Consume entire terminal sequences, including OSC links and string controls.
// Only LF has layout meaning. Run this after assembling streamed text deltas.
pub fn clean(text: &str) -> String {
    if !text.chars().any(char::is_control) {
        return text.into();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let control = match c {
            '\n' => {
                out.push('\n');
                continue;
            }
            '\t' => {
                out.push(' ');
                continue;
            }
            '\x1b' => chars.next().unwrap_or_default(),
            '\u{80}'..='\u{9f}' => char::from(c as u8 - 0x40),
            c if c.is_control() => continue,
            c => {
                out.push(c);
                continue;
            }
        };
        match control {
            '[' => {
                chars.find(|c| ('@'..='~').contains(c));
            }
            ']' | 'P' | 'X' | '^' | '_' => {
                while let Some(c) = chars.next() {
                    if matches!(c, '\x07' | '\u{9c}')
                        || c == '\x1b' && chars.next_if_eq(&'\\').is_some()
                    {
                        break;
                    }
                }
            }
            ' '..='/' => {
                chars.find(|c| !(' '..='/').contains(c));
            }
            _ => (),
        }
    }
    out
}
