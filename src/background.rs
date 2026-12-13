use crate::session::Sessions;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

enum Work {
    Files(String, Sender<Option<usize>>),
    Session(Box<dyn FnOnce(&mut Sessions) + Send>),
}

#[derive(Default)]
struct Count {
    checked: Option<Instant>,
    pending: Option<Receiver<Option<usize>>>,
    value: Option<usize>,
}

pub struct Background {
    send: Sender<Work>,
    counts: HashMap<String, Count>,
    pub wait: bool,
    pub demo: bool,
}

impl Background {
    pub fn start(wait: bool, demo_sessions: Option<PathBuf>) -> Self {
        let demo = demo_sessions.is_some();
        let (send, requests) = channel();
        std::thread::spawn(move || {
            let root = demo_sessions.or_else(|| {
                std::env::var_os("HOME")
                    .filter(|s| !s.is_empty())
                    .map(|p| PathBuf::from(p).join(".codex/sessions"))
            });
            let mut sessions = Sessions::new(root, demo);
            for work in requests {
                match work {
                    Work::Files(path, reply) => {
                        let _ = reply.send(changed(&path));
                    }
                    Work::Session(read) => read(&mut sessions),
                }
            }
        });
        Self {
            send,
            counts: HashMap::new(),
            wait,
            demo,
        }
    }

    pub(crate) fn session<T: Send + 'static>(
        &self,
        read: impl FnOnce(&mut Sessions) -> T + Send + 'static,
    ) -> Receiver<T> {
        let (tx, rx) = channel();
        let _ = self.send.send(Work::Session(Box::new(move |sessions| {
            let _ = tx.send(read(sessions));
        })));
        rx
    }

    pub fn files(&mut self, cwd: &str) -> Option<usize> {
        if self.demo {
            return None;
        }
        let slot = self.counts.entry(cwd.into()).or_default();
        let due = slot
            .checked
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(10));
        if due && slot.pending.is_none() {
            let (tx, rx) = channel();
            let _ = self.send.send(Work::Files(cwd.into(), tx));
            slot.pending = Some(rx);
        }
        if let Some(value) = receive(&mut slot.pending, self.wait) {
            slot.value = value;
            slot.checked = Some(Instant::now());
        }
        slot.value
    }
}

// Only snapshots wait for the worker.
pub fn receive<T>(pending: &mut Option<Receiver<T>>, wait: bool) -> Option<T> {
    let rx = pending.as_ref()?;
    let reply = if wait {
        rx.recv().ok()?
    } else {
        rx.try_recv().ok()?
    };
    *pending = None;
    Some(reply)
}

fn changed(cwd: &str) -> Option<usize> {
    let args = ["--no-optional-locks", "-C", cwd, "status", "--porcelain"];
    let out = Command::new("git").args(args).output().ok()?;
    let lines = out.stdout.split(|&b| b == b'\n');
    out.status
        .success()
        .then(|| lines.filter(|s| !s.is_empty()).count())
}
