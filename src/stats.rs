use crate::job::JobState;
use serde_json::Value;
use std::{collections::BTreeMap, io, path::Path, time::Duration};

/// Reported USD always takes precedence over optional per-million token rates.
#[derive(Clone, Copy, Default)]
pub struct Charge {
    pub usd: Option<f64>,
    pub input: Option<u64>,
    pub output: Option<u64>,
}

impl Charge {
    pub(crate) fn reported(record: &Value) -> Self {
        let usage = &record["usage"];
        let usd = [
            &record["cost_usd"],
            &record["total_cost_usd"],
            &usage["cost_usd"],
        ]
        .into_iter()
        .find_map(Value::as_f64)
        .filter(|n| *n >= 0.);
        Self {
            usd,
            input: usage["input_tokens"].as_u64(),
            output: usage["output_tokens"].as_u64().map(|out| {
                out.saturating_add(
                    usage["thinking_tokens"]
                        .as_u64()
                        .or_else(|| usage["reasoning_output_tokens"].as_u64())
                        .unwrap_or_default(),
                )
            }),
        }
    }

    // agy and Codex log cumulative usage when a conversation resumes.
    pub(crate) fn delta(self, previous: &mut Self) -> Self {
        // An omitted counter on a failed turn does not reset the baseline.
        let prior = *previous;
        previous.usd = self.usd.or(prior.usd);
        previous.input = self.input.or(prior.input);
        previous.output = self.output.or(prior.output);
        let diff = |n: Option<u64>, prior: Option<u64>| {
            n.map(|n| n.checked_sub(prior.unwrap_or_default()).unwrap_or(n))
        };
        Self {
            usd: self.usd.map(|usd| {
                let last = prior.usd.unwrap_or_default();
                if usd >= last { usd - last } else { usd }
            }),
            input: diff(self.input, prior.input),
            output: diff(self.output, prior.output),
        }
    }
}

#[derive(Default)]
pub struct Rates(BTreeMap<String, (f64, f64)>);

impl Rates {
    pub fn read(path: &Path) -> io::Result<Self> {
        let prices: Value = serde_json::from_slice(&std::fs::read(path)?)?;
        let mut rates = Self::default();
        for (model, rate) in prices
            .as_object()
            .ok_or_else(|| io::Error::other("rates must be a JSON object"))?
        {
            let value = |key: &str| {
                rate[key]
                    .as_f64()
                    .filter(|n| *n >= 0.)
                    .ok_or_else(|| io::Error::other(format!("invalid {key} rate for {model}")))
            };
            rates
                .0
                .insert(model.clone(), (value("input")?, value("output")?));
        }
        Ok(rates)
    }
}

#[derive(Default, Clone)]
pub struct Metrics {
    pub runs: u64,
    pub completed: u64,
    pub stopped: u64,
    pub commands: u64,
    pub retries: u64,
    elapsed: Duration,
    timed: u32,
    reported: Option<f64>,
    unpriced: Option<(u64, u64)>,
    missing: bool,
}

impl Metrics {
    pub fn mean(&self) -> Option<Duration> {
        self.elapsed.checked_div(self.timed)
    }

    pub fn cost(&self, model: &str, rates: &Rates) -> String {
        let mut amount = self.reported;
        let mut estimated = false;
        let mut partial = self.missing;
        if let Some((input, output)) = self.unpriced {
            if let Some((i, o)) = rates.0.get(model) {
                amount = Some(
                    amount.unwrap_or_default()
                        + (input as f64 * i + output as f64 * o) / 1_000_000.,
                );
                estimated = true;
            } else {
                partial = true;
            }
        }
        let Some(usd) = amount.filter(|n| n.is_finite()) else {
            return "—".into();
        };
        let estimate = if estimated { "~" } else { "" };
        let suffix = if partial { "*" } else { "" };
        format!("{estimate}${usd:.4}{suffix}")
    }

    pub(crate) fn charge(&mut self, bill: Charge) {
        if let Some(usd) = bill.usd {
            *self.reported.get_or_insert(0.) += usd;
        } else if let (Some(input), Some(output)) = (bill.input, bill.output) {
            let sums = self.unpriced.get_or_insert((0, 0));
            sums.0 = sums.0.saturating_add(input);
            sums.1 = sums.1.saturating_add(output);
        } else {
            self.missing = true;
        }
    }

    fn add(&mut self, other: &Self) {
        self.runs += other.runs;
        self.completed += other.completed;
        self.stopped += other.stopped;
        self.commands += other.commands;
        self.retries += other.retries;
        self.elapsed = self.elapsed.saturating_add(other.elapsed);
        self.timed += other.timed;
        self.missing |= other.missing || (other.reported.is_none() && other.unpriced.is_none());
        if let Some(usd) = other.reported {
            *self.reported.get_or_insert(0.) += usd;
        }
        if let Some((input, output)) = other.unpriced {
            self.charge(Charge {
                usd: None,
                input: Some(input),
                output: Some(output),
            });
        }
    }
}

#[derive(Default, Clone)]
pub(crate) struct Performance {
    past: BTreeMap<String, Metrics>,
    pub current: Metrics,
    pub route: Option<String>,
}

impl JobState {
    fn measure(&self, superseded: bool) -> (String, Metrics) {
        let model = self
            .performance
            .route
            .clone()
            .or_else(|| self.model.as_ref().map(|m| m.full_name()))
            .unwrap_or_else(|| "unknown".into());
        let mut metrics = self.performance.current.clone();
        metrics.runs = 1;
        if self.stop_reason().is_some() || (superseded && !self.ended()) {
            metrics.stopped = 1;
        } else if self.ended() {
            metrics.completed = 1;
            if let Some(elapsed) = self.completed_duration() {
                metrics.timed = 1;
                metrics.elapsed = elapsed;
            }
        }
        (model, metrics)
    }

    pub(crate) fn archive_run(&mut self) {
        if self.run_count != 0 {
            let (model, metrics) = self.measure(true);
            self.performance
                .past
                .entry(model)
                .or_default()
                .add(&metrics);
        }
        self.performance.current = Metrics::default();
    }
}

pub fn by_model(jobs: &[JobState]) -> BTreeMap<(&'static str, String), Metrics> {
    let mut groups = BTreeMap::new();
    for job in jobs.iter().filter(|job| job.run_count > 0) {
        let worker = job.worker().label();
        let (model, current) = job.measure(false);
        groups
            .entry((worker, model))
            .or_insert_with(Metrics::default)
            .add(&current);
        for (model, past) in &job.performance.past {
            groups.entry((worker, model.clone())).or_default().add(past);
        }
    }
    groups
}
