use super::*;
use crate::ui::words;
use std::collections::HashMap;

#[derive(Default)]
pub struct Parser {
    steps: HashMap<Value, u64>,
    next: u64,
}

impl Parser {
    pub(super) fn parse(&mut self, v: &Value, cwd: Option<&str>) -> Option<LogEvent> {
        let kind = v["type"].as_str()?;
        Some(match kind {
            "thread.started" => {
                *self = Self::default();
                LogEvent::Init {
                    at: None,
                    id: text(v, "thread_id"),
                    model: None,
                    cwd: cwd.map(str::to_owned),
                }
            }
            "turn.completed" | "turn.failed" | "error" => {
                let (status, response) = if kind == "turn.completed" {
                    ("SUCCESS".into(), String::new())
                } else {
                    let error = message(&v["error"])
                        .or_else(|| text(v, "message"))
                        .unwrap_or_else(|| "unknown error".into());
                    (format!("FAILED: {}", words(&error)), error)
                };
                LogEvent::Result(Report {
                    status,
                    response,
                    charge: crate::stats::Charge::reported(v),
                    tokens: tokens(v).unwrap_or_default(),
                    ..Report::default()
                })
            }
            "item.started" | "item.updated" | "item.completed" => {
                LogEvent::Step(self.item(&v["item"], kind == "item.completed")?)
            }
            _ => return None,
        })
    }

    fn item(&mut self, v: &Value, done: bool) -> Option<Step> {
        let kind = v["type"].as_str()?;
        let id = v.get("id")?;
        let index = self.steps.remove(id).unwrap_or_else(|| {
            let index = self.next;
            self.next += 1;
            index
        });
        if !done {
            self.steps.insert(id.clone(), index);
        }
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
                if !done {
                    Action::Message(String::new(), None)
                } else if v["phase"] == "final_answer" {
                    Action::FinalAnswer(v["text"].as_str().unwrap_or_default().into())
                } else {
                    Action::Message(v["text"].as_str().unwrap_or_default().into(), None)
                }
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
                Action::Plan(plan(v["items"].as_array()?.iter().filter_map(|item| {
                    Some((text(item, "text")?, item["completed"] == true))
                })))
            }
            "file_change" => {
                let changes = array(&v["changes"])
                    .filter_map(|c| {
                        Some((
                            text(c, "kind").unwrap_or_else(|| "change".into()),
                            text(c, "path")?,
                        ))
                    })
                    .collect::<Vec<_>>();
                Action::Changes(changes)
            }
            "read_file" | "file_read" => {
                Action::Tool("read_file".into(), text(v, "path").unwrap_or_default())
            }
            "reasoning" => Action::Tool("thinking".into(), String::new()),
            _ => Action::Tool(kind.into(), String::new()),
        };
        Some(Step {
            at: None,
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

fn plan(items: impl Iterator<Item = (String, bool)>) -> Vec<ChecklistItem> {
    let mut current = false;
    items
        .map(|(title, done)| {
            let status = if done {
                ChecklistStatus::Done
            } else if current {
                ChecklistStatus::Pending
            } else {
                current = true;
                ChecklistStatus::InProgress
            };
            ChecklistItem { title, status }
        })
        .collect()
}

fn task(line: &str) -> Option<(String, bool)> {
    let item = line
        .trim_start()
        .strip_prefix(['-', '*'])?
        .strip_prefix(' ')?
        .trim_start();
    let (mark, title) = item.split_once("] ")?;
    let done = match mark {
        "[x" | "[X" => true,
        "[ " => false,
        _ => return None,
    };
    let title = title.trim();
    (!title.is_empty()).then(|| (title.into(), done))
}

// Only contiguous blocks count. A single checkbox is ordinary prose.
pub(crate) fn markdown_plan(text: &mut String) -> Option<Vec<ChecklistItem>> {
    if !text.contains("] ") {
        return None;
    }
    let mut lines = text.split_inclusive('\n').peekable();
    let mut prose = String::new();
    let mut latest = None;
    while let Some(line) = lines.next() {
        let Some(first) = task(line) else {
            prose.push_str(line);
            continue;
        };
        let mut items = vec![first];
        while let Some(next) = lines.peek().and_then(|s| task(s)) {
            items.push(next);
            lines.next();
        }
        if items.len() < 2 {
            prose.push_str(line);
        } else {
            latest = Some(plan(items.into_iter()));
        }
    }
    if latest.is_some() {
        *text = prose;
    }
    latest
}
