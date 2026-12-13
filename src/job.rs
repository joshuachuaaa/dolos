mod replay;
mod tools;

use crate::log::*;
use crate::model::Model;
use crate::ui::{folder_name, words};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

pub const STALL_THRESHOLD: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Working,
    RunningCommand,
    WaitingOnBackground,
    Finished,
    Stopped,
    Stalled,
}

pub struct ToolStep {
    pub index: u64,
    pub elapsed: Duration,
    pub name: String,
    pub target: String,
    pub duration: Option<Duration>,
    pub outcome: StepOutcome,
}

pub enum HistoryEntry {
    RunHeader(usize, Option<String>, Option<String>),
    Step(ToolStep),
    StatusMessage(Duration, String),
    FinalReport(Duration, Report),
}

pub struct FailedCommand {
    pub command: String,
    pub exit_code: i32,
    pub failed_at: SystemTime,
}

pub struct CurrentAction {
    pub text: String,
    pub elapsed: Option<Duration>,
}

#[derive(Default)]
struct Totals {
    duration: Duration,
    result: u64,
    steps: u64,
    seen: HashSet<u64>,
}

#[derive(Default)]
struct Run {
    start: Option<SystemTime>,
    duration: Option<Duration>,
    stop: Option<String>,
    waiting: Option<usize>,
    messages: HashMap<u64, String>,
    writing: Option<(u64, SystemTime)>,
    open: Vec<tools::Active>,
    steps: HashMap<u64, usize>,
}

#[derive(Default)]
pub struct JobState {
    pub name: String,
    pub log_path: PathBuf,
    pub cwd: Option<String>,
    pub model: Option<Model>,
    pub conversation_id: Option<String>,
    pub run_count: usize,
    pub last_activity_at: Option<SystemTime>,
    pub checklist: Vec<ChecklistItem>,
    pub latest_status: Option<String>,
    pub last_failed: Option<FailedCommand>,
    pub changed_files: Option<usize>,
    pub history: Vec<HistoryEntry>,
    run: Run,
    totals: HashMap<String, Totals>,
}

fn first_line(s: &str) -> String {
    words(s.trim_start().lines().next().unwrap_or_default())
}

fn run_duration(total: Duration, previous: Duration) -> Duration {
    total.checked_sub(previous).unwrap_or(total)
}

impl JobState {
    pub fn new(log_path: PathBuf) -> Self {
        let name = job_log(&log_path)
            .map(|(name, _)| name)
            .or_else(|| log_path.file_stem()?.to_str())
            .unwrap_or("unknown")
            .to_owned();
        Self {
            name,
            log_path,
            ..Self::default()
        }
    }

    pub fn worker(&self) -> Worker {
        job_log(&self.log_path).map_or(Worker::Agy, |(_, w)| w)
    }

    pub fn worktree_name(&self) -> Option<String> {
        self.cwd.as_deref().map(folder_name)
    }

    pub fn apply_event(&mut self, event: LogEvent, now: SystemTime) {
        self.last_activity_at = Some(now);
        if self.run_count == 0 && !matches!(event, LogEvent::Init { .. }) {
            self.run_count = 1;
            self.run.start = Some(now);
        }
        let start = self.run.start.unwrap_or(now);
        let elapsed = now.duration_since(start).unwrap_or_default();
        match event {
            LogEvent::Init { id, model, cwd } => {
                self.run_count += 1;
                self.run = Run {
                    start: Some(now),
                    ..Run::default()
                };
                if id.is_some() || self.worker() == Worker::Codex {
                    self.conversation_id = id;
                }
                if cwd.is_some() {
                    self.cwd = cwd;
                }
                self.model = model.as_deref().map(Model::agy);
                self.checklist.clear();
                self.latest_status = None;
                self.last_failed = None;
                let header = HistoryEntry::RunHeader(self.run_count, model, self.cwd.clone());
                self.history.push(header);
            }
            LogEvent::Step(step) => {
                if self.conversation_id.is_none() {
                    self.conversation_id = step.id.clone();
                }
                self.run.waiting = None;
                // Moving on before a command finishes makes it a background task.
                for tool in &mut self.run.open {
                    if tool.is_command && tool.step_index != step.index {
                        tool.background = true;
                    }
                }
                match step.action {
                    Action::Other => {}
                    Action::Message(..) => self.message(step, now, elapsed),
                    _ => self.tool(step, now, elapsed),
                }
            }
            LogEvent::Result(report) => self.finish(report, elapsed),
        }
    }

