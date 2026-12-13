use super::*;
use crate::ui::{same_command, shorten_command, shorten_path};

pub struct Active {
    pub step_index: u64,
    pub command: String,
    pub started_at: Option<SystemTime>,
    pub(super) is_command: bool,
    pub(super) background: bool,
}

impl JobState {
    fn manage(&mut self, index: u64, running: bool, now: Option<SystemTime>) {
        let run = &mut self.run;
        if !running {
            run.open.retain(|t| t.step_index != index);
            return;
        }
        if run.open.iter().any(|t| t.step_index == index) {
            return;
        }
        // A delayed manage_task update must never revive a finished command.
        let (command, started_at) = match run.steps.get(&index).map(|&i| &self.history[i]) {
            Some(HistoryEntry::Step(tool)) if tool.outcome == StepOutcome::Running => (
                tool.target.clone(),
                run.start.and_then(|s| s.checked_add(tool.elapsed?)).or(now),
            ),
            None => (format!("task-{index}"), now),
            _ => return,
        };
        run.open.push(Active {
            step_index: index,
            command,
            started_at,
            is_command: true,
            background: true,
        });
    }

    pub(super) fn tool(&mut self, step: Step, now: Option<SystemTime>, elapsed: Option<Duration>) {
        let index = step.index;
        let (tool, mut target) = match step.action {
            Action::Tool(name, target) => (name, target),
            Action::Plan(steps) => {
                let done = steps
                    .iter()
                    .filter(|s| s.status == ChecklistStatus::Done)
                    .count();
                let target = format!("{done}/{} done", steps.len());
                if !steps.is_empty() {
                    self.checklist = steps;
                }
                ("update_steps".into(), target)
            }
            Action::Task(target, status) => {
                if let (StepOutcome::Done, Some((id, running))) = (&step.outcome, status) {
                    self.manage(id, running, now);
                }
                ("manage_task".into(), target)
            }
            _ => return,
        };
        let cwd = self.cwd.as_deref();
        target = match tool.as_str() {
            "run_command" => shorten_command(&target, cwd),
            "read_file" | "write_file" | "edit_file" => shorten_path(&target, cwd),
            _ => target,
        };
        let mut outcome = step.outcome;
        if let StepOutcome::Error(message) = &mut outcome {
            *message = first_line(message);
        }
        let duration = step.duration.filter(|_| outcome != StepOutcome::Running);
        let i = *self.run.steps.entry(index).or_insert(self.history.len());
        if let Some(HistoryEntry::Step(old)) = self.history.get_mut(i) {
            // Completions can carry just an exit code.
            if !target.is_empty() {
                old.target = target;
            }
            old.outcome = outcome;
            old.duration = duration;
        } else {
            // Some exec items have only a completion. History shows the start.
            let elapsed = match (&step.completed_item, duration) {
                (Some(_), Some(d)) => elapsed.and_then(|t| t.checked_sub(d)),
                _ => elapsed,
            };
            let record = ToolStep {
                index,
                elapsed,
                name: tool,
                target,
                duration,
                outcome,
            };
            self.history.push(HistoryEntry::Step(record));
        }
        let HistoryEntry::Step(record) = &self.history[i] else {
            return;
        };
        let open = &mut self.run.open;
        if record.outcome == StepOutcome::Running {
            let command = record.label();
            if let Some(t) = open.iter_mut().find(|t| t.step_index == index) {
                t.command = command;
            } else {
                open.push(Active {
                    step_index: index,
                    command,
                    started_at: now,
                    is_command: record.name == "run_command",
                    background: false,
                });
            }
            return;
        }
        open.retain(|t| t.step_index != index);
        if let StepOutcome::ExitCode(exit_code) = record.outcome {
            let command = words(&record.target);
            if exit_code != 0 {
                self.last_failed = Some(FailedCommand {
                    command,
                    exit_code,
                    failed_at: now,
                });
            } else if self
                .last_failed
                .as_ref()
                .is_some_and(|f| same_command(&f.command, &command))
            {
                self.last_failed = None;
            }
        }
    }

    pub fn background_tasks(&self) -> Vec<&Active> {
        self.run.open.iter().filter(|t| t.background).collect()
    }

    pub fn status_at(&self, now: SystemTime) -> JobStatus {
        use JobStatus::*;
        let open = &self.run.open;
        if self.stop_reason().is_some() {
            Stopped
        } else if self.ended() {
            Finished
        } else if self.since_last_activity(now) >= Some(STALL_THRESHOLD) {
            Stalled
        } else if open.iter().any(|t| t.is_command && !t.background) {
            RunningCommand
        } else if self.run.waiting.is_some() || open.iter().any(|t| t.background) {
            WaitingOnBackground
        } else {
            Working
        }
    }

    pub fn current_action(&self, now: SystemTime) -> CurrentAction {
        let open = &self.run.open;
        let (text, since) = if let Some(reason) = self.stop_reason() {
            (format!("stopped: {reason}"), None)
        } else if self.ended() {
            ("finished".into(), None)
        } else if let Some(tool) = open.iter().rev().find(|t| !t.background) {
            (tool.command.clone(), tool.started_at)
        } else if !open.is_empty() || self.run.waiting.is_some() {
            let n = if open.is_empty() {
                self.run.waiting.unwrap_or_default()
            } else {
                open.len()
            };
            let noun = if n == 1 { "task" } else { "tasks" };
            let since = open
                .iter()
                .map(|t| t.started_at)
                .min()
                .unwrap_or(self.last_activity_at);
            (format!("waiting on {n} background {noun}"), since)
        } else if let Some((_, start)) = self.run.writing {
            ("writing response".into(), start)
        } else {
            let action = if self.run_count == 0 {
                "starting"
            } else {
                "thinking"
            };
            (action.into(), self.last_activity_at)
        };
        CurrentAction {
            text,
            elapsed: since.map(|t| now.duration_since(t).unwrap_or_default()),
        }
    }
}

impl ToolStep {
    fn label(&self) -> String {
        let target = &self.target;
        match self.name.as_str() {
            "run_command" if target.is_empty() => "running command".into(),
            "run_command" => target.clone(),
            "update_steps" => "update checklist".into(),
            "read_file" => format!("read {target}"),
            "write_file" => format!("write {target}"),
            "edit_file" => format!("edit {target}"),
            name => format!("{name} {target}").trim_end().into(),
        }
    }
}
