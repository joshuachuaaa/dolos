// Keep original paths separate from the shortened labels used in history.
use crate::{job::JobState, log::StepOutcome, tail::regular};
use std::{
    collections::{BTreeMap, HashMap},
    io::Read,
    path::{Component, Path, PathBuf},
    time::SystemTime,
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
pub(crate) fn repo(cwd: &Path) -> Option<(PathBuf, PathBuf)> {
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
        if let Some(cwd) = job.cwd.as_deref().filter(|s| Path::new(s).is_absolute()) {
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
    let tree = |job: &JobState| -> Option<PathBuf> {
        let dir = roots.get(job.cwd.as_ref()?)?;
        let root = dir.ancestors().find(|dir| repositories.contains_key(*dir));
        root.map(Path::to_owned)
    };
    // When each job in a worktree was last at work. None means it still is.
    let mut users = HashMap::<PathBuf, Vec<(usize, Option<SystemTime>)>>::new();
    for (i, job) in jobs.iter().enumerate() {
        if let Some(root) = tree(job) {
            let until = job.last_activity_at.filter(|_| job.ended());
            users.entry(root).or_default().push((i, until));
        }
    }
    for (i, job) in jobs.iter_mut().enumerate() {
        job.files.clear();
        if let Some(seen) = job.git.take() {
            // Git can't say who changed a file. Credit a job only when no other
            // job has worked in the same worktree since its log began.
            let since = job.log_created.filter(|start| {
                tree(job)
                    .and_then(|root| users.get(&root))
                    .is_some_and(|all| {
                        all.iter()
                            .all(|&(j, until)| j == i || until.is_some_and(|end| end < *start))
                    })
            });
            job.written = seen
                .iter()
                .filter(|(_, at)| since.is_some_and(|start| *at >= start))
                .map(|(path, _)| path.clone())
                .collect();
        }
        let cwd = job.cwd.as_ref().and_then(|cwd| roots.get(cwd));
        let written = job.written.iter().map(|path| {
            let access = Access {
                read: false,
                write: true,
            };
            (path.to_string_lossy(), access)
        });
        let traced = job
            .trace
            .entries()
            .map(|(path, access)| (path.into(), access));
        for (raw, access) in traced.chain(written) {
            let raw: &str = &raw;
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
        // Count physical copies separately so a third job in a linked
        // worktree cannot downgrade two writers editing the same copy.
        let mut copies = HashMap::<&Path, (usize, usize)>::new();
        let mut count = 0;
        let mut writers = 0;
        for (&i, owner) in &owners {
            if !jobs[i].ended() {
                count += 1;
                writers += usize::from(owner.access.write);
                let local = copies.entry(&owner.physical).or_default();
                local.0 += 1;
                local.1 += usize::from(owner.access.write);
            }
        }
        for (&i, owner) in &owners {
            let (local, writing) = copies
                .get(owner.physical.as_path())
                .copied()
                .unwrap_or_default();
            let (overlap, linked) = match (jobs[i].ended(), count, writers) {
                (true, _, _) => (Overlap::Ended, false),
                (_, 0..=1, _) => (Overlap::Single, false),
                (_, _, 0) => (Overlap::SharedRead, local == 1),
                (_, _, 2..) if owner.access.write => (Overlap::Writers, writing < 2),
                _ if owner.access.write => (Overlap::ReadWrite, local == 1),
                _ => (Overlap::ReadWrite, writing == 0),
            };
            jobs[i].files.push(FileRow {
                path: owner.display.clone(),
                access: owner.access,
                overlap,
                linked,
            });
        }
    }
    for job in jobs {
        job.files
            .sort_by(|a, b| (a.overlap, a.linked, &a.path).cmp(&(b.overlap, b.linked, &b.path)));
    }
}
