use crate::session::Sessions;
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::process::{Pid, Signal, kill_process_group};
use std::collections::HashMap;
use std::io::{self, Read};
use std::os::unix::{ffi::OsStrExt, fs::MetadataExt, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{
    Arc,
    mpsc::{Receiver, Sender, TryRecvError, channel},
};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// Listing more than this would swamp the Files view. The count stays exact.
const LISTED: usize = 5000;
const GIT_LIMIT: Duration = Duration::from_millis(250);
const WAIT_LIMIT: Duration = Duration::from_secs(2);

// Dropping the request cancels queued work before it touches the filesystem.
pub(crate) struct Request<T> {
    reply: Receiver<T>,
    _interest: Arc<()>,
}

type Work<S> = Box<dyn FnOnce(&mut S) + Send>;

fn queue<S: 'static>(init: impl FnOnce() -> S + Send + 'static) -> Sender<Work<S>> {
    let (tx, rx) = channel::<Work<S>>();
    // On spawn failure the receiver drops and requests report disconnection.
    let _ = thread::Builder::new().spawn(move || {
        let mut state = init();
        for work in rx {
            work(&mut state);
        }
    });
    tx
}

fn request<S, T: Send + 'static>(
    queue: &Sender<Work<S>>,
    read: impl FnOnce(&mut S) -> T + Send + 'static,
) -> Request<T> {
    let (tx, reply) = channel();
    let interest = Arc::new(());
    let active = Arc::downgrade(&interest);
    let _ = queue.send(Box::new(move |state| {
        if active.upgrade().is_some() {
            let _ = tx.send(read(state));
        }
    }));
    Request {
        reply,
        _interest: interest,
    }
}

/// Uncommitted files in a worktree, each with the time it last changed.
#[derive(Clone, Default)]
pub(crate) struct Changes {
    pub count: usize,
    pub files: Arc<[(PathBuf, SystemTime)]>,
}

#[derive(Default)]
struct Count {
    checked: Option<Instant>,
    pending: Option<Request<Option<Changes>>>,
    value: Option<Changes>,
    used: bool,
}

pub struct Background {
    sessions: Sender<Work<Sessions>>,
    git: Sender<Work<()>>,
    counts: HashMap<String, Count>,
    pub wait: bool,
    budget: Duration,
    pub demo: bool,
}

impl Background {
    pub fn start(wait: bool, demo_sessions: Option<PathBuf>) -> Self {
        let demo = demo_sessions.is_some();
        let sessions = queue(move || {
            let root = demo_sessions.or_else(|| {
                std::env::var_os("HOME")
                    .filter(|s| !s.is_empty())
                    .map(|p| PathBuf::from(p).join(".codex/sessions"))
            });
            Sessions::new(root, demo)
        });
        Self {
            sessions,
            git: queue(|| ()),
            counts: HashMap::new(),
            wait,
            budget: WAIT_LIMIT,
            demo,
        }
    }

    pub(crate) fn session<T: Send + 'static>(
        &self,
        read: impl FnOnce(&mut Sessions) -> T + Send + 'static,
    ) -> Request<T> {
        request(&self.sessions, read)
    }

    pub(crate) fn receive<T>(&mut self, pending: &mut Option<Request<T>>) -> io::Result<Option<T>> {
        receive(pending, self.wait, &mut self.budget)
    }

    pub(crate) fn files(&mut self, cwd: &str) -> Option<Changes> {
        if self.demo {
            return None;
        }
        let slot = self.counts.entry(cwd.into()).or_default();
        slot.used = true;
        let due = slot
            .checked
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(10));
        if due && slot.pending.is_none() && self.budget > GIT_LIMIT + Duration::from_millis(50) {
            let path = cwd.to_owned();
            slot.pending = Some(request(&self.git, move |_| changed(&path)));
        }
        if let Some(value) =
            receive(&mut slot.pending, self.wait, &mut self.budget).unwrap_or(Some(None))
        {
            slot.value = value;
            slot.checked = Some(Instant::now());
        }
        slot.value.clone()
    }

    pub(crate) fn finish_poll(&mut self) {
        self.counts.retain(|_, slot| std::mem::take(&mut slot.used));
        self.budget = WAIT_LIMIT;
    }
}

// Share one wait budget across all jobs in a snapshot.
fn receive<T>(
    pending: &mut Option<Request<T>>,
    wait: bool,
    budget: &mut Duration,
) -> io::Result<Option<T>> {
    let Some(req) = pending.as_ref() else {
        return Ok(None);
    };
    let result = if wait {
        let start = Instant::now();
        let result = req.reply.recv_timeout(*budget).map_err(|e| match e {
            std::sync::mpsc::RecvTimeoutError::Timeout => {
                io::Error::other("background wait timed out")
            }
            _ => io::Error::other("background worker unavailable"),
        });
        *budget = budget.saturating_sub(start.elapsed());
        result
    } else {
        match req.reply.try_recv() {
            Err(TryRecvError::Empty) => return Ok(None),
            result => result.map_err(io::Error::other),
        }
    };
    *pending = None;
    result.map(Some)
}

