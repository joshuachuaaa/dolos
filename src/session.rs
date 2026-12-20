use crate::model::Model;
use crate::tail::{Tail, regular};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn newest(dir: PathBuf) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        paths.extend(entries.flatten().map(|e| e.path()));
        paths.sort_unstable_by(|a, b| b.cmp(a));
    }
    paths
}

fn rollouts(root: PathBuf) -> impl Iterator<Item = PathBuf> {
    newest(root)
        .into_iter()
        .flat_map(newest)
        .flat_map(newest)
        .flat_map(newest)
}

// Owned by the background worker. Resumes append to the same rollout.
#[derive(Default)]
pub(crate) struct Sessions {
    root: Option<PathBuf>,
    files: HashMap<PathBuf, Session>,
    paths: HashMap<String, PathBuf>,
    pub demo_end: Option<SystemTime>,
}

impl Sessions {
    pub fn new(root: Option<PathBuf>, demo: bool) -> Self {
        let mut sessions = Self {
            root,
            ..Self::default()
        };
        // Use a single clock for the whole demo, including a command which
        // started before the newest record in another job.
        if let Some(root) = sessions.root.clone().filter(|_| demo) {
            for path in rollouts(root) {
                let mut session = Session::default();
                if session.read(&path).is_err() {
                    continue;
                }
                sessions.demo_end = sessions
                    .demo_end
                    .max(session.turns.last().and_then(|t| t.last));
                sessions.files.insert(path, session);
            }
        }
        sessions
    }

    pub fn get(&mut self, id: &str) -> Option<&Session> {
        if id.is_empty() {
            return None;
        }
        if !self.paths.contains_key(id) {
            let suffix = format!("-{id}.jsonl");
            let matches = |path: &PathBuf| path.to_string_lossy().ends_with(&suffix);
            let path = self
                .files
                .keys()
                .find(|p| matches(p))
                .cloned()
                .or_else(|| rollouts(self.root.clone()?).find(matches))?;
            self.paths.insert(id.to_owned(), path);
        }
        let path = &self.paths[id];
        let session = self.files.entry(path.clone()).or_default();
        if session.read(path).is_err() {
            self.paths.remove(id);
            return None;
        }
        Some(session)
    }
}

#[derive(Default)]
pub(crate) struct Session {
    tail: Tail,
    settings: Value,
    context: Value,
    pub turns: Vec<Turn>,
}

#[derive(Default)]
pub(crate) struct Turn {
    explicit: bool,
    pub model: Option<Model>,
    pub start: Option<SystemTime>,
    pub last: Option<SystemTime>,
    pub items: Vec<Item>,
}

pub(crate) struct Item {
    pub kind: String,
    pub start: Option<SystemTime>,
    pub end: Option<SystemTime>,
}

fn millis(value: &Value) -> Option<SystemTime> {
    let ms = value.as_u64().or_else(|| value.as_str()?.parse().ok())?;
    UNIX_EPOCH.checked_add(Duration::from_millis(ms))
}

impl Session {
    fn read(&mut self, path: &Path) -> std::io::Result<()> {
        let (file, meta) = regular(path)?;
        if self.tail.reset_needed(&file, &meta)? {
            *self = Self::default();
        }
        let mut tail = std::mem::take(&mut self.tail);
        tail.read(file, &meta, false, |line| {
            if let Ok(event) = serde_json::from_str::<Value>(line) {
                self.record(event);
            }
        })?;
        self.tail = tail;
        Ok(())
    }

    fn record(&mut self, event: Value) {
        let at = event["timestamp"]
            .as_str()
            .and_then(|s| humantime::parse_rfc3339(s).ok());
        let payload = &event["payload"];
        let message = match event["type"].as_str() {
            Some("event_msg") => payload["type"].as_str(),
            Some("turn_context") => {
                self.context = payload.clone();
                None
            }
            _ => None,
        };
        // Metadata can precede the first task. A later task starts a new
        // turn even if the previous one finished without any items.
        let started = message == Some("task_started");
        if self
            .turns
            .last()
            .is_none_or(|t| started && (t.explicit || !t.items.is_empty()))
        {
            self.turns.push(Turn::default());
        }
        let turn = self.turns.last_mut().unwrap();
        if started {
            turn.explicit = true;
            turn.start = at;
        }
        let start = millis(&payload["started_at_ms"]);
        let end = millis(&payload["completed_at_ms"]);
        turn.start = turn.start.or(start).or(at);
        turn.last = at.or(end).or(turn.last);
        match message {
            Some("item_completed") => {
                let kind = payload["item"]["type"].as_str().unwrap_or_default();
                if !matches!(
                    kind,
                    "Reasoning" | "UserMessage" | "ContextCompaction" | "ImageView" | "Extension"
                ) {
                    turn.items.push(Item {
                        kind: kind.into(),
                        start,
                        end,
                    });
                }
            }
            Some("thread_settings_applied") => self.settings = payload["thread_settings"].clone(),
            _ => {}
        }
        if started || event["type"] == "turn_context" || message == Some("thread_settings_applied")
        {
            let model = self.model();
            self.turns.last_mut().unwrap().model = model;
        }
    }

    pub fn model(&self) -> Option<Model> {
        let field = |key: &str, fallback: &str| {
            self.context[key]
                .as_str()
                .or_else(|| self.settings[fallback].as_str())
                .map(crate::log::clean)
        };
        Some(Model {
            name: field("model", "model")?,
            effort: field("effort", "reasoning_effort"),
            fast: Some(self.settings["service_tier"] == "priority"),
        })
    }
}
