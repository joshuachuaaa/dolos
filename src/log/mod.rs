mod agy;
mod codex;

pub use agy::{ErrEvent, parse_err_line};
use serde_json::Value;
use std::{path::Path, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Worker {
    Agy,
    Codex,
}

impl Worker {
    pub fn label(self) -> &'static str {
        match self {
            Self::Agy => "agy",
            Self::Codex => "codex",
        }
    }
}

pub fn job_log(path: &Path) -> Option<(&str, Worker)> {
    let file = path.file_name()?.to_str()?;
    let (name, worker) = file.strip_suffix(".jsonl")?.rsplit_once('.')?;
    match worker {
        "agy" => Some((name, Worker::Agy)),
        "codex" => Some((name, Worker::Codex)),
        _ => None,
    }
}

pub struct Parser(Option<codex::Parser>);

impl Parser {
    pub fn new(worker: Worker) -> Self {
        Self((worker == Worker::Codex).then(codex::Parser::default))
    }

    pub fn parse(&mut self, line: &str, cwd: Option<&str>) -> Option<LogEvent> {
        let v: Value = serde_json::from_str(line).ok()?;
        if let Some(parser) = &mut self.0 {
            parser.parse(&v, cwd)
        } else {
            agy::parse(&v, cwd)
        }
    }
}

pub enum LogEvent {
    Init {
        id: Option<String>,
        model: Option<String>,
        cwd: Option<String>,
    },
    Step(Step),
    Result(Report),
}

#[derive(Default)]
pub struct Report {
    pub id: Option<String>,
    pub status: String,
    pub response: String,
    pub duration: Option<Duration>,
    pub tokens: u64,
    pub denied: Vec<String>,
}

pub struct Step {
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
    Tool(String, String),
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
    v[key].as_str().map(str::to_owned)
}

fn message(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::to_owned)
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