// A shell command leaves no path in the log, so date each file on disk. Unlike
// mtime, ctime survives `cp -p` and `touch -d`. A deletion only marks its folder.
fn dated(root: &Path, status: &[u8]) -> Changes {
    let mut records = status.split(|&b| b == 0).filter(|r| r.len() > 3);
    let mut files = Vec::new();
    let mut count = 0;
    while let Some(record) = records.next() {
        count += 1;
        let mut paths = vec![&record[3..]];
        if record[..2].iter().any(|b| matches!(b, b'R' | b'C')) {
            paths.extend(records.next());
        }
        if files.len() >= LISTED {
            continue;
        }
        for path in paths {
            let path = root.join(std::ffi::OsStr::from_bytes(path));
            let at = match path.symlink_metadata() {
                Ok(meta) => u64::try_from(meta.ctime()).ok().and_then(|secs| {
                    UNIX_EPOCH.checked_add(Duration::new(secs, meta.ctime_nsec() as u32))
                }),
                Err(_) => path
                    .ancestors()
                    .find_map(|dir| dir.symlink_metadata().ok()?.modified().ok()),
            };
            files.extend(at.map(|at| (path, at)));
        }
    }
    Changes {
        count,
        files: files.into(),
    }
}

fn changed(cwd: &str) -> Option<Changes> {
    let mut child = Command::new("git")
        .args([
            "--no-optional-locks",
            "-C",
            cwd,
            "status",
            "--porcelain",
            "-z",
            "-uall",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .process_group(0)
        .spawn()
        .ok()?;
    let start = Instant::now();
    // Drain even very large status output without blocking on a full pipe or
    // a helper that holds stdout open. Kill the group and reap on any error.
    let result = (|| {
        let mut out = child.stdout.take()?;
        fcntl_setfl(&out, fcntl_getfl(&out).ok()? | OFlags::NONBLOCK).ok()?;
        let mut buf = [0; 16384];
        let mut status = Vec::new();
        while start.elapsed() < GIT_LIMIT {
            match out.read(&mut buf) {
                Ok(0) => {
                    if let Some(exit) = child.try_wait().ok()? {
                        return Some(exit.success().then_some(status));
                    }
                }
                Ok(n) => {
                    status.extend_from_slice(&buf[..n]);
                    continue;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                Err(_) => return None,
            }
            thread::sleep(Duration::from_millis(2));
        }
        None
    })();
    if result.is_none() {
        if let Some(pid) = Pid::from_raw(child.id() as i32) {
            let _ = kill_process_group(pid, Signal::Kill);
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    let status = result.flatten()?;
    // Git prints paths from the top of the worktree, whatever folder it ran in.
    let root = Path::new(cwd)
        .canonicalize()
        .ok()
        .and_then(|dir| Some(crate::files::repo(&dir)?.0));
    Some(match root {
        Some(root) => dated(&root, &status),
        None => Changes {
            count: dated(Path::new(""), &status).count,
            ..Changes::default()
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_git_does_not_hold_up_sessions_and_stale_work_is_skipped() {
        let mut bg = Background::start(true, None);
        let (release, blocked) = channel();
        let _git = request(&bg.git, move |_| blocked.recv_timeout(WAIT_LIMIT));
        let (send, recv) = channel();
        let _first = bg.session(move |_| recv.recv_timeout(WAIT_LIMIT));
        let (signal, seen) = channel();
        drop(bg.session(move |_| signal.send(())));
        send.send(()).unwrap();
        let mut reply = Some(bg.session(|_| 42));
        bg.budget = Duration::from_millis(500);
        assert_eq!(bg.receive(&mut reply).unwrap(), Some(42));
        assert!(seen.try_recv().is_err());
        release.send(()).unwrap();
        bg.budget = Duration::ZERO;
        let mut slow = Some(bg.session(|_| thread::sleep(Duration::from_millis(50))));
        assert!(bg.receive(&mut slow).is_err());
    }

    #[test]
    fn shared_git_count_expires_when_the_last_job_leaves() {
        let mut bg = Background::start(true, None);
        bg.counts.insert(
            "tree".into(),
            Count {
                checked: Some(Instant::now()),
                value: Some(Changes {
                    count: 3,
                    ..Changes::default()
                }),
                ..Count::default()
            },
        );
        assert_eq!(bg.files("tree").unwrap().count, 3);
        bg.finish_poll();
        assert_eq!(bg.files("tree").unwrap().count, 3);
        bg.finish_poll();
        bg.finish_poll();
        assert!(bg.counts.is_empty());
    }
}
