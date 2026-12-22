use super::*;
use std::collections::HashMap;

// `claude -p --output-format stream-json --verbose`: one content block per line.
// launch-bash.sh adds `at` to every line and `effort` to the first.
#[derive(Default)]
pub(super) struct Parser {
    next: u64,
    calls: HashMap<String, (u64, String)>,
    said: String,
}

impl Parser {
    pub(super) fn parse(&mut self, v: &Value, cwd: Option<&str>) -> Option<LogEvent> {
        let at = v["at"]
            .as_u64()
            .and_then(|ms| SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(ms)))
            .or_else(|| humantime::parse_rfc3339(v["timestamp"].as_str()?).ok());
        let kind = v["type"].as_str()?;
        let block = &v["message"]["content"][0];
        let mut done = None;
        let (index, action, outcome) = match (kind, block["type"].as_str()) {
            ("system", _) if v["subtype"] == "init" => {
                *self = Self::default();
                let model = text(v, "model").map(|model| match text(v, "effort") {
                    Some(effort) => format!("{model}-{effort}"),
                    None => model,
                });
                return Some(LogEvent::Init {
                    at,
                    id: text(v, "session_id"),
                    model,
                    cwd: cwd.map(str::to_owned).or_else(|| text(v, "cwd")),
                });
            }
            ("assistant", Some("text")) => {
                self.said = block["text"].as_str()?.to_owned();
                done = Some("agent_message".into());
                // A following command leaves this as progress. The result makes it the report.
                let action = Action::FinalAnswer(self.said.clone());
                (self.index(), action, StepOutcome::Done)
            }
            ("assistant", Some("tool_use")) => {
                let name = text(block, "name").unwrap_or_else(|| "tool".into());
                let input = &block["input"];
                let (name, target) = match name.as_str() {
                    "Bash" => ("run_command", text(input, "command")),
                    "Read" => ("read_file", text(input, "file_path")),
                    "Write" => ("write_file", text(input, "file_path")),
                    "Edit" => ("edit_file", text(input, "file_path")),
                    other => (other, text(input, "description")),
                };
                let index = self.index();
                self.calls.insert(text(block, "id")?, (index, name.into()));
                let action = Action::Tool(name.into(), target.unwrap_or_default());
                (index, action, StepOutcome::Running)
            }
            ("user", Some("tool_result")) => {
                let (index, name) = self.calls.remove(block["tool_use_id"].as_str()?)?;
                let outcome = ending(block, name == "run_command");
                (index, Action::Tool(name, String::new()), outcome)
            }
            ("result", _) => {
                let good = v["is_error"] != true && v["subtype"] == "success";
                let response = text(v, "result")
                    .or_else(|| message(&v["errors"][0]))
                    .unwrap_or_default();
                let usage = &v["usage"];
                return Some(LogEvent::Result(Report {
                    at,
                    status: if good {
                        "SUCCESS".into()
                    } else {
                        let reason = crate::ui::words(&response);
                        let kind = || text(v, "subtype").unwrap_or_else(|| "error".into());
                        format!(
                            "FAILED: {}",
                            if reason.is_empty() { kind() } else { reason }
                        )
                    },
                    // The result repeats the last message, which is already in the history.
                    response: if good && response == clean(&self.said) {
                        String::new()
                    } else {
                        response
                    },
                    charge: crate::stats::Charge {
                        usd: v["total_cost_usd"].as_f64().filter(|n| *n >= 0.),
                        ..Default::default()
                    },
                    tokens: usage["output_tokens"].as_u64().unwrap_or_default(),
                    ..Report::default()
                }));
            }
            // Thinking, hooks and limits only show that the worker is alive.
            _ => (self.next, Action::Other, StepOutcome::Running),
        };
        Some(LogEvent::Step(Step {
            at,
            index,
            id: None,
            completed_item: done,
            duration: None,
            action,
            outcome,
        }))
    }

    fn index(&mut self) -> u64 {
        self.next += 1;
        self.next
    }
}

// A failed command's result opens with its exit code. A successful one has only its output.
fn ending(block: &Value, command: bool) -> StepOutcome {
    if block["is_error"] != true {
        return if command {
            StepOutcome::ExitCode(0)
        } else {
            StepOutcome::Done
        };
    }
    let output = block["content"]
        .as_str()
        .or_else(|| block["content"][0]["text"].as_str())
        .unwrap_or("tool error");
    let first = output.lines().next().unwrap_or_default();
    match first
        .strip_prefix("Exit code ")
        .and_then(|code| code.trim().parse().ok())
    {
        Some(code) => StepOutcome::ExitCode(code),
        None => StepOutcome::Error(clean(first)),
    }
}
