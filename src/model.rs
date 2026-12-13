use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::Value;

pub struct Expectations {
    pub effort: String,
    pub fast: bool,
}

impl Default for Expectations {
    fn default() -> Self {
        Self {
            effort: "max".into(),
            fast: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub name: String,
    pub effort: Option<String>,
    pub fast: Option<bool>,
}

impl Model {
    pub fn agy(raw: &str) -> Self {
        let efforts = ["low", "medium", "high", "xhigh", "max", "ultra"];
        let split = raw.rsplit_once('-').filter(|(_, e)| efforts.contains(e));
        let (name, effort) = split.map_or((raw, None), |(n, e)| (n, Some(e.to_owned())));
        Self {
            name: name.into(),
            effort,
            fast: None,
        }
    }

    pub fn mismatch(&self, expected: &Expectations) -> bool {
        self.fast.is_some_and(|fast| {
            fast != expected.fast || self.effort.as_ref() != Some(&expected.effort)
        })
    }

    pub fn full_name(&self) -> String {
        match (&self.effort, self.fast) {
            (Some(e), None) => format!("{}-{e}", self.name),
            _ => self.label(),
        }
    }

    pub fn label(&self) -> String {
        let speed = self.fast.map(|fast| if fast { "fast" } else { "normal" });
        let parts = [Some(self.name.as_str()), self.effort.as_deref(), speed];
        parts.into_iter().flatten().collect::<Vec<_>>().join(" ")
    }
}

fn newest(dir: PathBuf) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        paths.extend(entries.flatten().map(|e| e.path()));
        paths.sort_unstable_by(|a, b| b.cmp(a));
    }
    paths
}

pub fn session(root: &Path, thread: &str) -> Option<Model> {
    if thread.is_empty() {
        return None;
    }
    let suffix = format!("-{thread}.jsonl");
    let days = newest(root.into())
        .into_iter()
        .flat_map(newest)
        .flat_map(newest);
    let path = days
        .flat_map(newest)
        .find(|p| p.to_string_lossy().ends_with(&suffix))?;
    read_session(File::open(path).ok()?).ok().flatten()
}

fn record(line: &[u8]) -> Option<Value> {
    let s = std::str::from_utf8(line).ok()?;
    if !s.contains("\"turn_context\"") && !s.contains("\"thread_settings_applied\"") {
        return None;
    }
    serde_json::from_str(s).ok()
}

fn read_session(file: File) -> io::Result<Option<Model>> {
    let mut reader = BufReader::new(file);
    let mut settings = Value::Null;
    let mut turn = Value::Null;
    // Settings are near the start. Don't walk all the intervening tool output
    // to get the last turn of a resumed thread.
    for line in reader.by_ref().split(b'\n') {
        let Some(event) = record(&line?) else {
            continue;
        };
        if event["type"] == "turn_context" {
            turn = event;
        } else if event["type"] == "event_msg"
            && event["payload"]["type"] == "thread_settings_applied"
        {
            settings = event;
            let start = reader.stream_position()?;
            turn = last_turn(reader.get_mut(), start)?.unwrap_or(turn);
            break;
        }
    }
    let defaults = &settings["payload"]["thread_settings"];
    let current = &turn["payload"];
    let field = |key: &str, fallback: &str| {
        current[key]
            .as_str()
            .or_else(|| defaults[fallback].as_str())
            .map(str::to_owned)
    };
    Ok(field("model", "model").map(|name| Model {
        name,
        effort: field("effort", "reasoning_effort"),
        fast: Some(defaults["service_tier"] == "priority"),
    }))
}

fn last_turn(file: &mut File, start: u64) -> io::Result<Option<Value>> {
    let mut end = file.metadata()?.len();
    let mut buf = [0; 32 * 1024];
    let mut line = Vec::new();
    let parse = |s: &[u8]| record(s).filter(|v| v["type"] == "turn_context");
    while end > start {
        let size = (end - start).min(buf.len() as u64) as usize;
        end -= size as u64;
        file.seek(SeekFrom::Start(end))?;
        file.read_exact(&mut buf[..size])?;
        for &b in buf[..size].iter().rev() {
            if b == b'\n' {
                line.reverse();
                if let Some(event) = parse(&line) {
                    return Ok(Some(event));
                }
                line.clear();
            } else {
                line.push(b);
            }
        }
    }
    line.reverse();
    Ok(parse(&line))
}
