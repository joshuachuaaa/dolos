// OpenCode's grep can see files that an individual read rule would hide.
// Give all three tools the same small, disposable view of the chosen folder.
use rustix::fs::{Mode, OFlags, openat};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::Path,
    process::Command,
};

const MIB: u64 = 1024 * 1024;

fn excluded(path: &str) -> bool {
    path.to_ascii_lowercase().split('/').any(|name| {
        name.starts_with('.')
            || name.is_empty()
            || matches!(
                name,
                "agents.md"
                    | "claude.md"
                    | "opencode.json"
                    | "opencode.jsonc"
                    | "id_rsa"
                    | "id_ed25519"
                    | "id_ecdsa"
                    | "id_dsa"
            )
            || name.contains("secret")
            || name.contains("credential")
            || name.ends_with(".pem")
            || name.ends_with(".key")
            || name.ends_with(".env")
            || name.ends_with(".jsonl")
            || name.contains(".env.")
    })
}

// Reject symlinks at every level, including a directory replaced since git ls-files.
fn source(root: &File, path: &str) -> io::Result<File> {
    let mut dir = root.try_clone()?;
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        let flags = if parts.peek().is_some() {
            flags | OFlags::DIRECTORY
        } else {
            flags
        };
        dir = openat(&dir, part, flags, Mode::empty())?.into();
    }
    Ok(dir)
}

pub(super) fn copy(root: &Path, dest: &Path) -> io::Result<usize> {
    let list = Command::new("git")
        .current_dir(root)
        .args(["ls-files", "-z", "--", "."])
        .output()?;
    if !list.status.success() {
        return Err(io::Error::other("choose a folder inside a Git worktree"));
    }
    let root = File::open(root)?;
    let mut count = 0;
    let mut bytes = 0;
    for item in list.stdout.split(|&b| b == 0) {
        let Ok(path) = std::str::from_utf8(item) else {
            continue;
        };
        if excluded(path) {
            continue;
        }
        let Ok(file) = source(&root, path) else {
            continue;
        };
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > MIB {
            continue;
        }
        let mut data = Vec::new();
        file.take(MIB + 1).read_to_end(&mut data)?;
        if data.len() > MIB as usize || data.contains(&0) || std::str::from_utf8(&data).is_err() {
            continue;
        }
        count += 1;
        bytes += data.len();
        if count > 10000 || bytes > 64 * MIB as usize {
            return Err(io::Error::other(
                "source exceeds 10,000 files or 64 MiB, select a smaller folder",
            ));
        }
        let target = dest.join(path);
        fs::create_dir_all(target.parent().unwrap())?;
        fs::write(target, data)?;
    }
    if count == 0 {
        return Err(io::Error::other(
            "no eligible Git-tracked text files in this folder",
        ));
    }
    Ok(count)
}
