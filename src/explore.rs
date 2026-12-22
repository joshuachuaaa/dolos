mod snapshot;

use dolos::log::{Worker, clean, job_log};
use rustix::process::{Pid, Signal, kill_process_group};
use serde_json::{Value, json};
use signal_hook::{
    consts::{SIGINT, SIGTERM},
    flag,
};
use std::{
    env,
    fs::{File, Permissions},
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        process::CommandExt,
    },
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MODEL: &str = "lithosai/deepseek-ai/DeepSeek-V4.1-Flash-fast#max";
const AGENT: &str = include_str!("explore/agent.json");

fn now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

pub fn run(folder: &Path, log: &Path, question: &str) -> io::Result<()> {
    if !matches!(job_log(log), Some((name, Worker::OpenCode)) if !name.is_empty()) {
        return Err(io::Error::other("use a new <job>.opencode.jsonl log"));
    }
    if question.trim().is_empty() {
        return Err(io::Error::other("provide a question to explore"));
    }
    let root = folder.canonicalize()?;
    let chosen = env::var("DOLOS_OPENCODE_MODEL").ok();
    let model = chosen
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| MODEL.into());
    let cancelled = Arc::new(AtomicBool::new(false));
    for signal in [SIGINT, SIGTERM] {
        flag::register(signal, Arc::clone(&cancelled))?;
    }
    let temp = tempfile::Builder::new()
        .prefix("dolos-")
        .permissions(Permissions::from_mode(0o700))
        .tempdir()?;
    let count = snapshot::copy(&root, temp.path())?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(io::Error::other("exploration cancelled"));
    }
    let mut log = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(log)?;
    let start = json!({"type":"step_start", "timestamp":now(), "model":model, "cwd":root});
    writeln!(log, "{start}")?;
    eprintln!("Exploring {count} tracked files with {}", clean(&model));
    match ask(&mut log, temp.path(), &model, question, &cancelled) {
        Ok(response) => writeln!(io::stdout().lock(), "{}", clean(&response)),
        Err(error) => {
            let failure =
                json!({"type":"error","timestamp":now(),"error":{"message":error.to_string()}});
            writeln!(log, "{failure}")?;
            if model == MODEL {
                eprintln!(
                    "This used the default model. For another, see `opencode models` and set DOLOS_OPENCODE_MODEL=<provider/model>."
                );
            }
            Err(error)
        }
    }
}

fn ask(
    log: &mut File,
    dir: &Path,
    model: &str,
    question: &str,
    cancelled: &AtomicBool,
) -> io::Result<String> {
    let mut child = Command::new("opencode")
        .args([
            "run",
            "--standalone",
            "--archived",
            "--format",
            "json",
            "--agent",
            "dolos-explore",
            "--model",
            model,
        ])
        .env("OPENCODE_CONFIG_CONTENT", AGENT)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|e| io::Error::other(format!("cannot start opencode: {e}")))?;
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let writer = &mut *log;
    let (answer, finish, status) = thread::scope(|scope| {
        // Read on a separate thread so a silent provider cannot block cancellation.
        let reader = scope.spawn(move || {
            writeln!(input, "{question}")?;
            drop(input);
            capture(writer, BufReader::new(output), dir)
        });
        let result = wait_for(&mut child, reader, cancelled);
        if result.is_err() {
            if let Some(group) = Pid::from_raw(child.id() as i32) {
                let _ = kill_process_group(group, Signal::Kill);
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        result
    })?;
    if !status.success() {
        return Err(io::Error::other(format!("OpenCode exited with {status}")));
    }
    // Publish success only once the process has also exited cleanly.
    writeln!(log, "{finish}")?;
    Ok(answer)
}

fn wait_for(
    child: &mut Child,
    reader: thread::ScopedJoinHandle<'_, io::Result<(String, Value)>>,
    cancelled: &AtomicBool,
) -> io::Result<(String, Value, ExitStatus)> {
    let start = Instant::now();
    let tick = || {
        if cancelled.load(Ordering::Relaxed) {
            return Err(io::Error::other("exploration cancelled"));
        }
        if start.elapsed() >= Duration::from_secs(300) {
            return Err(io::Error::other("OpenCode timed out after five minutes"));
        }
        thread::sleep(Duration::from_millis(25));
        Ok(())
    };
    while !reader.is_finished() {
        tick()?;
    }
    let (answer, finish) = reader
        .join()
        .map_err(|_| io::Error::other("OpenCode reader failed"))??;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok((answer, finish, status));
        }
        tick()?;
    }
}

fn capture(log: &mut File, mut reader: impl BufRead, dir: &Path) -> io::Result<(String, Value)> {
    const MAX: u64 = 16 * 1024 * 1024;
    let mut answer = String::new();
    let mut finish = None;
    let mut line = Vec::new();
    loop {
        line.clear();
        let len = (&mut reader).take(MAX + 1).read_until(b'\n', &mut line)?;
        if len == 0 {
            break;
        }
        if len > MAX as usize {
            return Err(io::Error::other("OpenCode record exceeds 16 MiB"));
        }
        let event: Value = serde_json::from_slice(&line)?;
        let part = &event["part"];
        let mut record = json!({
            "type": event["type"],
            "timestamp": event["timestamp"],
            "sessionID": event["sessionID"]
        });
        match event["type"].as_str() {
            Some("tool_use") => {
                let state = &part["state"];
                let mut name = part["tool"].as_str().unwrap_or("tool");
                if name == "read"
                    && state["output"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("Read directory "))
                {
                    name = "list";
                }
                // Whitelist the identifying arguments. Both output and metadata
                // can contain complete copies of the files OpenCode read.
                let input = &state["input"];
                // Map absolute snapshot operands back to the user's source folder.
                let path = input["path"]
                    .as_str()
                    .or_else(|| input["filePath"].as_str())
                    .map(|s| {
                        let path = Path::new(s);
                        path.strip_prefix(dir).unwrap_or(path)
                    });
                record["part"] = json!({
                    "id": part["id"],
                    "tool": name,
                    "state": {
                        "status": state["status"],
                        "time": state["time"],
                        "input": {"path":path, "pattern":input["pattern"]}
                    }
                });
            }
            Some("text") => {
                answer = part["text"].as_str().unwrap_or_default().to_owned();
                record["part"] = json!({"text":answer});
            }
            Some("step_finish") => {
                record["part"] =
                    json!({"reason":part["reason"],"tokens":part["tokens"],"cost":part["cost"]});
                match part["reason"].as_str() {
                    Some("tool-calls") => answer.clear(),
                    Some("stop") => {
                        finish = Some(record);
                        continue;
                    }
                    _ => {
                        return Err(io::Error::other(format!(
                            "OpenCode stopped ({})",
                            part["reason"]
                        )));
                    }
                }
            }
            Some("error") => {
                let error = &event["error"];
                let message = error["message"]
                    .as_str()
                    .or_else(|| error["data"]["message"].as_str())
                    .unwrap_or("OpenCode failed");
                return Err(io::Error::other(clean(message)));
            }
            _ => continue,
        }
        writeln!(log, "{record}")?;
    }
    match finish {
        Some(end) if !answer.trim().is_empty() => Ok((answer, end)),
        _ => Err(io::Error::other(
            "OpenCode exited without a complete answer",
        )),
    }
}
