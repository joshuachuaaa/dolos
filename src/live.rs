// Only the interactive board uses this worker. One-shot snapshots still
// synchronously finish their own poll before printing.
use crate::{job::JobState, watch::Watcher};
use std::{
    io,
    path::PathBuf,
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread,
    time::{Duration, Instant, SystemTime},
};

pub struct Live {
    frames: Receiver<io::Result<Vec<JobState>>>,
    _stop: SyncSender<()>,
    pub jobs: Vec<JobState>,
    pub loading: bool,
}

impl Live {
    pub fn start(targets: Vec<PathBuf>) -> io::Result<Self> {
        let (send, frames) = mpsc::sync_channel(1);
        let (stop, cancelled) = mpsc::sync_channel(0);
        thread::Builder::new()
            .name("dolos-reader".into())
            .spawn(move || {
                let mut watcher = Watcher::new(targets, false);
                let now = SystemTime::now();
                let start = Instant::now();
                loop {
                    if let Err(e) = watcher.poll(now + start.elapsed(), &mut 0) {
                        let _ = send.send(Err(e));
                        break;
                    }
                    let jobs = watcher.jobs.iter().map(JobState::display_copy).collect();
                    if send.send(Ok(jobs)).is_err()
                        || !matches!(
                            cancelled.recv_timeout(Duration::from_millis(500)),
                            Err(mpsc::RecvTimeoutError::Timeout)
                        )
                    {
                        break;
                    }
                }
            })?;
        Ok(Self {
            frames,
            _stop: stop,
            jobs: Vec::new(),
            loading: true,
        })
    }

    pub fn update(&mut self, selected: &mut usize) -> io::Result<bool> {
        let mut jobs = match self.frames.try_recv() {
            Ok(frame) => frame?,
            Err(TryRecvError::Empty) => return Ok(false),
            Err(TryRecvError::Disconnected) => return Err(io::Error::other("log reader stopped")),
        };
        self.loading = false;
        if let Some(old) = self.jobs.get_mut(*selected) {
            if let Some(i) = jobs.iter().position(|j| j.log_path == old.log_path) {
                let new = &mut jobs[i];
                // Preserve wrapped lines only while the underlying records agree.
                let mut layout = old.layout.take();
                layout.truncate(new.history.shared_prefix(&old.history));
                new.layout.replace(layout);
                *selected = i;
            } else {
                *selected = 0;
            }
        }
        self.jobs = jobs;
        Ok(true)
    }
}
