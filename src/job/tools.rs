use super::*;
use crate::ui::{command_key, shorten_command, shorten_path};

#[derive(Clone)]
pub struct Active {
    pub step_index: u64,
    pub command: String,
    pub started_at: Option<SystemTime>,
    original: Option<(Option<String>, String)>,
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
            original: None,
            is_command: true,
            background: true,
        });
    }

    pub(super) fn tool(&mut self, step: Step, now: Option<SystemTime>, elapsed: Option<Duration>) {
        let index = step.index;
        let mut paths = Vec::new();
        let (tool, mut target) = match step.action {
            Action::Changes(changes) => {
                let targets = changes
                    .into_iter()
                    .map(|(kind, path)| {
                        let label = format!("{kind} {}", shorten_path(&path, self.cwd.as_deref()));
                        paths.push(path);
                        label
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                ("file_change".into(), targets)
            }
            Action::Tool(name, target) => (name, target),
            Action::Plan(steps) => {
                let done = steps
                    .iter()
                    .filter(|s| s.status == ChecklistStatus::Done)
                    .count();
                let target = format!("{done}/{} done", steps.len());
                self.checklist = steps;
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
        self.trace
            .record(index, &tool, &target, paths, &step.outcome);
        let mut original = (tool == "run_command" && !target.is_empty())
            .then(|| (self.cwd.clone(), target.clone()));
        let cwd = self.cwd.as_deref();
        let tool = clean(&tool);
        target = clean(&target);
        target = match tool.as_str() {
            "run_command" => shorten_command(&target, cwd),
            "read_file" | "write_file" | "edit_file" | "list" => shorten_path(&target, cwd),
            _ => target,
        };
        let mut outcome = step.outcome;
        if let StepOutcome::Error(message) = &mut outcome {
            *message = first_line(message);
        }
        let duration = step.duration.filter(|_| outcome != StepOutcome::Running);
        // A completed exec item never needs another in-place update.
        let i = if step.completed_item.is_some() {
            self.run.steps.remove(&index).unwrap_or(self.history.len())
        } else {
            *self.run.steps.entry(index).or_insert(self.history.len())
        };
        if let Some(HistoryEntry::Step(old)) = self.history.get_mut(i) {
            // Repeated agy updates for a completed step are not new attempts.
            if matches!(old.outcome, StepOutcome::ExitCode(_)) {
                original = None;
            }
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
                if original.is_some() {
                    t.original = original;
                }
            } else {
                open.push(Active {
                    step_index: index,
                    command,
                    started_at: now,
                    original,
                    is_command: record.name == "run_command",
                    background: false,
                });
            }
            return;
        }
        if let Some(pos) = open.iter().position(|t| t.step_index == index) {
            original = open.remove(pos).original.or(original);
        }
        if let (StepOutcome::ExitCode(exit_code), Some(original)) = (&record.outcome, original) {
            let exit_code = *exit_code;
            let commands = &mut self.run.failed_commands;
            self.performance.current.commands += 1;
            if exit_code == 0 && commands.is_empty() {
                return;
            }
            let original = command_key(original.0, &original.1);
            if commands.remove(&original) {
                self.performance.current.retries += 1;
            }
            if exit_code != 0 {
                commands.insert(original.clone());
            }
            let command = words(&record.target);
            if exit_code != 0 {
                self.last_failed = Some(FailedCommand {
                    command,
                    exit_code,
                    original,
                    failed_at: now,
                });
            } else if self
                .last_failed
                .as_ref()
                .is_some_and(|f| f.original == original)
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
        if self.unavailable.is_some() {
            Unavailable
        } else if self.stop_reason().is_some() {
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
        let (text, since) = if let Some(error) = &self.unavailable {
            (error.clone(), None)
        } else if let Some(reason) = self.stop_reason() {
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
    pub(crate) fn label(&self) -> String {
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
