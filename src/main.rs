mod diagnose;
mod explore;

use crossterm::event::{self, Event, KeyEventKind};
use dolos::model::Expectations;
use dolos::ui::{self, ViewState};
use dolos::watch::Watcher;
use ratatui::{TerminalOptions, Viewport, layout::Rect};
use std::time::{Duration, Instant, SystemTime};
use std::{
    env,
    io::{self, Write},
    path::{Path, PathBuf},
};

const USAGE: &str = "Usage:
  dolos [options] <folder>          Watch *.<worker>.jsonl logs: agy, codex, opencode, freehand, claude
  dolos [options] <file>...         Watch specific job log files
  dolos --explore <folder> <job.opencode.jsonl> \"question\"
                                   Ask OpenCode about tracked text in a Git folder.
  dolos --diagnose-preview <log>   Print the diagnosis prompt locally
  dolos --diagnose <folder> <log> <new.opencode.jsonl>
                                   Ask OpenCode to investigate the latest failure.
                                   Explore and diagnose send context to the model.
                                   DOLOS_OPENCODE_MODEL chooses another one.

Options:
  --snapshot                       Print one grid frame and exit
  --snapshot-stats                 Compare outcomes, duration, retries and cost
  --rates <file>                   Optional model rates in USD per million tokens
  --snapshot-files                 Compare file access across jobs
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
    overview: Option<ui::Overview>,
    rates: dolos::stats::Rates,
    size: (u16, u16),
}

enum Command {
    Watch(Args),
    Diagnose(PathBuf, Option<(PathBuf, PathBuf)>),
    Explore(PathBuf, PathBuf, String),
}

fn parse_args() -> Result<Command, String> {
    let mut args = env::args_os()
        .skip(1)
        .map(|a| a.into_string().map_err(|_| "invalid UTF-8 argument"))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter();
    match args.as_slice() {
        [mode, root, log, question] if mode == "--explore" => {
            return Ok(Command::Explore(root.into(), log.into(), question.clone()));
        }
        [mode, root, log, output] if mode == "--diagnose" => {
            return Ok(Command::Diagnose(
                log.into(),
                Some((root.into(), output.into())),
            ));
        }
        [mode, log] if mode == "--diagnose-preview" => {
            return Ok(Command::Diagnose(log.into(), None));
        }
        [mode, ..]
            if matches!(
                mode.as_str(),
                "--explore" | "--diagnose" | "--diagnose-preview"
            ) =>
        {
            return Err(format!("wrong number of arguments for {mode}"));
        }
        _ => {}
    }
    let mut opts = Args {
        targets: vec![],
        snapshot: false,
        ansi: false,
        expected: Expectations::default(),
        detail: None,
        overview: None,
        rates: Default::default(),
        size: (160, 45),
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                eprintln!("{USAGE}");
                std::process::exit(0);
            }
            "--snapshot" => opts.snapshot = true,
            "--snapshot-files" | "--snapshot-stats" => {
                if opts.overview.is_some() {
                    return Err("choose one snapshot view".into());
                }
                opts.snapshot = true;
                opts.overview = Some(if arg == "--snapshot-files" {
                    ui::Overview::Files
                } else {
                    ui::Overview::Stats
                });
            }
            "--rates" => {
                let path = args.next().ok_or("--rates needs a JSON file")?;
                opts.rates = dolos::stats::Rates::read(Path::new(&path))
                    .map_err(|e| format!("cannot load rates: {e}"))?;
            }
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
                if !ui::fits(w, h) {
                    return Err("size exceeds one million cells".into());
                }
                opts.size = (w, h);
            }
            s if s.starts_with('-') => return Err(format!("unknown option: {s}")),
            path => opts.targets.push(path.into()),
        }
    }
    if opts.detail.is_some() && opts.overview.is_some() {
        return Err("choose one snapshot view".into());
    }
    if opts.ansi && !opts.snapshot {
        return Err("--ansi requires --snapshot or --snapshot-detail".into());
    }
    if opts.targets.is_empty() {
        return Err("missing <folder> or <file>... argument".into());
    }
    Ok(Command::Watch(opts))
}

fn run(args: Args) -> io::Result<()> {
    let mut view = ViewState {
        expected: args.expected,
        overview: args.overview,
        rates: args.rates,
        ..ViewState::default()
    };
    let clock = Instant::now();
    let now = SystemTime::now();
    if args.snapshot {
        let mut watcher = Watcher::new(args.targets, true);
        watcher.poll(now, &mut view.selected)?;
        if let Some(name) = args.detail {
            let mut matches = watcher.jobs.iter().enumerate().filter(|(_, j)| {
                j.name == name
                    || j.log_path == Path::new(&name)
                    || j.log_path.file_name() == Some(name.as_ref())
            });
            let (i, _) = matches
                .next()
                .ok_or_else(|| io::Error::other(format!("job '{name}' not found")))?;
            if matches.next().is_some() {
                return Err(io::Error::other(format!(
                    "ambiguous job '{name}', specify its log path"
                )));
            }
            view.selected = i;
            view.open_selected();
        }
        let (w, h) = args.size;
        if args.ansi {
            crossterm::style::force_color_output(true);
        }
        let frame = ui::render_to_string(&watcher.jobs, &view, now, w, h, args.ansi);
        return io::stdout().lock().write_all(frame.as_bytes());
    }
    // A fixed viewport lets us validate resizes before ratatui allocates.
    let size = || {
        let (w, h) = crossterm::terminal::size()?;
        if !ui::fits(w, h) {
            return Err(io::Error::other("terminal too large"));
        }
        Ok(Rect::new(0, 0, w, h))
    };
    let mut live = dolos::live::Live::start(args.targets)?;
    let mut area = size()?;
    let mut terminal = ratatui::try_init_with_options(TerminalOptions {
        viewport: Viewport::Fixed(area),
    })?;
    let result = (|| {
        let mut last = Instant::now();
        let mut dirty = true;
        loop {
            dirty |= live.update(&mut view.selected)?;
            if dirty || last.elapsed() >= POLL {
                let current = size()?;
                if current != area {
                    terminal.resize(current)?;
                    area = current;
                }
                terminal.draw(|frame| {
                    if live.loading {
                        frame.render_widget("  Reading job logs…  q: quit", frame.area());
                    } else {
                        ui::draw(frame, &live.jobs, &view, now + clock.elapsed());
                    }
                })?;
                dirty = false;
                last = Instant::now();
            }
            if event::poll(Duration::from_millis(50))? {
                dirty = true;
                if let Event::Key(key) = event::read()? {
                    if key.kind == KeyEventKind::Press && view.key(key, &live.jobs, area) {
                        return Ok(());
                    }
                }
            }
        }
    })();
    ratatui::try_restore()?;
    result
}

fn main() {
    let args = parse_args().unwrap_or_else(|err| {
        eprintln!("error: {}\n{USAGE}", dolos::log::clean(&err));
        std::process::exit(2)
    });
    let result = match args {
        Command::Watch(opts) => run(opts),
        Command::Diagnose(log, target) => diagnose::prompt(&log).and_then(|prompt| match target {
            Some((root, output)) => explore::run(&root, &output, &prompt),
            None => writeln!(io::stdout().lock(), "{prompt}"),
        }),
        Command::Explore(root, log, question) => explore::run(&root, &log, &question),
    };
    if let Err(err) = result {
        if err.kind() == io::ErrorKind::BrokenPipe {
            return;
        }
        eprintln!("error: {}", dolos::log::clean(&err.to_string()));
        std::process::exit(1);
    }
}
