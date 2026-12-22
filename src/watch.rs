use crate::background::{Background, Request};
use crate::job::JobState;
use crate::log::{ErrEvent, LogEvent, Parser, Worker, job_log, parse_err_line};
use crate::model::Model;
use crate::tail::{Tail, regular};
use std::collections::{HashMap, HashSet};
use std::fs::{self, Metadata};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

struct Reader {
    log: Tail,
    first: bool,
    stderr: Tail,
    diagnostic: Option<String>,
    native_cwd: Option<String>,
    parser: Parser,
    replay: Option<Request<JobState>>,
    lookup: Option<Request<Option<Model>>>,
    next_check: Option<SystemTime>,
    backoff: u64,
}

fn sidecar<T>(
    path: &Path,
    read: impl FnOnce(std::fs::File, Metadata) -> io::Result<T>,
    warning: &mut Option<String>,
) -> Option<T> {
    match regular(path).and_then(|(file, meta)| read(file, meta)) {
        Ok(val) => Some(val),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => {
            *warning = Some(format!(".{}: {e}", path.extension()?.to_str()?));
            None
        }
    }
}

impl Reader {
    fn new(job: &JobState) -> Self {
        Self {
            log: Tail::default(),
            first: true,
            stderr: Tail::default(),
            diagnostic: None,
            native_cwd: None,
            parser: Parser::new(job.worker()),
            replay: None,
            lookup: None,
            next_check: None,
            backoff: 1,
        }
    }

    fn poll(&mut self, job: &mut JobState, now: SystemTime, bg: &mut Background) -> io::Result<()> {
        let (file, meta) = regular(&job.log_path)?;
        job.unavailable = None;
        job.log_created = meta.created().ok();
        if self.log.reset_needed(&file, &meta)? {
            *job = JobState::new(job.log_path.clone());
            *self = Self::new(job);
        }
        // Verify the log before accepting an asynchronous reply for its old contents.
        if let Some(initial) = bg.receive(&mut self.replay)? {
            *job = initial;
        } else if self.replay.is_some() {
            return Ok(());
        }
        let mut warning = None;
        let cwd_file = job.log_path.with_extension("").with_extension("cwd");
        let cwd = sidecar(
            &cwd_file,
            |file, meta| {
                if meta.len() > 65536 {
                    return Err(io::Error::other("path too long"));
                }
                let mut text = String::new();
                file.take(65536).read_to_string(&mut text)?;
                Ok(text)
            },
            &mut warning,
        );
        let cwd = cwd.as_deref().map(str::trim).filter(|s| !s.is_empty());
        job.cwd = cwd.map(Into::into).or_else(|| self.native_cwd.clone());

        let runs = job.run_count;
        let worker = job.worker();
        let codex = worker == Worker::Codex;
        let initial = self.first;
        // Some logs supply wall times. Apply even the first batch as it is
        // read, without buffering an entire log to reconstruct its timeline.
        let replay = initial && !worker.timed();
        let fallback = if initial {
            meta.modified().unwrap_or(now).min(now)
        } else {
            now
        };
        let mut events = Vec::new();
        self.log.read(file, &meta, bg.wait, |line| {
            let Some(mut event) = self.parser.parse(line, if codex { cwd } else { None }) else {
                return;
            };
            if let LogEvent::Init { cwd: path, .. } = &mut event {
                if !codex {
                    self.native_cwd = path.clone();
                }
                *path = cwd.map(Into::into).or_else(|| self.native_cwd.clone());
            }
            if replay {
                events.push(event);
            } else {
                job.apply_event(event, fallback);
            }
        })?;
        self.first = !codex && meta.len() == 0;
        if !events.is_empty() {
            self.replay(job, events, &meta, now, bg)?;
        }
        if self.log.warning().is_some() && job.last_activity_at.is_none() {
            job.last_activity_at = Some(meta.modified().unwrap_or(now).min(now));
        }

        if codex && self.replay.is_none() {
            self.refresh_model(job, !initial && job.run_count != runs, now, bg)?;
        }
        // Only agy and Codex report trouble on stderr alone.
        if worker.timed() {
            job.warning = warning.or_else(|| self.log.warning().map(Into::into));
            return Ok(());
        }
        let path = job.log_path.with_extension("err");
        let err = sidecar(
            &path,
            |file, err| {
                if codex || job.ended() {
                    return Ok(());
                }
                if self.stderr.reset_needed(&file, &err)? {
                    self.stderr = Tail::default();
                    self.diagnostic = None;
                }
                let mut last = None;
                self.stderr.read(file, &err, false, |line| {
                    if let Some(event) = parse_err_line(line) {
                        last = Some(event);
                    }
                })?;
                if let Some(event) = last {
                    self.diagnostic = None;
                    if matches!((err.modified(), meta.modified()), (Ok(e), Ok(l)) if e >= l) {
                        if matches!(event, ErrEvent::NoOutputProduced(_)) {
                            job.last_activity_at = Some(err.modified().unwrap_or(now).min(now));
                        }
                        job.apply_err_event(event);
                    } else if let ErrEvent::NoOutputProduced(reason) = event {
                        self.diagnostic = Some(format!("earlier stderr: {reason}"));
                    }
                }
                Ok(())
            },
            &mut warning,
        );
        if err.is_none() || job.ended() {
            self.diagnostic = None;
        }
        job.warning = warning.or_else(|| self.log.warning().map(Into::into));
        if !job.ended() && job.warning.is_none() {
            job.warning = self.diagnostic.clone();
        }
        Ok(())
    }

