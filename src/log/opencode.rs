use super::*;
use crate::ui::words;
use std::collections::HashMap;
use std::time::UNIX_EPOCH;

#[derive(Default)]
pub(super) struct Parser {
    active: bool,
    session: Option<String>,
    calls: HashMap<String, u64>,
    next: u64,
}

impl Parser {
    pub(super) fn parse(&mut self, v: &Value, cwd: Option<&str>) -> Option<LogEvent> {
        let at = v["timestamp"]
            .as_u64()
            .and_then(|ms| UNIX_EPOCH.checked_add(Duration::from_millis(ms)));
        let part = &v["part"];
        let id = text(v, "sessionID").or_else(|| text(part, "sessionID"));
        let kind = v["type"].as_str()?;
        Some(match kind {
            "step_start" => {
                // Every model call starts a step, including those after tool calls.
                if self.active && (id.is_none() || self.session == id) {
                    return None;
                }
                *self = Self {
                    active: true,
                    session: id.clone(),
                    ..Self::default()
                };
                LogEvent::Init {
                    at,
                    id,
                    model: text(v, "model").or_else(|| text(part, "model")),
                    cwd: cwd.map(str::to_owned).or_else(|| text(v, "cwd")),
                }
            }
            "tool_use" => {
                let state = &part["state"];
                let mut outcome = match state["status"].as_str()? {
                    "pending" | "running" => StepOutcome::Running,
                    "completed" => StepOutcome::Done,
                    "error" => StepOutcome::Error(
                        message(&state["error"]).unwrap_or_else(|| "tool error".into()),
                    ),
                    _ => return None,
                };
                let name = part["tool"].as_str()?;
                let action = tool(name, state, &mut outcome);
                let done = outcome != StepOutcome::Running;
                let key = text(part, "callID").or_else(|| text(part, "id"));
                let index = key
                    .as_ref()
                    .and_then(|k| self.calls.remove(k))
                    .unwrap_or_else(|| self.index());
                if let (false, Some(key)) = (done, key) {
                    self.calls.insert(key, index);
                }
                LogEvent::Step(Step {
                    at,
                    id,
                    index,
                    action,
                    outcome,
                    completed_item: done.then(|| name.into()),
                    duration: elapsed(&state["time"]),
                })
            }
            "text" => LogEvent::Step(Step {
                at,
                id,
                index: self.index(),
                completed_item: Some("agent_message".into()),
                duration: None,
                outcome: StepOutcome::Done,
                // A following tool leaves this as progress. A stop promotes it to a report.
                action: Action::FinalAnswer(part["text"].as_str()?.into()),
            }),
            "step_finish" => {
                let usage = &part["tokens"];
                let tokens = usage["output"]
                    .as_u64()
                    .unwrap_or_default()
                    .saturating_add(usage["reasoning"].as_u64().unwrap_or_default());
                let charge = crate::stats::Charge {
                    usd: part["cost"].as_f64().filter(|n| *n >= 0.),
                    input: usage["input"].as_u64().map(|n| {
                        n.saturating_add(usage["cache"]["read"].as_u64().unwrap_or_default())
                            .saturating_add(usage["cache"]["write"].as_u64().unwrap_or_default())
                    }),
                    output: usage["output"].as_u64().map(|_| tokens),
                };
                let reason = part["reason"].as_str()?;
                if reason == "tool-calls" {
                    return Some(LogEvent::Usage { at, tokens, charge });
                }
                self.active = false;
                let status = if reason == "stop" {
                    "SUCCESS".into()
                } else {
                    format!("FAILED: {}", clean(reason))
                };
                LogEvent::Result(Report {
                    at,
                    id,
                    status,
                    tokens,
                    charge,
                    ..Report::default()
                })
            }
            "error" => {
                self.active = false;
                let response = message(&v["error"]["data"])
                    .or_else(|| message(&v["error"]))
                    .or_else(|| text(v, "message"))
                    .unwrap_or_else(|| "OpenCode failed".into());
                LogEvent::Result(Report {
                    at,
                    id,
                    status: format!("FAILED: {}", words(&response)),
                    response,
                    ..Report::default()
                })
            }
            _ => return None,
        })
    }

    fn index(&mut self) -> u64 {
        self.next += 1;
        self.next
    }
}

fn elapsed(time: &Value) -> Option<Duration> {
    let ms = time["end"].as_u64()?.checked_sub(time["start"].as_u64()?)?;
    Some(Duration::from_millis(ms))
}

// Only display arguments that identify the operation. File contents, patches,
// reasoning and arbitrary tool output don't belong in the dashboard.
fn tool(name: &str, state: &Value, outcome: &mut StepOutcome) -> Action {
    let input = &state["input"];
    let path = text(input, "path")
        .or_else(|| text(input, "filePath"))
        .unwrap_or_default();
    let (name, target) = match name {
        "read"
            if state["output"]
                .as_str()
                .is_some_and(|s| s.starts_with("Read directory ")) =>
        {
            ("list", path)
        }
        "read" => ("read_file", path),
        "write" => ("write_file", path),
        "edit" | "multiedit" => ("edit_file", path),
        "glob" | "grep" => {
            let mut target = text(input, "pattern").unwrap_or_default();
            if !path.is_empty() {
                target.push_str(&format!(" in {path}"));
            }
            (name, target)
        }
        "shell" | "bash" => {
            let meta = &state["metadata"];
            let code = meta["exit"]
                .as_i64()
                .or_else(|| meta["metadata"]["exit"].as_i64());
            if let (StepOutcome::Done, Some(code)) =
                (&*outcome, code.and_then(|n| i32::try_from(n).ok()))
            {
                *outcome = StepOutcome::ExitCode(code);
            }
            ("run_command", text(input, "command").unwrap_or_default())
        }
        _ => (name, path),
    };
    Action::Tool(name.into(), target)
}
