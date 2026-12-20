use super::*;
use crate::session::{Sessions, Turn};

fn step_time(event: &LogEvent) -> Duration {
    match event {
        LogEvent::Step(s) if s.outcome != StepOutcome::Running => s.duration.unwrap_or_default(),
        _ => Duration::ZERO,
    }
}

impl JobState {
    pub fn load_initial_events(
        &mut self,
        events: Vec<LogEvent>,
        mtime: SystemTime,
        created: Option<SystemTime>,
    ) {
        if self.worker() == Worker::Codex {
            return self.load_codex(events, mtime, created, mtime, &mut Sessions::default());
        }
        if self.worker() == Worker::OpenCode {
            for event in events {
                self.apply_event(event, mtime);
            }
            return;
        }
        // Agy has durations but no wall clock. Anchor replay at mtime so idle
        // time and stall detection survive reopening the board.
        if events.is_empty() {
            return;
        }
        let mut previous = HashMap::new();
        let mut runs = Vec::new();
        for run in events.chunk_by(|_, next| !matches!(next, LogEvent::Init { .. })) {
            let sum: Duration = run
                .iter()
                .map(step_time)
                .fold(Duration::ZERO, Duration::saturating_add);
            let mut duration = sum;
            let mut id = None;
            for event in run {
                match event {
                    LogEvent::Init { id: key, .. } => id = key.as_ref(),
                    LogEvent::Result(report) => {
                        id = report.id.as_ref().or(id);
                        if let Some(total) = report.duration {
                            let prior = id
                                .and_then(|key| previous.insert(key, total))
                                .unwrap_or_default();
                            duration = run_duration(total, prior);
                        }
                    }
                    _ => {}
                }
            }
            let unfinished = !matches!(run.last(), Some(LogEvent::Result(_)));
            if let Some(start) = created.filter(|_| run.len() == events.len() && unfinished) {
                duration = duration.max(mtime.duration_since(start).unwrap_or_default());
            }
            runs.push((run.len(), sum, duration));
        }
        let total = runs
            .iter()
            .map(|r| r.2)
            .fold(Duration::ZERO, Duration::saturating_add);
        let mut start = mtime.checked_sub(total).unwrap_or(mtime);
        let mut events = events.into_iter().peekable();
        for (len, sum, duration) in runs {
            let scale = if sum.is_zero() || duration.is_zero() {
                1.0
            } else {
                duration.div_duration_f64(sum)
            };
            let end = start.checked_add(duration).unwrap_or(mtime);
            let mut offset = Duration::ZERO;
            for _ in 0..len {
                let event = events.next().unwrap();
                let scaled = Duration::try_from_secs_f64(step_time(&event).as_secs_f64() * scale)
                    .unwrap_or(duration);
                offset = offset.saturating_add(scaled).min(duration);
                let now = if events.peek().is_none() {
                    mtime
                } else if matches!(event, LogEvent::Result(_)) {
                    end
                } else {
                    start.checked_add(offset).unwrap_or(end).min(mtime)
                };
                self.apply_event(event, now);
            }
            start = end;
        }
    }

    pub(crate) fn load_codex(
        &mut self,
        mut events: Vec<LogEvent>,
        mtime: SystemTime,
        created: Option<SystemTime>,
        now: SystemTime,
        sessions: &mut Sessions,
    ) {
        // Count backwards because the log may start partway through a thread.
        // Resumed turns can reuse exec item IDs.
        let mut seen = HashMap::new();
        let mut runs = Vec::new();
        let mut model = None;
        let mut last = None;
        for run in events
            .chunk_by_mut(|_, e| !matches!(e, LogEvent::Init { .. }))
            .rev()
        {
            let mut times = vec![None; run.len()];
            let mut run_model = None;
            let session = match &run[0] {
                LogEvent::Init { id: Some(id), .. } => sessions.get(id).map(|s| (id, s)),
                _ => None,
            };
            if let Some((id, session)) = session {
                let n = seen.entry(id.clone()).or_insert(0);
                let turn = session.turns.iter().rev().nth(*n);
                *n += 1;
                if runs.is_empty() {
                    model = session.model();
                    last = turn.and_then(|t| t.last);
                }
                if let Some(turn) = turn {
                    turn.time_events(run, &mut times);
                    run_model = turn.model.clone();
                }
            }
            runs.push((times, run_model));
        }

        let shift = |at: SystemTime| match sessions.demo_end {
            Some(end) => mtime.checked_sub(end.duration_since(at).ok()?),
            None => Some(at.min(now)),
        };
        let run_count = runs.len();
        let mut events = events.into_iter();
        for (times, run_model) in runs.into_iter().rev() {
            for (i, at) in times.into_iter().enumerate() {
                let event = events.next().unwrap();
                let at = at.and_then(shift).or(match event {
                    LogEvent::Init { .. } if self.run_count == 0 => created,
                    LogEvent::Result(_) if self.run_count == run_count => Some(mtime),
                    _ => None,
                });
                self.apply_at(event, at);
                if i == 0 {
                    self.model = run_model.clone();
                }
            }
        }
        self.model = model;
        self.last_activity_at = last.and_then(shift).or(Some(mtime));
    }
}

impl Turn {
    fn time_events(&self, run: &mut [LogEvent], times: &mut [Option<SystemTime>]) {
        times[0] = self.start;
        if matches!(run.last(), Some(LogEvent::Result(_))) {
            times[run.len() - 1] = self.last;
        }
        let mut items = self.items.iter();
        let mut open = HashMap::new();
        let mut preceding = self.start;
        for (i, event) in run.iter_mut().enumerate() {
            let LogEvent::Step(step) = event else {
                continue;
            };
            let Some(kind) = &step.completed_item else {
                // An open command has only a lower bound on its start. Use the
                // last session record, or the preceding matched completion if
                // the agent kept working while the command ran in background.
                let bound = if step.outcome != StepOutcome::Running {
                    None
                } else if items.len() == 0 {
                    self.last
                } else {
                    preceding
                };
                open.entry(step.index).or_insert((i, bound));
                continue;
            };
            // IDs differ between logs. Pair in completion order, then fill in
            // the start by exec index, even if several commands overlapped.
            let Some(item) = items.next() else { return };
            if !kind.replace('_', "").eq_ignore_ascii_case(&item.kind) {
                return;
            }
            if let Some((start, _)) = open.remove(&step.index) {
                times[start] = item.start;
            }
            times[i] = item.end;
            preceding = item.end;
            step.duration = item.end.and_then(|t| t.duration_since(item.start?).ok());
        }
        if items.len() == 0 {
            for (i, bound) in open.into_values() {
                times[i] = bound;
            }
        }
    }
}
