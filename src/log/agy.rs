use super::*;
use crate::ui::words;

pub(super) fn parse(v: &Value, cwd: Option<&str>) -> Option<LogEvent> {
    let kind = v["event"].as_str()?;
    let data = v.get(kind).unwrap_or(v);
    let id = || text(data, "conversation_id");
    let duration = || {
        Duration::try_from_secs_f64(data["duration_seconds"].as_f64()?)
            .ok()
            .filter(|d| d.as_secs() <= i64::MAX as u64)
    };
    Some(match kind {
        "init" => LogEvent::Init {
            at: None,
            id: text(v, "conversation_id").or_else(id),
            model: text(data, "model"),
            cwd: cwd
                .map(str::to_owned)
                .or_else(|| data["cwd"].as_str().map(str::to_owned)),
        },
        "result" => LogEvent::Result(Report {
            at: None,
            id: id().or_else(|| text(v, "conversation_id")),
            status: text(data, "status").unwrap_or_else(|| "UNKNOWN".into()),
            response: text(data, "response").unwrap_or_default(),
            duration: duration(),
            charge: crate::stats::Charge::reported(data),
            tokens: tokens(data).unwrap_or_default(),
            denied: array(&data["denied_actions"])
                .filter_map(|a| text(a, "action"))
                .collect(),
        }),
        "step_update" => {
            let mut outcome = match data["state"].as_str() {
                Some("ACTIVE") => StepOutcome::Running,
                Some("DONE") => StepOutcome::Done,
                Some("ERROR") => StepOutcome::Error(
                    message(&data["tool_info"]["error"]).unwrap_or_else(|| "tool error".into()),
                ),
                _ => return None,
            };
            let action = match data["step_type"].as_str() {
                Some("agent_response") => Action::Message(
                    data["text_delta"].as_str().unwrap_or_default().into(),
                    tokens(data),
                ),
                Some("tool") => tool(data, &mut outcome),
                _ => Action::Other,
            };
            LogEvent::Step(Step {
                at: None,
                index: data["step_index"].as_u64()?,
                id: id(),
                completed_item: None,
                duration: duration(),
                action,
                outcome,
            })
        }
        _ => return None,
    })
}

fn tool(v: &Value, outcome: &mut StepOutcome) -> Action {
    let info = &v["tool_info"];
    let name = text(v, "tool_name")
        .or_else(|| text(info, "name"))
        .unwrap_or_else(|| "tool".into());
    let p = &info["parameters"];
    let param = |keys: &[&str]| keys.iter().find_map(|k| text(p, k)).unwrap_or_default();
    let output = info["output"].as_str().unwrap_or_default();
    let target = match name.as_str() {
        "run_command" => {
            if *outcome == StepOutcome::Done {
                *outcome = command_outcome(output);
            }
            param(&["CommandLine", "command"])
        }
        "read_file" | "write_file" | "edit_file" => {
            param(&["Path", "TargetFile", "AbsolutePath", "path"])
        }
        "update_steps" if p["steps"].is_array() => {
            return Action::Plan(array(&p["steps"]).filter_map(checklist_item).collect());
        }
        "manage_task" => {
            let action = param(&["Action", "action"]);
            let task = param(&["TaskId", "task_id"]);
            let short = task.rsplit('/').next().unwrap_or_default();
            let index = short.strip_prefix("task-").and_then(|s| s.parse().ok());
            let running = task_running(output)
                .or_else(|| action.eq_ignore_ascii_case("kill").then_some(false));
            return Action::Task(
                format!("{action} {short}").trim_end().into(),
                index.zip(running),
            );
        }
        _ => {
            let keys = [
                "Path",
                "TargetFile",
                "AbsolutePath",
                "Query",
                "Role",
                "Url",
                "Prompt",
            ];
            keys.iter()
                .filter_map(|k| p[k].as_str())
                .map(words)
                .find(|s| !s.is_empty())
                .unwrap_or_default()
        }
    };
    Action::Tool(name, target)
}

fn checklist_item(v: &Value) -> Option<ChecklistItem> {
    use ChecklistStatus::*;
    let status = match v["status"].as_str() {
        Some("done") => Done,
        Some("in_progress") => InProgress,
        Some("skipped") => Skipped,
        Some("failed") => Failed,
        _ => Pending,
    };
    Some(ChecklistItem {
        title: text(v, "title")?,
        status,
    })
}

// Only the preamble is authoritative. Command output can itself contain exit messages.
fn command_outcome(output: &str) -> StepOutcome {
    for line in output.lines().take(12).map(str::trim) {
        if matches!(line, "Command output:" | "No output from the command.") {
            break;
        }
        if let Some(code) = line
            .strip_prefix("Command exited with code ")
            .and_then(|s| s.trim_end_matches('.').parse().ok())
        {
            return StepOutcome::ExitCode(code);
        }
        if line.starts_with("Command was terminated by signal or canceled") {
            return StepOutcome::Terminated;
        }
    }
    StepOutcome::Done
}

fn task_running(output: &str) -> Option<bool> {
    for line in output.lines().take(6).map(str::trim) {
        if let Some(status) = line.strip_prefix("Status:") {
            return match status.trim().to_ascii_uppercase().as_str() {
                "RUNNING" | "ACTIVE" | "PENDING" => Some(true),
                "DONE" | "COMPLETED" | "FAILED" | "CANCELLED" | "CANCELED" | "ERROR" => Some(false),
                _ => None,
            };
        }
        if line.starts_with("Task ") && line.ends_with("cancelled.") {
            return Some(false);
        }
    }
    None
}

pub enum ErrEvent {
    NoOutputProduced(String),
    WaitingOnBackground(usize),
}

pub fn parse_err_line(line: &str) -> Option<ErrEvent> {
    let line = clean(line);
    let line = line.trim();
    if line.starts_with("jetski: no output produced") {
        return Some(ErrEvent::NoOutputProduced(line.into()));
    }
    let rest = line.strip_prefix("root agent idle; waiting for ")?;
    let count = rest
        .split_whitespace()
        .next()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    Some(ErrEvent::WaitingOnBackground(count))
}
