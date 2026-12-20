use std::path::Path;

pub fn words(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn folder_name(path: &str) -> String {
    let path = path.trim_end_matches('/');
    crate::log::clean(
        Path::new(path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(path),
    )
}

pub fn shorten_path(path: &str, cwd: Option<&str>) -> String {
    let root = cwd.unwrap_or_default().trim_end_matches('/');
    if let Some(rest) = path.strip_prefix(root).filter(|_| !root.is_empty()) {
        if rest.is_empty() {
            return folder_name(root);
        }
        if let Some(rel) = rest.strip_prefix('/') {
            return rel.into();
        }
    }
    if path.starts_with('/') {
        let parts: Vec<_> = path.split('/').filter(|s| !s.is_empty()).collect();
        if parts.len() > 3 {
            return format!(".../{}", parts[parts.len() - 2..].join("/"));
        }
    }
    path.into()
}

enum Separator {
    Statement,
    And,
    Space,
}

// Keep shell quoting intact: these tokens are for display, never execution.
fn split(input: &str, separator: Separator) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quote = None;
    let mut chars = input.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let len = match c {
            '\\' if quote != Some('\'') => {
                chars.next();
                continue;
            }
            c if quote == Some(c) => {
                quote = None;
                continue;
            }
            _ if quote.is_some() => continue,
            '\'' | '"' => {
                quote = Some(c);
                continue;
            }
            ';' | '\n' if matches!(separator, Separator::Statement) => 1,
            '&' if matches!(separator, Separator::And)
                && chars.next_if(|&(_, ch)| ch == '&').is_some() =>
            {
                2
            }
            c if c.is_whitespace() && matches!(separator, Separator::Space) => c.len_utf8(),
            _ => continue,
        };
        if i > start {
            parts.push(&input[start..i]);
        }
        start = i + len;
    }
    if start < input.len() {
        parts.push(&input[start..]);
    }
    parts
}

// Compare a single invocation after shell setup. A successful command in a
// longer chain gives us no exit status for the individual script.
fn invocation(command: &str) -> Option<(Vec<&str>, Vec<&str>)> {
    let mut cwd = Vec::new();
    let mut parts = split(command, Separator::Statement)
        .into_iter()
        .flat_map(|s| split(s, Separator::And))
        .map(|s| split(s, Separator::Space))
        .filter(|args| !args.is_empty());
    loop {
        let args = parts.next()?;
        match args[0] {
            "cd" => cwd.extend(args),
            "export" => (),
            _ => return parts.next().is_none().then_some((cwd, args)),
        }
    }
}

// Use the same command identity for the panel and the retry rate, even when
// failures of several different commands are interleaved.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct CommandKey {
    root: Option<String>,
    dirs: Vec<String>,
    args: Vec<String>,
}

pub(crate) fn command_key(root: Option<String>, command: &str) -> CommandKey {
    let (dirs, mut args) = invocation(command).unwrap_or_else(|| (vec![], vec![command]));
    if let [program, script, ..] = args.as_slice() {
        let interpreter = matches!(
            program.rsplit('/').next(),
            Some("python" | "python3" | "node" | "ruby" | "perl" | "sh" | "bash" | "zsh")
        );
        // Don't mistake an option or subcommand (python -c, cargo test) for a script.
        if !script.starts_with('-')
            && (interpreter || script.contains('/') || Path::new(script).extension().is_some())
        {
            args.truncate(2);
        }
    }
    CommandKey {
        root,
        dirs: dirs.into_iter().map(str::to_owned).collect(),
        args: args.into_iter().map(str::to_owned).collect(),
    }
}

fn assignment(token: &str) -> Option<&str> {
    let (name, _) = token.split_once('=')?;
    (!name.is_empty()
        && !name.as_bytes()[0].is_ascii_digit()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
    .then_some(name)
}

fn strip_wrappers(tokens: &[&str], cwd: Option<&str>) -> String {
    let mut rest = tokens;
    if matches!(rest.first(), Some(&"umask" | &"export")) {
        return String::new();
    }
    let mut kept = Vec::new();
    while let Some((&token, tail)) = rest.split_first() {
        rest = tail;
        if let Some(name) = assignment(token) {
            if !matches!(name, "CARGO_TARGET_DIR" | "CARGO_INCREMENTAL") {
                kept.push(token);
            }
        } else if token == "nice" {
            let priority = |s: &str| {
                s.starts_with('-') && s[1..].chars().all(|c| c.is_ascii_digit() || c == 'n')
            };
            rest = match rest {
                ["-n", _, tail @ ..] => tail,
                [flag, tail @ ..] if priority(flag) => tail,
                _ => rest,
            };
        } else if token == "timeout" {
            while let Some((&flag, tail)) = rest.split_first().filter(|(s, _)| s.starts_with('-')) {
                let takes_arg = matches!(flag, "-k" | "-s" | "--kill-after" | "--signal");
                rest = tail.get(usize::from(takes_arg)..).unwrap_or_default();
            }
            if let Some((&time, tail)) = rest.split_first() {
                let n = time.trim_end_matches(['s', 'm', 'h', 'd']);
                if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit() || c == '.') {
                    rest = tail;
                }
            }
        } else if token != "heavy-run" && !token.ends_with("/heavy-run") {
            kept.push(token);
            kept.extend_from_slice(tail);
            break;
        }
    }
    shorten_tokens(&kept, cwd)
}

fn shorten_tokens(tokens: &[&str], cwd: Option<&str>) -> String {
    tokens
        .iter()
        .map(|&s| {
            if let Some((name, val)) = s.split_once('=').filter(|(_, v)| v.starts_with('/')) {
                format!("{name}={}", shorten_path(val, cwd))
            } else if s.starts_with('/') {
                shorten_path(s, cwd)
            } else {
                s.into()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn shorten_command(cmd: &str, cwd: Option<&str>) -> String {
    let mut statements = Vec::new();
    for statement in split(cmd, Separator::Statement) {
        let parts = split(&words(statement), Separator::And)
            .into_iter()
            .map(|s| strip_wrappers(&split(s.trim(), Separator::Space), cwd))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        if !parts.is_empty() {
            statements.push(parts.join(" && "));
        }
    }
    if statements.is_empty() {
        shorten_tokens(&split(&words(cmd), Separator::Space), cwd)
    } else {
        statements.join("; ")
    }
}

// Recognize literal operands of a few common Codex reads. Never execute the
// command or try to expand variables, redirection, pipelines or shell globs.
pub(crate) fn read_arguments(command: &str) -> Vec<String> {
    if command.contains([
        '|', ';', '&', '\n', '<', '>', '$', '`', '*', '?', '\\', '[', '{',
    ]) {
        return vec![];
    }
    let args = split(command.trim(), Separator::Space);
    let Some((program, tail)) = args.split_first() else {
        return vec![];
    };
    let paths = match (program.rsplit('/').next(), tail) {
        (Some("cat"), args) => args,
        (Some("head" | "tail"), ["-n", n, rest @ ..]) if n.parse::<usize>().is_ok() => rest,
        (Some("head" | "tail"), args) => args,
        (Some("sed"), ["-n", expr, rest @ ..]) if expr.trim_matches(['\'', '"']).ends_with('p') => {
            rest
        }
        _ => return vec![],
    };
    paths
        .iter()
        .filter(|s| !s.starts_with(['-', '~']))
        .map(|s| s.trim_matches(['\'', '"']).to_owned())
        .collect()
}