    fn message(&mut self, step: Step, now: SystemTime, elapsed: Duration) {
        let Action::Message(delta, usage) = step.action else {
            return;
        };
        let index = step.index;
        let run = &mut self.run;
        if !delta.is_empty() {
            run.messages.entry(index).or_default().push_str(&delta);
        }
        let writing = run.writing.is_some_and(|(id, _)| id == index);
        if step.outcome == StepOutcome::Running {
            if !writing {
                run.writing = Some((index, now));
            }
            return;
        }
        if writing {
            run.writing = None;
        }
        if let Some(text) = run.messages.remove(&index).filter(|s| !s.trim().is_empty()) {
            self.latest_status = Some(first_line(&text));
            let entry = HistoryEntry::StatusMessage(elapsed, text.trim().into());
            self.history.push(entry);
        }
        if let Some(tokens) = usage {
            let totals = self.totals_for(step.id);
            if totals.seen.insert(index) {
                totals.steps = totals.steps.saturating_add(tokens);
            }
        }
    }

    pub fn apply_err_event(&mut self, event: ErrEvent) {
        if self.ended() {
            return;
        }
        match event {
            ErrEvent::NoOutputProduced(reason) => self.run.stop = Some(reason),
            ErrEvent::WaitingOnBackground(n) => self.run.waiting = Some(n),
        }
    }

    fn totals_for(&mut self, id: Option<String>) -> &mut Totals {
        let key = id
            .or_else(|| self.conversation_id.clone())
            .unwrap_or_else(|| format!("__run_{}", self.run_count));
        self.totals.entry(key).or_default()
    }

    fn finish(&mut self, mut report: Report, elapsed: Duration) {
        let totals = self.totals_for(report.id.take());
        totals.result = totals.result.max(report.tokens);
        let elapsed = report
            .duration
            .map(|total| {
                let delta = run_duration(total, totals.duration);
                totals.duration = total;
                delta
            })
            .unwrap_or(elapsed);
        self.run.duration = Some(elapsed);
        self.run.open.clear();
        self.run.writing = None;
        self.run.waiting = None;
        self.run.stop = if !report.denied.is_empty() {
            Some(format!("refused {}", report.denied.join(", ")))
        } else if !report.status.eq_ignore_ascii_case("SUCCESS") {
            Some(format!("status {}", report.status))
        } else {
            None
        };
        report.response = report.response.trim().to_owned();
        let response = &report.response;
        // Some workers repeat a long streamed message in the report.
        if matches!(self.history.last(), Some(HistoryEntry::StatusMessage(_, text))
            if text.len() > 400 && response.ends_with(text))
        {
            self.history.pop();
        }
        if !response.is_empty() {
            self.latest_status
                .get_or_insert_with(|| first_line(response));
        }
        self.history
            .push(HistoryEntry::FinalReport(elapsed, report));
    }

    pub fn tokens_used(&self) -> u64 {
        // Resumed results can be cumulative, so never add them to streamed usage.
        self.totals
            .values()
            .map(|t| t.result.max(t.steps))
            .fold(0, u64::saturating_add)
    }

    pub fn ended(&self) -> bool {
        self.run.duration.is_some()
    }

    pub fn stop_reason(&self) -> Option<&str> {
        self.run.stop.as_deref()
    }

    pub fn run_elapsed(&self, now: SystemTime) -> Option<Duration> {
        self.run.duration.or_else(|| {
            self.run
                .start
                .map(|t| now.duration_since(t).unwrap_or_default())
        })
    }

    pub fn since_last_activity(&self, now: SystemTime) -> Option<Duration> {
        self.last_activity_at
            .map(|t| now.duration_since(t).unwrap_or_default())
    }
}
