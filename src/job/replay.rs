use super::*;

fn step_time(event: &LogEvent) -> Duration {
    match event {
        LogEvent::Step(s) if s.outcome != StepOutcome::Running => s.duration.unwrap_or_default(),
        _ => Duration::ZERO,
    }
}

// The logs have durations but no wall clock. Anchor replay at mtime so idle
// time and stall detection survive reopening the board.
impl JobState {
    pub fn load_initial_events(
        &mut self,
        events: Vec<LogEvent>,
        mtime: SystemTime,
        created: Option<SystemTime>,
    ) {
        if events.is_empty() {
            return;
        }
        let mut previous = HashMap::new();
        let mut runs = Vec::new();
        for run in events.chunk_by(|_, next| !matches!(next, LogEvent::Init { .. })) {
            let sum: Duration = run.iter().map(step_time).sum();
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
        let total = runs.iter().map(|r| r.2).sum();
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
                offset = (offset + step_time(&event).mul_f64(scale)).min(duration);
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
}
