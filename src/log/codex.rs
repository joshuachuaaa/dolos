use super::*;
use crate::ui::{shorten_path, words};
use std::collections::HashMap;

#[derive(Default)]
pub struct Parser {
    steps: HashMap<Value, u64>,
    // The final answer and usage can arrive in different polls.
    final_answer: String,
}

impl Parser {
    pub(super) fn parse(&mut self, v: &Value, cwd: Option<&str>) -> Option<LogEvent> {
        let kind = v["type"].as_str()?;
        Some(match kind {
            "thread.started" => {
                *self = Self::default();
                LogEvent::Init {
                    id: text(v, "thread_id"),
                    model: None,
                    cwd: cwd.map(str::to_owned),
                }
            }
            "turn.completed" | "turn.failed" | "error" => {
                let (status, response) = if kind == "turn.completed" {
                    ("SUCCESS".into(), std::mem::take(&mut self.final_answer))
                } else {
                    let error = message(&v["error"])
                        .or_else(|| text(v, "message"))
                        .unwrap_or_else(|| "unknown error".into());
                    (format!("FAILED: {}", words(&error)), error)
                };
                LogEvent::Result(Report {
                    status,
                    response,
                    tokens: tokens(v).unwrap_or_default(),
                    ..Report::default()
                })
            }
            "item.started" | "item.updated" | "item.completed" => {
                LogEvent::Step(self.item(&v["item"], kind == "item.completed", cwd)?)
            }
            _ => return None,
        })
    }

    fn item(&mut self, v: &Value, done: bool, cwd: Option<&str>) -> Option<Step> {
        let kind = v["type"].as_str()?;
        let next = self.steps.len() as u64;
        let index = *self.steps.entry(v.get("id")?.clone()).or_insert(next);
        let mut outcome = if !done {
            StepOutcome::Running
        } else if kind == "error" || v["status"] == "failed" {
            let error = text(v, "message").or_else(|| message(&v["error"]));
            StepOutcome::Error(error.unwrap_or_else(|| "tool error".into()))
        } else {
            StepOutcome::Done
        };
        let action = match kind {
            "agent_message" => {
                // Item updates are full snapshots. Only send finished commentary as a delta.
                let mut delta = String::new();
                if v["phase"] == "final_answer" {
                    if let Some(text) = text(v, "text") {
                        self.final_answer = text;
                    }
                } else if done {
                    delta = text(v, "text").unwrap_or_default();
                }
                Action::Message(delta, None)
            }
            "command_execution" => {
                let code = v["exit_code"].as_i64().and_then(|n| i32::try_from(n).ok());
                if let (true, Some(code)) = (done, code) {
                    outcome = StepOutcome::ExitCode(code);
                }
                Action::Tool(
                    "run_command".into(),
                    unwrap_shell(v["command"].as_str().unwrap_or_default()),
                )
            }
            "todo_list" => {
                // A plan can stay open for the whole turn. Each revision takes effect now.
                outcome = StepOutcome::Done;
                let mut current = false;
                let mut steps = vec![];
                for item in v["items"].as_array()? {
                    let Some(title) = text(item, "text") else {
                        continue;
                    };
                    let status = if item["completed"] == true {
                        ChecklistStatus::Done
                    } else if current {
                        ChecklistStatus::Pending
                    } else {
                        current = true;
                        ChecklistStatus::InProgress
                    };
                    steps.push(ChecklistItem { title, status });
                }
                Action::Plan(steps)
            }
            "file_change" => {
                let changes = array(&v["changes"])
                    .filter_map(|c| {
                        let path = shorten_path(c["path"].as_str()?, cwd);
                        let kind = c["kind"].as_str().unwrap_or("change");
                        Some(format!("{kind} {path}"))
                    })
                    .collect::<Vec<_>>();
                Action::Tool(kind.into(), changes.join(", "))
            }
            "reasoning" => Action::Tool("thinking".into(), String::new()),
            _ => Action::Tool(kind.into(), String::new()),
        };
        Some(Step {
            index,
            id: None,
            completed_item: done.then(|| kind.into()),
            duration: None,
            action,
            outcome,
        })
    }
}

fn unwrap_shell(command: &str) -> String {
    let mut parts = command.trim().splitn(3, ' ');
    let shell = parts.next().and_then(|s| s.rsplit('/').next());
    if let (Some("sh" | "bash" | "zsh" | "dash"), Some("-lc" | "-c"), Some(body)) =
        (shell, parts.next(), parts.next())
    {
        let body = body.trim();
        for quote in ['\'', '"'] {
            if let Some(inner) = body.strip_prefix(quote).and_then(|s| s.strip_suffix(quote)) {
                return inner.replace(r#"'"'"'"#, "'").replace(r#"'\''"#, "'");
            }
        }
        return body.to_owned();
    }
    command.to_owned()
}
