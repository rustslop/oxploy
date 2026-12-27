use std::io;
use std::path::{Path, PathBuf};

use super::{Owned, set_mode, set_owner, set_owner_and_mode};
use crate::private_fs;

const NEVER: [&str; 2] = [".setup-complete", "monitoring"];

const HOST_OWNED: [&str; 3] = ["oxploy.env", ".env.oxploy", super::DATA_KEY_FILE];

enum Step {
    Moved { from: PathBuf, to: PathBuf },
    Created(PathBuf),
    Changed { path: PathBuf, before: Owned },
}

/// What [`apply_files`] did.
pub struct Applied {
    steps: Vec<Step>,
    /// Where the replaced files are.
    pub kept: Option<PathBuf>,
    /// Files of this host that were not replaced.
    pub left: Vec<String>,
}

impl std::fmt::Debug for Applied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Applied")
            .field("kept", &self.kept)
            .field("left", &self.left)
            .finish_non_exhaustive()
    }
}

impl Applied {
    /// Put back what was replaced.
    pub fn undo(self) -> io::Result<()> {
        let mut outcome = Ok(());
        for step in self.steps.into_iter().rev() {
            let done = match step {
                Step::Moved { from, to } => move_path(&to, &from),
                Step::Created(path) => remove(&path),
                Step::Changed { path, before } => permitted(set_owner_and_mode(&path, before)),
            };
            outcome = outcome.and(done);
        }
        outcome
    }
}

fn remove(path: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn permitted(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(()),
        other => other,
    }
}

pub(super) fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(from)?;
    if meta.is_symlink() {
        #[cfg(unix)]
        std::os::unix::fs::symlink(std::fs::read_link(from)?, to)?;
        set_owner(to, Owned::of(&meta))?;
    } else if meta.is_dir() {
        private_fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
        set_owner_and_mode(to, Owned::of(&meta))?;
    } else if meta.is_file() {
        std::fs::copy(from, to)?;
        set_owner_and_mode(to, Owned::of(&meta))?;
    }
    Ok(())
}

fn move_path(from: &Path, to: &Path) -> io::Result<()> {
    match std::fs::rename(from, to) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            copy_tree(from, to)?;
            if std::fs::symlink_metadata(from)?.is_dir() {
                std::fs::remove_dir_all(from)
            } else {
                std::fs::remove_file(from)
            }
        }
        other => other,
    }
}

struct Run<'a> {
    data_dir: &'a Path,
    kept: &'a Path,
    applied: Applied,
}

impl Run<'_> {
    fn keep(&mut self, relative: &Path) -> io::Result<()> {
        let from = self.data_dir.join(relative);
        let to = self.kept.join(relative);
        if let Some(parent) = to.parent() {
            private_fs::create_dir_all(parent)?;
        }
        move_path(&from, &to)?;
        self.applied.steps.push(Step::Moved { from, to });
        self.applied.kept = Some(self.kept.to_path_buf());
        Ok(())
    }

    fn place(&mut self, source: &Path, relative: &Path) -> io::Result<()> {
        let target = self.data_dir.join(relative);
        move_path(source, &target)?;
        self.applied.steps.push(Step::Created(target));
        Ok(())
    }

    fn walk(&mut self, source: &Path, relative: &Path) -> io::Result<()> {
        let mut entries = std::fs::read_dir(source)?.collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let name = entry.file_name();
            let relative = relative.join(&name);
            let top = relative.components().count() == 1;
            if top && NEVER.iter().any(|skip| name == *skip) {
                continue;
            }
            let meta = std::fs::symlink_metadata(entry.path())?;
            let target = self.data_dir.join(&relative);
            let existing = std::fs::symlink_metadata(&target).ok();
            if top && existing.is_some() && HOST_OWNED.iter().any(|owned| name == *owned) {
                if std::fs::read(&target).ok() != std::fs::read(entry.path()).ok() {
                    let text = name.to_string_lossy().into_owned();
                    let beside = PathBuf::from(format!("{text}.from-backup"));
                    if std::fs::symlink_metadata(self.data_dir.join(&beside)).is_ok() {
                        self.keep(&beside)?;
                    }
                    self.place(&entry.path(), &beside)?;
                    self.applied.left.push(text);
                }
                continue;
            }
            if meta.is_dir() {
                let wanted = Owned::of(&meta);
                if wanted.mode & 0o700 != 0o700 {
                    permitted(set_mode(&entry.path(), wanted.mode | 0o700))?;
                }
                let before = existing.as_ref().filter(|found| found.is_dir()).map(Owned::of);
                if let Some(before) = before {
                    self.applied.steps.push(Step::Changed { path: target.clone(), before });
                } else {
                    if existing.is_some() {
                        self.keep(&relative)?;
                    }
                    private_fs::create_dir_all(&target)?;
                    self.applied.steps.push(Step::Created(target.clone()));
                }
                self.walk(&entry.path(), &relative)?;
                permitted(set_owner_and_mode(&target, wanted))?;
                if let Some(before) = before {
                    let writable = Owned { mode: before.mode | 0o700, ..before };
                    self.applied.steps.push(Step::Changed { path: target, before: writable });
                }
            } else {
                if existing.is_some() {
                    self.keep(&relative)?;
                }
                self.place(&entry.path(), &relative)?;
            }
        }
        Ok(())
    }
}

/// Copy the files under `source` over `data_dir`, moving what they replace into `kept`.
pub fn apply_files(source: &Path, data_dir: &Path, kept: &Path) -> io::Result<Applied> {
    private_fs::create_dir_all(data_dir)?;
    let mut run = Run {
        data_dir,
        kept,
        applied: Applied { steps: Vec::new(), kept: None, left: Vec::new() },
    };
    match run.walk(source, Path::new("")) {
        Ok(()) => Ok(run.applied),
        Err(e) => {
            if let Err(undo) = run.applied.undo() {
                return Err(io::Error::other(format!(
                    "{e}; and the data directory could not be put back: {undo}; the replaced files are under {}",
                    kept.display()
                )));
            }
            Err(e)
        }
    }
}
