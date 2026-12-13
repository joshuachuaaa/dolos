use dolos::{job::JobState, log::Parser};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

pub fn replay(fixture: &str, lines: usize) -> JobState {
    let (_, worker) = fixture.rsplit_once('.').unwrap();
    let path = PathBuf::from(format!("tests/fixtures/{worker}/{fixture}.jsonl"));
    let content = fs::read_to_string(&path).unwrap();
    let mut job = JobState::new(path);
    let mut parser = Parser::new(job.worker());
    for (i, line) in content.lines().take(lines).enumerate() {
        if let Some(event) = parser.parse(line, None) {
            job.apply_event(event, UNIX_EPOCH + Duration::from_secs(i as u64 * 5));
        }
    }
    job
}

pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(test: &str) -> Self {
        let path = PathBuf::from(format!("scratch/{test}-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
