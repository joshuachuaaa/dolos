use super::*;
use std::collections::VecDeque;
use std::time::UNIX_EPOCH;

// Freehand has one tool, bash, so a line is a command, streamed text or the end.
// Its events carry no clock or model. launch-bash.sh adds `at` to every line
// and `model`, `effort` and `cwd` to the first.
#[derive(Default)]
pub(super) struct Parser {
    next: u64,
    text: Option<u64>,
    calls: VecDeque<u64>,
}

impl Parser {
    pub(super) fn parse(&mut self, v: &Value, cwd: Option<&str>) -> Option<LogEvent> {
        let at = v["at"]
            .as_u64()
            .and_then(|ms| UNIX_EPOCH.checked_add(Duration::from_millis(ms)));
        let kind = v["type"].as_str()?;
        let mut duration = None;
        let (index, action, outcome) = match kind {
            "session" => {
                *self = Self::default();
                let model = text(v, "model").map(|model| match text(v, "effort") {
                    Some(effort) => format!("{model}-{effort}"),
                    None => model,
                });
                return Some(LogEvent::Init {
                    at,
                    id: text(v, "id"),
                    model,
                    cwd: cwd.map(str::to_owned).or_else(|| text(v, "cwd")),
                });
            }
            "text" => {
                let index = self.text.unwrap_or_else(|| self.index());
                self.text = Some(index);
                let delta = v["delta"].as_str()?.to_owned();
                (index, Action::Message(delta, None), StepOutcome::Running)
            }
            // A failed call streams its text again from the start.
            "retry" => (
                self.text.take().unwrap_or_else(|| self.index()),
                Action::Message(String::new(), None),
                StepOutcome::Interrupted,
            ),
            "tool_start" => {
                self.text = None;
                let index = self.index();
                self.calls.push_back(index);
                let command = text(&v["args"], "command").unwrap_or_default();
                let action = Action::Tool("run_command".into(), command);
                (index, action, StepOutcome::Running)
            }
            "tool_end" => {
                let index = self.calls.pop_front().unwrap_or_else(|| self.index());
                let outcome;
                (outcome, duration) = ending(v["result"].as_str().unwrap_or_default());
                let action = Action::Tool("run_command".into(), String::new());
                (index, action, outcome)
            }
            "result" => {
                let status = text(v, "status").unwrap_or_else(|| "UNKNOWN".into());
                let summary = text(v, "summary").unwrap_or_default();
                let mut charge = crate::stats::Charge::reported(v);
                // Freehand counts a model without a known price as free.
                charge.usd = charge.usd.filter(|usd| *usd > 0.);
                let good = matches!(status.as_str(), "done" | "replied");
                return Some(LogEvent::Result(Report {
                    at,
                    status: if good {
                        "SUCCESS".into()
                    } else {
                        let reason = crate::ui::words(&summary);
                        format!(
                            "FAILED: {}",
                            if reason.is_empty() { status } else { reason }
                        )
                    },
                    // The last message is already streamed, so don't show it twice.
                    response: if good && self.text.take().is_some() {
                        String::new()
                    } else {
                        summary
                    },
                    charge,
                    tokens: tokens(v).unwrap_or_default(),
                    ..Report::default()
                }));
            }
            // Thinking and context edits only show that the worker is alive.
            _ => (self.next, Action::Other, StepOutcome::Running),
        };
        Some(LogEvent::Step(Step {
            at,
            index,
            id: None,
            completed_item: None,
            duration,
            action,
            outcome,
        }))
    }

    fn index(&mut self) -> u64 {
        self.next += 1;
        self.next
    }
}

// Freehand ends every command's output with a line of its own. Only the last line
// counts, because a command can print the same words.
fn ending(result: &str) -> (StepOutcome, Option<Duration>) {
    let last = result.lines().last().unwrap_or_default();
    let inner = last.strip_prefix('[').and_then(|s| s.strip_suffix(']'));
    let seconds = |s: &str| {
        let secs = s.strip_suffix('s')?.parse().ok()?;
        Duration::try_from_secs_f64(secs).ok()
    };
    if let Some((code, time)) = inner
        .and_then(|s| s.strip_prefix("exit ")?.split_once(", "))
        .and_then(|(code, time)| Some((code.parse().ok()?, seconds(time))))
    {
        return (StepOutcome::ExitCode(code), time);
    }
    if let Some(time) =
        inner.and_then(|s| s.strip_prefix("killed after ")?.strip_suffix(" timeout"))
    {
        return (StepOutcome::Terminated, seconds(time));
    }
    (StepOutcome::Error(clean(last)), None)
}
