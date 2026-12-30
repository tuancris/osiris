//! File and object names the tools of Windows cannot take as they are. They read their arguments
//! in the ANSI code page, so `Dữ liệu` arrives as `D? li?u`; the working folder and the standard
//! input are not affected, and a `?` outside quotes is a wildcard in a `pg_dump` pattern.

use super::{DbToolJob, DbDumpFormat};
use ide_core::{IdeError, IdeResult};
use std::path::{Path, PathBuf};

pub(super) fn ascii(text: &str) -> bool {
    text.is_ascii()
}

/// The file a dump writes.
pub(super) struct Output {
    path: PathBuf,
    /// Written under this name first.
    temporary: Option<PathBuf>,
    /// It was there before: nothing of ours to remove.
    existed: bool,
}

impl Output {
    pub(super) fn finish(self, ok: bool) -> IdeResult<()> {
        let written = self.temporary.as_ref().unwrap_or(&self.path);
        if !ok {
            if self.temporary.is_some() || !self.existed {
                remove(written);
            }
            return Ok(());
        }
        let Some(from) = &self.temporary else { return Ok(()) };
        if from.is_dir() && self.path.is_dir() {
            // `pg_dump` accepts an empty folder, so this only removes one.
            let _ = std::fs::remove_dir(&self.path);
        }
        std::fs::rename(from, &self.path)
            .map_err(|e| IdeError::invalid(format!("the dump is in {}: cannot rename it to {}: {e}", from.display(), self.path.display())))
    }
}

fn remove(path: &Path) {
    let _ = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
}

/// How the tool reaches the job's file.
pub(super) struct Place {
    pub job: DbToolJob,
    pub cwd: Option<PathBuf>,
    pub input: Option<PathBuf>,
    pub output: Option<Output>,
}

impl Place {
    /// The job's own path, unchanged.
    pub(super) fn of(job: &DbToolJob) -> Self {
        let output = match job {
            DbToolJob::PgDump { file, .. } | DbToolJob::Mysqldump { file, .. } if !file.is_empty() => {
                let path = PathBuf::from(file);
                Some(Output { existed: path.exists(), path, temporary: None })
            }
            _ => None,
        };
        Place { job: job.clone(), cwd: None, input: None, output }
    }
}

/// [`Place::of`], around names outside ASCII.
pub(super) fn place(job: &DbToolJob) -> IdeResult<Place> {
    let mut p = Place::of(job);
    if let DbToolJob::PgDump { options, .. } = &mut p.job {
        for list in [&mut options.schemas, &mut options.tables, &mut options.exclude_tables] {
            list.iter_mut().for_each(|n| *n = pattern(n));
        }
    }
    if let DbToolJob::PgRestore { options, .. } = &p.job
        && let Some(name) = options.schemas.iter().find(|n| !ascii(n))
    {
        return Err(IdeError::invalid(format!("pg_restore for Windows cannot select the schema {name}: restore all schemas")));
    }
    let directory_dump = matches!(&p.job, DbToolJob::PgDump { options, .. } if options.format == DbDumpFormat::Directory);
    let (file, writes) = match &mut p.job {
        DbToolJob::PgDump { file, .. } | DbToolJob::Mysqldump { file, .. } => (file, true),
        DbToolJob::PgRestore { file, .. } | DbToolJob::Psql { file, .. } => (file, false),
        // Piped in by us.
        DbToolJob::Mysql { .. } => return Ok(p),
    };
    if ascii(file) {
        return Ok(p);
    }
    let path = PathBuf::from(&*file);
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else { return Ok(p) };
    if !dir.is_dir() {
        return Err(IdeError::not_found(format!("the folder {} does not exist", dir.display())));
    }
    p.cwd = Some(dir.to_owned());
    if writes {
        if ascii(name) {
            *file = name.to_owned();
            return Ok(p);
        }
        if directory_dump && std::fs::read_dir(&path).is_ok_and(|mut d| d.next().is_some()) {
            return Err(IdeError::invalid(format!("the folder {} is not empty", path.display())));
        }
        let temporary = format!("osiris-dump-{}", uuid::Uuid::new_v4());
        if let Some(o) = &mut p.output {
            o.temporary = Some(dir.join(&temporary));
        }
        *file = temporary;
    } else if path.is_dir() {
        *file = ".".to_owned();
        p.cwd = Some(path);
    } else if ascii(name) {
        *file = name.to_owned();
    } else {
        if let DbToolJob::PgRestore { file, options } = &mut p.job {
            // Several jobs cannot share the standard input.
            file.clear();
            options.jobs = 1;
        } else if let DbToolJob::Psql { file, .. } = &mut p.job {
            // `--single-transaction` needs a `--file`.
            *file = "-".to_owned();
        }
        p.input = Some(path);
    }
    Ok(p)
}

/// A `pg_dump` pattern with `?`, any one character, for each letter outside ASCII.
fn pattern(name: &str) -> String {
    let mut out = String::new();
    let mut quoted = false;
    for c in name.chars() {
        if c == '"' {
            quoted = !quoted;
        }
        match (c.is_ascii(), quoted) {
            (true, _) => out.push(c),
            (false, true) => out.push_str("\"?\""),
            (false, false) => out.push('?'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;

    fn psql(file: &Path) -> DbToolJob {
        DbToolJob::Psql { file: file.to_string_lossy().into(), options: DbPsqlOptions { single_transaction: true, stop_on_error: true } }
    }

    #[test]
    fn letters_outside_ascii_are_wildcards_of_a_pattern() {
        assert_eq!(pattern("public.items"), "public.items");
        assert_eq!(pattern("\"Khách hàng\".\"a b\""), "\"Kh\"?\"ch h\"?\"ng\".\"a b\"");
        assert_eq!(pattern("đơn"), "??n");
    }

    #[test]
    fn files_are_reached_without_naming_them() {
        let dir = std::env::temp_dir().join(format!("osiris-Dữ liệu {}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        // An ASCII name in such a folder.
        let p = place(&psql(&dir.join("a.sql"))).unwrap();
        assert_eq!((p.cwd.as_deref(), p.input.is_none()), (Some(dir.as_path()), true));
        assert!(p.job.args().contains(&"--file=a.sql".to_owned()));
        // The name itself.
        let file = dir.join("bản sao.sql");
        let p = place(&psql(&file)).unwrap();
        assert_eq!(p.input.as_deref(), Some(file.as_path()));
        assert!(p.job.args().contains(&"--file=-".to_owned()));
        assert!(place(&psql(&dir.join("không có/a.sql"))).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unfinished_dump_is_removed_but_nothing_else() {
        let dir = std::env::temp_dir().join(format!("osiris-dump-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let make = |name: &str, existed| Output { path: dir.join(name), temporary: None, existed };
        for f in ["new", "old", "tmp"] {
            std::fs::write(dir.join(f), f).unwrap();
        }
        make("new", false).finish(false).unwrap();
        make("old", true).finish(false).unwrap();
        assert!(!dir.join("new").exists() && dir.join("old").exists());
        Output { path: dir.join("old"), temporary: Some(dir.join("tmp")), existed: true }.finish(true).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("old")).unwrap(), "tmp");
        assert!(!dir.join("tmp").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
