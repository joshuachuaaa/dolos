use crate::background::{Background, receive};
use crate::job::JobState;
use crate::log::{ErrEvent, Parser, Worker, job_log, parse_err_line};
use crate::model::Model;
use std::collections::HashMap;
use std::fs::{self, File, Metadata};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::SystemTime;

pub(crate) fn tail(path: &Path, offset: &mut u64) -> io::Result<(Metadata, String)> {
    let mut file = File::open(path)?;
    let meta = file.metadata()?;
    if meta.len() < *offset {
        *offset = 0;
    }
    let mut buf = Vec::new();
    if meta.len() > *offset {
        file.seek(SeekFrom::Start(*offset))?;
        file.read_to_end(&mut buf)?;
    }
    // Retry a torn JSON or UTF-8 sequence from its beginning on the next poll.
    buf.truncate(buf.iter().rposition(|&b| b == b'\n').map_or(0, |n| n + 1));
    *offset += buf.len() as u64;
    let lines = String::from_utf8(buf)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    Ok((meta, lines))
}

struct Reader {
    offset: u64,
    first: bool,
    stderr: u64,
    parser: Parser,
    replay: Option<Receiver<JobState>>,
    lookup: Option<Receiver<Option<Model>>>,
}

impl Reader {
    fn new(job: &JobState) -> Self {
        Self {
            offset: 0,
            first: true,
            stderr: 0,
            parser: Parser::new(job.worker()),
            replay: None,
            lookup: None,
        }
    }

    fn poll(&mut self, job: &mut JobState, now: SystemTime, bg: &mut Background) {
        // Install the initial state before applying any newly appended events.
        if let Some(initial) = receive(&mut self.replay, bg.wait) {
            *job = initial;
        } else if self.replay.is_some() {
            return;
        }
        let old = self.offset;
        let Ok((meta, lines)) = tail(&job.log_path, &mut self.offset) else {
            return;
        };
        if meta.len() < old {
            *job = JobState::new(job.log_path.clone());
            *self = Self {
                offset: self.offset,
                ..Self::new(job)
            };
        }
        let cwd_file = job.log_path.with_file_name(format!("{}.cwd", job.name));
        let sidecar = fs::read_to_string(cwd_file).ok();
        let cwd = sidecar.as_deref().map(str::trim).filter(|s| !s.is_empty());
        if let Some(path) = cwd.filter(|&path| job.cwd.as_deref() != Some(path)) {
            job.cwd = Some(path.into());
        }

        let runs = job.run_count;
        // After observing an empty Codex log, time its first append live.
        let initial = self.first || (old == 0 && job.worker() == Worker::Agy);
        self.first = false;
        let events = lines.lines().filter_map(|s| self.parser.parse(s, cwd));
        if initial && !lines.is_empty() {
            // A demo replays at startup, regardless of when it was checked out.
            let (end, start) = if bg.demo {
                (now, None)
            } else {
                (meta.modified().unwrap_or(now), meta.created().ok())
            };
            let events = events.collect();
            if job.worker() == Worker::Codex {
                let mut initial = JobState::new(job.log_path.clone());
                initial.cwd = job.cwd.clone();
                self.replay = Some(bg.session(move |sessions| {
                    initial.load_codex(events, end, start, sessions);
                    initial
                }));
                if let Some(initial) = receive(&mut self.replay, bg.wait) {
                    *job = initial;
                }
            } else {
                job.load_initial_events(events, end, start);
            }
        } else {
            for event in events {
                job.apply_event(event, now);
            }
        }

        if job.worker() == Worker::Codex {
            // Resumes reuse the thread id. Replacing the receiver drops stale replies.
            if !initial && job.run_count != runs {
                self.lookup = job
                    .conversation_id
                    .clone()
                    .map(|id| bg.session(move |sessions| sessions.get(&id)?.model()));
            }
            if let Some(model) = receive(&mut self.lookup, bg.wait) {
                job.model = model;
            }
        } else if let Ok((err, lines)) = tail(&job.log_path.with_extension("err"), &mut self.stderr)
        {
            // Startup stderr may belong to an earlier run.
            let fresh = matches!((err.modified(), meta.modified()), (Ok(e), Ok(l)) if e >= l);
            if !initial || (job.run_count <= 1 && fresh) {
                for event in lines.lines().filter_map(parse_err_line) {
                    if !job.ended() && matches!(event, ErrEvent::NoOutputProduced(_)) {
                        job.last_activity_at = err.modified().ok().or(job.last_activity_at);
                    }
                    job.apply_err_event(event);
                }
            }
        }
        job.changed_files = job.cwd.as_deref().and_then(|cwd| bg.files(cwd));
    }
}

pub struct Watcher {
    dirs: Vec<PathBuf>,
    readers: HashMap<PathBuf, Reader>,
    pub jobs: Vec<JobState>,
    bg: Background,
}

impl Watcher {
    pub fn new(targets: Vec<PathBuf>, snapshot: bool) -> Self {
        let demo_sessions = match targets.as_slice() {
            [dir] if dir.ends_with("examples/demo") => {
                Some(dir.join("sessions")).filter(|p| p.is_dir())
            }
            _ => None,
        };
        let (dirs, files): (Vec<_>, Vec<_>) = targets.into_iter().partition(|p| p.is_dir());
        let jobs = files.into_iter().map(JobState::new).collect();
        Self {
            dirs,
            jobs,
            readers: HashMap::new(),
            bg: Background::start(snapshot, demo_sessions),
        }
    }

    pub fn poll(&mut self, now: SystemTime, selected: &mut usize) {
        for dir in &self.dirs {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if job_log(&path).is_some() && !self.readers.contains_key(&path) && path.is_file() {
                    self.jobs.push(JobState::new(path));
                }
            }
        }
        if self.jobs.len() != self.readers.len() {
            // Both workers may share a job name. Preserve selection by full path.
            let old = self.jobs.get(*selected).map(|j| j.log_path.clone());
            let first = self.readers.is_empty();
            self.jobs
                .sort_by(|a, b| (&a.name, &a.log_path).cmp(&(&b.name, &b.log_path)));
            self.jobs.dedup_by(|a, b| a.log_path == b.log_path);
            for (i, job) in self.jobs.iter().enumerate() {
                if !first && Some(&job.log_path) == old.as_ref() {
                    *selected = i;
                }
                self.readers
                    .entry(job.log_path.clone())
                    .or_insert_with(|| Reader::new(job));
            }
        }
        for job in &mut self.jobs {
            let reader = self.readers.get_mut(&job.log_path).unwrap();
            reader.poll(job, now, &mut self.bg);
        }
    }
}
