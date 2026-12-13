use crossterm::event::{self, Event, KeyEventKind};
use dolos::model::Expectations;
use dolos::ui::{self, ViewState};
use dolos::watch::Watcher;
use std::time::{Duration, Instant, SystemTime};
use std::{env, io, path::PathBuf};

const USAGE: &str = "Usage:
  dolos [options] <folder>          Watch *.agy.jsonl and *.codex.jsonl files
  dolos [options] <file>...         Watch specific job log files

Options:
  --snapshot                       Print one grid frame and exit
  --snapshot-detail <job>          Print one job's history and exit
  --size WxH                       Snapshot dimensions (default 160x45)
  --ansi                           Include terminal colours in snapshots
  --expect-effort <level>          Expected Codex effort (default max)
  --expect-tier <fast|normal>      Expected Codex service tier (default fast)";
const POLL: Duration = Duration::from_millis(500);

struct Args {
    targets: Vec<PathBuf>,
    snapshot: bool,
    ansi: bool,
    expected: Expectations,
    detail: Option<String>,
    size: (u16, u16),
}

fn parse_args() -> Result<Args, String> {
    let mut args = env::args().skip(1);
    let mut opts = Args {
        targets: vec![],
        snapshot: false,
        ansi: false,
        expected: Expectations::default(),
        detail: None,
        size: (160, 45),
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                eprintln!("{USAGE}");
                std::process::exit(0);
            }
            "--snapshot" => opts.snapshot = true,
            "--ansi" => opts.ansi = true,
            "--expect-effort" => {
                let level = args.next().filter(|s| !s.is_empty() && !s.starts_with('-'));
                opts.expected.effort = level
                    .ok_or("--expect-effort requires a level")?
                    .to_lowercase();
            }
            "--expect-tier" => {
                let tier = args.next().unwrap_or_default();
                opts.expected.fast = match tier.to_ascii_lowercase().as_str() {
                    "fast" | "priority" => true,
                    "normal" | "default" => false,
                    _ => return Err("--expect-tier requires fast or normal".into()),
                };
            }
            "--snapshot-detail" => {
                opts.snapshot = true;
                opts.detail = Some(args.next().ok_or("--snapshot-detail requires a job name")?);
            }
            "--size" => {
                let size = args.next().ok_or("--size requires WxH (e.g. 160x45)")?;
                let (w, h) = size
                    .split_once(['x', 'X'])
                    .ok_or_else(|| format!("invalid --size '{size}', expected WxH"))?;
                let parse = |n: &str, key: &str| {
                    n.parse()
                        .map_err(|_| format!("invalid {key} in --size '{size}'"))
                };
                let (w, h) = (parse(w, "width")?, parse(h, "height")?);
                if w < 20 || h < 6 {
                    return Err("size must be at least 20x6".into());
                }
                opts.size = (w, h);
            }
            s if s.starts_with('-') => return Err(format!("unknown option: {s}")),
            path => opts.targets.push(path.into()),
        }
    }
    if opts.ansi && !opts.snapshot {
        return Err("--ansi requires --snapshot or --snapshot-detail".into());
    }
    if opts.targets.is_empty() {
        return Err("missing <folder> or <file>... argument".into());
    }
    Ok(opts)
}

fn run(args: Args) -> io::Result<()> {
    let mut watcher = Watcher::new(args.targets, args.snapshot);
    let mut view = ViewState {
        expected: args.expected,
        ..ViewState::default()
    };
    let now = SystemTime::now();
    watcher.poll(now, &mut view.selected);
    if args.snapshot {
        if let Some(name) = args.detail {
            if let Some(index) = watcher.jobs.iter().position(|j| j.name == name) {
                view.selected = index;
                view.open_selected();
            } else {
                eprintln!("warning: job '{name}' not found; showing grid");
            }
        }
        let (w, h) = args.size;
        if args.ansi {
            crossterm::style::force_color_output(true);
        }
        print!(
            "{}",
            ui::render_to_string(&watcher.jobs, &view, now, w, h, args.ansi)
        );
        return Ok(());
    }
    let mut terminal = ratatui::try_init()?;
    let result = (|| {
        let mut last = Instant::now();
        loop {
            let frame =
                terminal.draw(|frame| ui::draw(frame, &watcher.jobs, &view, SystemTime::now()))?;
            if event::poll(POLL.saturating_sub(last.elapsed()))? {
                match event::read()? {
                    Event::Key(key)
                        if key.kind == KeyEventKind::Press
                            && view.key(key, &watcher.jobs, frame.area) =>
                    {
                        return Ok(());
                    }
                    _ => {}
                }
            }
            if last.elapsed() >= POLL {
                watcher.poll(SystemTime::now(), &mut view.selected);
                last = Instant::now();
            }
        }
    })();
    ratatui::try_restore()?;
    result
}

fn main() {
    let args = parse_args().unwrap_or_else(|err| {
        eprintln!("error: {err}\n{USAGE}");
        std::process::exit(2)
    });
    if let Err(err) = run(args) {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}
