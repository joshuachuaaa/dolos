// Keep original paths separate from the shortened labels used in history.
use crate::{job::JobState, log::StepOutcome, tail::regular};
use std::{
    collections::{BTreeMap, HashMap},
    io::Read,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Copy, Default)]
pub struct Access {
    pub read: bool,
    pub write: bool,
}

impl Access {
    fn merge(&mut self, other: Self) {
        self.read |= other.read;
        self.write |= other.write;
    }
}

#[derive(Default)]
pub(crate) struct Trace {
    pending: HashMap<u64, Vec<(String, Access)>>,
    done: HashMap<String, Access>,
}

impl Trace {
    pub fn record(
        &mut self,
        index: u64,
        name: &str,
        path: &str,
        changes: Vec<String>,
        outcome: &StepOutcome,
    ) {
        let (paths, write) = match name {
            "read_file" => (vec![path.to_owned()], false),
            "write_file" | "edit_file" => (vec![path.to_owned()], true),
            "file_change" => (changes, true),
            "run_command" => (crate::ui::read_arguments(path), false),
            _ => return,
        };
        let mut entries = self.pending.remove(&index).unwrap_or_default();
        // A completion may omit the arguments supplied at the start.
        if paths.iter().any(|p| !p.is_empty()) {
            entries = paths
                .into_iter()
                .filter(|p| !p.is_empty())
                .map(|p| {
                    (
                        p,
                        Access {
                            read: !write,
                            write,
                        },
                    )
                })
                .collect();
        }
        match outcome {
            StepOutcome::Running if !entries.is_empty() => {
                self.pending.insert(index, entries);
            }
            StepOutcome::Done | StepOutcome::ExitCode(0) => {
                for (path, access) in entries {
                    self.done.entry(path).or_default().merge(access);
                }
            }
            _ => {}
        }
    }

    pub fn interrupt(&mut self) {
        self.pending.clear();
    }

    fn entries(&self) -> impl Iterator<Item = (&str, Access)> {
        self.done.iter().map(|(p, a)| (p.as_str(), *a)).chain(
            self.pending
                .values()
                .flatten()
                .map(|(p, a)| (p.as_str(), *a)),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Overlap {
    Writers,
    ReadWrite,
    SharedRead,
    Single,
    Ended,
}

#[derive(Clone)]
pub struct FileRow {
    pub path: String,
    pub access: Access,
    pub overlap: Overlap,
    pub linked: bool,
}

fn normalize(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir if result.file_name().is_some_and(|p| p != "..") => {
                result.pop();
            }
            Component::ParentDir if result.is_absolute() => {}
            Component::CurDir => {}
            _ => result.push(part),
        }
    }
    result
}

fn pointer(path: &Path) -> Option<String> {
    let (f, meta) = regular(path).ok()?;
    if meta.len() > 4096 {
        return None;
    }
    let mut data = String::new();
    f.take(4096).read_to_string(&mut data).ok()?;
    Some(data.trim().to_owned())
}

// A linked worktree has a .git file and a commondir pointer in its private
// Git directory. A basename or matching relative path alone is insufficient.
fn repo(cwd: &Path) -> Option<(PathBuf, PathBuf)> {
    for root in cwd.ancestors() {
        let git = root.join(".git");
        if git.is_dir() {
            return Some((root.to_owned(), git.canonicalize().ok()?));
        }
        if let Some(data) = pointer(&git) {
            let private = root.join(data.strip_prefix("gitdir: ")?);
            let common = pointer(&private.join("commondir"))
                .map_or_else(|| private.clone(), |rel| private.join(rel));
            return Some((root.to_owned(), common.canonicalize().ok()?));
        }
    }
    None
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Repo(PathBuf, PathBuf),
    Absolute(PathBuf),
    Unscoped(usize, PathBuf),
}

#[derive(Default)]
struct Owner {
    access: Access,
    physical: PathBuf,
    display: String,
}

pub(crate) fn refresh(jobs: &mut [JobState]) {
    let mut groups: BTreeMap<Key, BTreeMap<usize, Owner>> = BTreeMap::new();
    let mut roots = HashMap::new();
    let mut repositories = HashMap::new();
    for job in jobs.iter() {
        // A relative cwd belongs to the worker, whose launch directory is unknown.
        if let Some(cwd) = job
            .cwd
            .as_deref()
            .filter(|s| Path::new(s).is_absolute() && job.trace.entries().next().is_some())
        {
            roots.entry(cwd.to_owned()).or_insert_with(|| {
                let cwd = Path::new(cwd);
                let dir = cwd.canonicalize().unwrap_or_else(|_| normalize(cwd));
                if let Some((root, common)) = repo(&dir) {
                    repositories.insert(root, common);
                }
                dir
            });
        }
    }
    for (i, job) in jobs.iter_mut().enumerate() {
        job.files.clear();
        let cwd = job.cwd.as_ref().and_then(|cwd| roots.get(cwd));
        for (raw, access) in job.trace.entries() {
            let absolute = normalize(&cwd.map_or_else(|| PathBuf::from(raw), |cwd| cwd.join(raw)));
            let mut display = absolute.as_path();
            let key = if let Some((root, common)) = absolute
                .ancestors()
                .find_map(|root| repositories.get(root).map(|common| (root, common)))
            {
                display = absolute.strip_prefix(root).unwrap();
                Key::Repo(common.clone(), display.to_owned())
            } else if absolute.is_absolute() {
                if let Some(root) = cwd {
                    display = absolute.strip_prefix(root).unwrap_or(&absolute);
                }
                Key::Absolute(absolute.clone())
            } else {
                Key::Unscoped(i, absolute.clone())
            };
            let owner = groups.entry(key).or_default().entry(i).or_default();
            owner.access.merge(access);
            owner.display = crate::log::clean(&display.to_string_lossy()).replace('\n', " ");
            owner.physical = absolute;
        }
    }
    for owners in groups.into_values() {
        let mut active = owners.iter().filter(|(i, _)| !jobs[**i].ended());
        let writers = active.clone().filter(|(_, o)| o.access.write).count();
        let count = active.clone().count();
        let first = active.next().map(|(_, o)| &o.physical);
        let linked = active.any(|(_, o)| Some(&o.physical) != first);
        for (i, owner) in owners {
            let overlap = match (jobs[i].ended(), count, writers) {
                (true, _, _) => Overlap::Ended,
                (_, 0..=1, _) => Overlap::Single,
                (_, _, 0) => Overlap::SharedRead,
                (_, _, 1) => Overlap::ReadWrite,
                _ => Overlap::Writers,
            };
            jobs[i].files.push(FileRow {
                path: owner.display,
                access: owner.access,
                overlap,
                linked: linked && overlap != Overlap::Ended,
            });
        }
    }
    for job in jobs {
        job.files
            .sort_by(|a, b| (a.overlap, &a.path).cmp(&(b.overlap, &b.path)));
    }
}
