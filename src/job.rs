mod history;
pub use history::History;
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
    Unavailable,
    Working,
    RunningCommand,
    WaitingOnBackground,
    Finished,
    Stopped,
    Stalled,
}

#[derive(Clone)]
pub struct ToolStep {
    pub index: u64,
    pub elapsed: Option<Duration>,
    pub name: String,
    pub target: String,
    pub duration: Option<Duration>,
    pub outcome: StepOutcome,
}

#[derive(Clone)]
pub enum HistoryEntry {
    RunHeader(usize, Option<String>, Option<String>),
    Step(ToolStep),
    StatusMessage(Option<Duration>, String),
    FinalReport(Option<Duration>, Report),
}

#[derive(Clone)]
pub struct FailedCommand {
    pub command: String,
    pub exit_code: i32,
    original: crate::ui::CommandKey,
    pub failed_at: Option<SystemTime>,
}

pub struct CurrentAction {
    pub text: String,
    pub elapsed: Option<Duration>,
}

#[derive(Default)]
struct Totals {
    charge: crate::stats::Charge,
    duration: Duration,
    result: u64,
    steps: u64,
    seen: HashSet<u64>,
}

#[derive(Default)]
struct Run {
    start: Option<SystemTime>,
    duration: Option<Duration>,
    ended: bool,
    stop: Option<String>,
    answer: Option<usize>,
    waiting: Option<usize>,
    messages: HashMap<u64, String>,
    writing: Option<(u64, Option<SystemTime>)>,
    open: Vec<tools::Active>,
    steps: HashMap<u64, usize>,
    failed_commands: HashSet<crate::ui::CommandKey>,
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
    pub unavailable: Option<String>,
    pub warning: Option<String>,
    pub changed_files: Option<usize>,
    pub files: Vec<crate::files::FileRow>,
    pub(crate) trace: crate::files::Trace,
    pub(crate) log_created: Option<SystemTime>,
    pub(crate) git: Option<std::sync::Arc<[(PathBuf, SystemTime)]>>,
    pub(crate) written: Vec<PathBuf>,
    pub history: History,
    pub(crate) performance: crate::stats::Performance,
    pub(crate) layout: std::cell::RefCell<crate::ui::HistoryIndex>,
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
            name: clean(&name),
            log_path,
            ..Self::default()
        }
    }

    // A read-only frame needs neither parser bookkeeping nor partial text.
    pub(crate) fn display_copy(&self) -> Self {
        let mut snapshot = Self {
            name: self.name.clone(),
            log_path: self.log_path.clone(),
            cwd: self.cwd.clone(),
            model: self.model.clone(),
            conversation_id: self.conversation_id.clone(),
            run_count: self.run_count,
            last_activity_at: self.last_activity_at,
            checklist: self.checklist.clone(),
            latest_status: self.latest_status.clone(),
            last_failed: self.last_failed.clone(),
            unavailable: self.unavailable.clone(),
            warning: self.warning.clone(),
            changed_files: self.changed_files,
            files: self.files.clone(),
            history: self.history.clone(),
            performance: self.performance.clone(),
            run: Run {
                start: self.run.start,
                duration: self.run.duration,
                ended: self.run.ended,
                stop: self.run.stop.clone(),
                waiting: self.run.waiting,
                writing: self.run.writing,
                open: self.run.open.clone(),
                ..Default::default()
            },
            ..Default::default()
        };
        snapshot.totals_for(None).result = self.tokens_used();
        snapshot
    }

    pub fn worker(&self) -> Worker {
        job_log(&self.log_path).map_or(Worker::Agy, |(_, w)| w)
    }

    pub fn worktree_name(&self) -> Option<String> {
        self.cwd.as_deref().map(folder_name)
    }

    pub fn apply_event(&mut self, event: LogEvent, now: SystemTime) {
        let at = match &event {
            LogEvent::Init { at, .. } | LogEvent::Usage { at, .. } => *at,
            LogEvent::Step(step) => step.at,
            LogEvent::Result(report) => report.at,
        };
        self.apply_at(event, Some(at.unwrap_or(now).min(now)));
    }

    fn apply_at(&mut self, event: LogEvent, now: Option<SystemTime>) {
        self.last_activity_at = now;
        if self.run_count == 0 && !matches!(event, LogEvent::Init { .. }) {
            self.run_count = 1;
            self.run.start = now;
        }
        let elapsed = now
            .zip(self.run.start)
            .and_then(|(t, start)| t.duration_since(start).ok());
        match event {
            LogEvent::Init { id, model, cwd, .. } => {
                self.interrupt();
                self.archive_run();
                self.performance.route = if self.worker() == Worker::OpenCode {
                    model.clone()
                } else {
                    None
                };
                self.run_count += 1;
                self.run = Run {
                    start: now,
                    ..Run::default()
                };
                if id.is_some() || self.worker() != Worker::Agy {
                    self.conversation_id = id;
                }
                self.cwd = cwd;
                self.model = model.as_deref().map(|raw| match self.worker() {
                    Worker::OpenCode => Model::opencode(raw),
                    _ => Model::agy(raw),
                });
                self.trace = Default::default();
                self.written.clear();
                self.files.clear();
                self.checklist.clear();
                self.latest_status = None;
                self.last_failed = None;
                let header = HistoryEntry::RunHeader(self.run_count, model, self.cwd.clone());
                self.history.push(header);
            }
            LogEvent::Usage { tokens, charge, .. } => {
                self.performance.current.charge(charge);
                let totals = self.totals_for(None);
                totals.steps = totals.steps.saturating_add(tokens);
            }
            LogEvent::Step(step) => {
                self.close_message(step.index, false, now, elapsed);
                if self.conversation_id.is_none() {
                    self.conversation_id = step.id.clone();
                }
                self.run.waiting = None;
                // Moving on before a command finishes makes it a background task.
                if !self.run.steps.contains_key(&step.index) {
                    for tool in &mut self.run.open {
                        if tool.is_command {
                            tool.background = true;
                        }
                    }
                }
                match step.action {
                    Action::Other => {}
                    Action::Message(..) | Action::FinalAnswer(_) => {
                        self.message(step, now, elapsed)
                    }
                    _ => self.tool(step, now, elapsed),
                }
            }
            LogEvent::Result(report) => {
                self.close_message(u64::MAX, true, now, elapsed);
                self.finish(report, elapsed)
            }
        }
    }

    // Freehand never marks the end of streamed text. The next step does.
    fn close_message(
        &mut self,
        next: u64,
        answer: bool,
        now: Option<SystemTime>,
        elapsed: Option<Duration>,
    ) {
        let open = self.run.writing.filter(|&(index, _)| index != next);
        let (Worker::Freehand, Some((index, _))) = (self.worker(), open) else {
            return;
        };
        let action = if answer {
            Action::FinalAnswer(String::new())
        } else {
            Action::Message(String::new(), None)
        };
        let step = Step {
            at: now,
            index,
            id: None,
            completed_item: Some("agent_message".into()),
            duration: None,
            action,
            outcome: StepOutcome::Done,
        };
        self.message(step, now, elapsed);
    }

    fn message(&mut self, step: Step, now: Option<SystemTime>, elapsed: Option<Duration>) {
        let (delta, usage, answer) = match step.action {
            Action::Message(delta, usage) => (delta, usage, false),
            Action::FinalAnswer(text) => (text, None, true),
            _ => return,
        };
        let index = step.index;
        // These send whole messages, each of which may be the last.
        let whole = matches!(self.worker(), Worker::OpenCode | Worker::Claude);
        let run = &mut self.run;
        if step.outcome == StepOutcome::Interrupted {
            run.messages.remove(&index);
            run.writing = None;
            return;
        }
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
            let mut text = clean(&text);
            if step.completed_item.as_deref() == Some("agent_message") {
                if let Some(plan) = markdown_plan(&mut text) {
                    self.checklist = plan;
                }
                if text.trim().is_empty() {
                    return;
                }
            }
            if answer {
                // A torn turn.completed must not hide an already complete answer.
                run.answer = Some(self.history.len());
            }
            if !answer || whole || self.latest_status.is_none() {
                self.latest_status = Some(first_line(&text));
            }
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
            ErrEvent::NoOutputProduced(reason) => {
                let elapsed = self.last_activity_at.and_then(|at| self.run_elapsed(at));
                self.end_run(elapsed, Some(reason));
            }
            ErrEvent::WaitingOnBackground(n) => self.run.waiting = Some(n),
        }
    }

    fn totals_for(&mut self, id: Option<String>) -> &mut Totals {
        let key = id
            .or_else(|| self.conversation_id.clone())
            .unwrap_or_else(|| format!("__run_{}", self.run_count));
        self.totals.entry(key).or_default()
    }

    fn interrupt(&mut self) {
        self.trace.interrupt();
        for &i in self.run.steps.values() {
            if let Some(HistoryEntry::Step(step)) = self.history.get_mut(i) {
                if step.outcome == StepOutcome::Running {
                    step.outcome = StepOutcome::Interrupted;
                }
            }
        }
        self.run.open.clear();
        self.run.steps.clear();
    }

    fn end_run(&mut self, elapsed: Option<Duration>, reason: Option<String>) {
        self.interrupt();
        self.run.duration = elapsed;
        self.run.ended = true;
        if self.worker() != Worker::Agy {
            for item in &mut self.checklist {
                if item.status == ChecklistStatus::InProgress {
                    item.status = ChecklistStatus::Pending;
                }
            }
        }
        self.run.writing = None;
        self.run.waiting = None;
        self.run.stop = reason;
    }

    fn finish(&mut self, mut report: Report, elapsed: Option<Duration>) {
        let opencode = self.worker() == Worker::OpenCode;
        let per_run = opencode || self.worker() == Worker::Claude;
        let totals = self.totals_for(report.id.take());
        if per_run {
            // OpenCode counts each step and Claude each run, not the whole session.
            totals.steps = totals.steps.saturating_add(report.tokens);
        } else {
            totals.result = totals.result.max(report.tokens);
        }
        let charge = if opencode {
            report.charge
        } else {
            report.charge.delta(&mut totals.charge)
        };
        let elapsed = report
            .duration
            .map(|total| {
                let delta = run_duration(total, totals.duration);
                totals.duration = total;
                delta
            })
            .or(elapsed);
        self.performance.current.charge(charge);
        let reason = if !report.denied.is_empty() {
            Some(format!("refused {}", report.denied.join(", ")))
        } else if !report.status.eq_ignore_ascii_case("SUCCESS") {
            Some(format!("status {}", report.status))
        } else {
            None
        };
        self.end_run(elapsed, reason);
        report.response = report.response.trim().to_owned();
        if report.response.is_empty()
            && self.run.answer == self.history.len().checked_sub(1)
            && matches!(self.history.last(), Some(HistoryEntry::StatusMessage(..)))
        {
            if let Some(HistoryEntry::StatusMessage(_, text)) = self.history.pop() {
                report.response = text;
            }
        }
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
        self.layout.get_mut().truncate(self.history.len());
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
        self.run.ended
    }

    pub fn stop_reason(&self) -> Option<&str> {
        self.run.stop.as_deref()
    }

    pub(crate) fn completed_duration(&self) -> Option<Duration> {
        self.run.duration
    }

    pub fn run_elapsed(&self, now: SystemTime) -> Option<Duration> {
        if self.ended() {
            self.run.duration
        } else {
            self.run
                .start
                .map(|t| now.duration_since(t).unwrap_or_default())
        }
    }

    pub fn since_last_activity(&self, now: SystemTime) -> Option<Duration> {
        self.last_activity_at
            .map(|t| now.duration_since(t).unwrap_or_default())
    }
}