    fn replay(
        &mut self,
        job: &mut JobState,
        events: Vec<LogEvent>,
        meta: &Metadata,
        now: SystemTime,
        bg: &mut Background,
    ) -> io::Result<()> {
        let codex = job.worker() == Worker::Codex;
        let (end, start) = if bg.demo {
            // Stage the two completed demo runs at different ages.
            let age = if matches!(events.last(), Some(LogEvent::Result(_))) {
                if codex { 95 } else { 252 }
            } else {
                0
            };
            (
                now.checked_sub(Duration::from_secs(age)).unwrap_or(now),
                None,
            )
        } else {
            (
                meta.modified().unwrap_or(now).min(now),
                meta.created().ok().map(|t| t.min(now)),
            )
        };
        if codex
            && events
                .iter()
                .any(|e| matches!(e, LogEvent::Init { id: Some(_), .. }))
        {
            let mut initial = JobState::new(job.log_path.clone());
            initial.cwd = job.cwd.clone();
            initial.log_created = job.log_created;
            self.replay = Some(bg.session(move |sessions| {
                initial.load_codex(events, end, start, now, sessions);
                initial
            }));
            if let Some(initial) = bg.receive(&mut self.replay)? {
                *job = initial;
            }
        } else {
            job.load_initial_events(events, end, start);
        }
        Ok(())
    }

    fn refresh_model(
        &mut self,
        job: &mut JobState,
        resumed: bool,
        now: SystemTime,
        bg: &mut Background,
    ) -> io::Result<()> {
        if resumed {
            self.lookup = None;
            self.backoff = 1;
            self.next_check = Some(now);
        }
        if self.lookup.is_none() && self.next_check.is_some_and(|t| now >= t) {
            self.lookup = job
                .conversation_id
                .clone()
                .map(|id| bg.session(move |sessions| sessions.get(&id)?.model()));
        }
        if let Some(model) = bg.receive(&mut self.lookup)? {
            job.model = model;
            self.backoff = if job.model.is_some() {
                1
            } else {
                (2 * self.backoff).min(30)
            };
            self.next_check = None;
        }
        if self.next_check.is_none() {
            self.next_check = now.checked_add(Duration::from_secs(self.backoff));
        }
        Ok(())
    }
}

pub struct Watcher {
    dirs: Vec<PathBuf>,
    files: Vec<PathBuf>,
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
        let (dirs, files) = targets.into_iter().partition(|p| p.is_dir());
        Self {
            dirs,
            files,
            jobs: Vec::new(),
            readers: HashMap::new(),
            bg: Background::start(snapshot, demo_sessions),
        }
    }

    pub fn poll(&mut self, now: SystemTime, selected: &mut usize) -> io::Result<()> {
        let mut paths: HashSet<_> = self.files.iter().cloned().collect();
        for dir in &self.dirs {
            for entry in fs::read_dir(dir)? {
                let path = entry?.path();
                if job_log(&path).is_some() {
                    paths.insert(path);
                }
            }
        }
        let old = self.jobs.get(*selected).map(|j| j.log_path.clone());
        self.readers.retain(|path, _| paths.contains(path));
        self.jobs.retain(|job| paths.remove(&job.log_path));
        if !paths.is_empty() {
            for path in paths {
                self.readers.remove(&path);
                self.jobs.push(JobState::new(path));
            }
            self.jobs
                .sort_by(|a, b| (&a.name, &a.log_path).cmp(&(&b.name, &b.log_path)));
        }
        if let Some(path) = old {
            *selected = self
                .jobs
                .iter()
                .position(|j| j.log_path == path)
                .unwrap_or(0);
        }
        for job in &mut self.jobs {
            let reader = self
                .readers
                .entry(job.log_path.clone())
                .or_insert_with(|| Reader::new(job));
            if let Err(error) = reader.poll(job, now, &mut self.bg) {
                *job = JobState::new(job.log_path.clone());
                *reader = Reader::new(job);
                job.unavailable = Some(error.to_string());
            }
        }
        // Finish all session requests before spending the snapshot budget on Git.
        for job in &mut self.jobs {
            let seen = job
                .cwd
                .as_deref()
                .filter(|_| !job.ended() && self.readers[&job.log_path].replay.is_none())
                .and_then(|cwd| self.bg.files(cwd));
            job.changed_files = seen.as_ref().map(|c| c.count);
            job.git = seen.map(|c| c.files);
        }
        crate::files::refresh(&mut self.jobs);
        self.bg.finish_poll();
        Ok(())
    }
}
