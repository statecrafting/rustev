//! Bounded file access (spec 006, 3.3). The CLI owns transport buffering:
//! each file is read up to its document's limit plus one byte, so an
//! oversized file reaches the parser and is refused by the document's own
//! bound, and one command reads at most [`MAX_TOTAL_BYTES`] in total.
//! Outputs are created, never overwritten.

use std::cell::Cell;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The most bytes one command reads, store items included.
pub const MAX_TOTAL_BYTES: usize = 256 * 1024 * 1024;
/// The most files of each dependency kind one command reads.
pub const MAX_RULES_FILES: usize = rustev_surface::host::MAX_RULES_FILES;
pub const MAX_DESCRIPTOR_FILES: usize = rustev_surface::host::MAX_DESCRIPTOR_FILES;
pub const MAX_CALIBRATION_FILES: usize = rustev_surface::host::MAX_CALIBRATION_FILES;
pub const MAX_EXTRACT_RULES_FILES: usize = rustev_surface::host::MAX_EXTRACT_RULES_FILES;
pub const MAX_TEMPLATE_FILES: usize = rustev_surface::host::MAX_TEMPLATE_FILES;

pub use rustev_surface::host::{IoFail, ReadFail};

fn fail<T>(path: &str, detail: impl Into<String>) -> Result<T, IoFail> {
    Err(IoFail {
        path: path.into(),
        detail: detail.into(),
    })
}

fn file_fail<T>(path: &str, detail: impl Into<String>) -> Result<T, ReadFail> {
    fail(path, detail).map_err(ReadFail::File)
}

/// The per-command read budget.
pub struct Reads {
    cap: usize,
    remaining: Cell<usize>,
}

impl Default for Reads {
    fn default() -> Self {
        Reads::with_cap(MAX_TOTAL_BYTES)
    }
}

impl Reads {
    pub fn with_cap(cap: usize) -> Self {
        Reads {
            cap,
            remaining: Cell::new(cap),
        }
    }

    pub fn remaining(&self) -> usize {
        self.remaining.get()
    }

    /// Read a regular file, at most `limit + 1` bytes of it, charged to the
    /// budget. Reading stops before the budget is exceeded.
    pub fn read(&self, path: &str, limit: usize) -> Result<Vec<u8>, IoFail> {
        self.read_bounded(path, limit.saturating_add(1))
            .and_then(|r| r.ok_or_else(|| missing(path)))
    }

    /// Like [`Reads::read`] with an explicit maximum, returning `None` for
    /// a file that does not exist (for store items and bundles, whose
    /// absence the library judges).
    pub fn read_bounded(&self, path: &str, max: usize) -> Result<Option<Vec<u8>>, IoFail> {
        self.read_classified(path, max).map_err(|e| match e {
            ReadFail::File(f) | ReadFail::Budget(f) => f,
        })
    }

    /// Like [`Reads::read_bounded`], telling a failure of the file from an
    /// exhausted command budget, which depends on read order rather than on
    /// the file (spec 015, 3.3.2).
    pub fn read_classified(&self, path: &str, max: usize) -> Result<Option<Vec<u8>>, ReadFail> {
        // Checked before opening, so a FIFO never blocks, and again on the
        // handle.
        match std::fs::metadata(path) {
            Ok(m) if m.is_file() => {}
            Ok(_) => return file_fail(path, "not a regular file"),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return file_fail(path, e.to_string()),
        }
        let file = match open_input(Path::new(path), false) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return file_fail(path, e.to_string()),
        };
        match file.metadata() {
            Ok(m) if m.is_file() => {}
            Ok(_) => return file_fail(path, "not a regular file"),
            Err(e) => return file_fail(path, e.to_string()),
        }
        let remaining = self.remaining.get();
        // One byte past the budget tells an exhausted budget from a file
        // that fits exactly.
        let take = max.min(remaining.saturating_add(1));
        let mut bytes = Vec::new();
        if let Err(e) = file.take(take as u64).read_to_end(&mut bytes) {
            return file_fail(path, e.to_string());
        }
        if bytes.len() > remaining {
            return Err(ReadFail::Budget(IoFail {
                path: path.into(),
                detail: format!(
                    "the command's read budget of {} bytes is exhausted",
                    self.cap
                ),
            }));
        }
        self.remaining.set(remaining - bytes.len());
        Ok(Some(bytes))
    }
}

/// The file system as a command's host (spec 027, 3.1): labels are paths.
impl rustev_surface::host::Host for Reads {
    fn list(&self, dir: &str, max: usize) -> Result<Vec<String>, IoFail> {
        let mut names = std::collections::BTreeSet::new();
        let fail = |e: std::io::Error| IoFail {
            path: dir.into(),
            detail: e.to_string(),
        };
        for entry in std::fs::read_dir(dir).map_err(fail)? {
            let name = entry
                .map_err(fail)?
                .file_name()
                .into_string()
                .map_err(|_| IoFail {
                    path: dir.into(),
                    detail: "non UTF-8 entry name".into(),
                })?;
            names.insert(name);
            if names.len() > max {
                names.pop_last();
            }
        }
        Ok(names.into_iter().collect())
    }

    fn entry_kind(&self, label: &str) -> Result<rustev_surface::host::EntryKind, IoFail> {
        use rustev_surface::host::EntryKind;
        match std::fs::symlink_metadata(label) {
            Ok(m) => Ok(if m.is_symlink() {
                EntryKind::Symlink
            } else if m.is_dir() {
                EntryKind::Directory
            } else if m.is_file() {
                EntryKind::File
            } else {
                EntryKind::Other
            }),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(EntryKind::Missing),
            Err(e) => fail(label, e.to_string()),
        }
    }

    fn write_all_in(&self, files: &[(String, Vec<u8>)], dirs: &[String]) -> Result<(), IoFail> {
        crate::repeat::publish_outputs(files, dirs, |temp, path| std::fs::hard_link(temp, path))
    }

    fn read_classified(&self, label: &str, max: usize) -> Result<Option<Vec<u8>>, ReadFail> {
        Reads::read_classified(self, label, max)
    }

    fn ensure_absent(&self, label: &str) -> Result<(), IoFail> {
        ensure_absent(label)
    }

    fn create(&self, label: &str, bytes: &[u8]) -> Result<(), IoFail> {
        create(label, bytes)
    }

    fn write_all(&self, files: &[(String, Vec<u8>)]) -> Result<(), IoFail> {
        for (i, (p, bytes)) in files.iter().enumerate() {
            if let Err(e) = create(p, bytes) {
                for (written, _) in &files[..i] {
                    let _ = std::fs::remove_file(written);
                }
                return Err(e);
            }
        }
        Ok(())
    }

    fn join(&self, dir: &str, name: &str) -> String {
        join(dir, name)
    }
}

/// Open a file for reading without blocking (spec 006, 3.3.1). The
/// implementation is shared with the Node binding's filesystem host
/// (spec 069, 3.1).
pub use rustev_surface::host::open_input;

fn missing(path: &str) -> IoFail {
    rustev_surface::host::missing(path)
}

/// Refuse an output path that already exists, before any work.
pub fn ensure_absent(path: &str) -> Result<(), IoFail> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => fail(path, "already exists; outputs are never overwritten"),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => fail(path, e.to_string()),
    }
}

static TEMP: AtomicUsize = AtomicUsize::new(0);

/// Publish `bytes` at `path`, never overwriting (spec 006, 3.3.3): write a
/// temporary file beside it, sync it, and hard-link it into place, which
/// fails if the path exists. A partial file is never visible under `path`.
pub fn create(path: &str, bytes: &[u8]) -> Result<(), IoFail> {
    let target = Path::new(path);
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temp = target.with_file_name(format!(
        ".{name}.rustev-{}-{}.tmp",
        std::process::id(),
        TEMP.fetch_add(1, Ordering::SeqCst)
    ));
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .and_then(|mut f| {
            let r = f.write_all(bytes).and_then(|()| f.sync_all());
            if r.is_err() {
                let _ = std::fs::remove_file(&temp);
            }
            r
        });
    if let Err(e) = written {
        return fail(path, e.to_string());
    }
    let linked = std::fs::hard_link(&temp, target);
    let _ = std::fs::remove_file(&temp);
    match linked {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            fail(path, "already exists; outputs are never overwritten")
        }
        Err(e) => fail(path, e.to_string()),
    }
}

/// `dir/name`, as a string path.
pub fn join(dir: &str, name: &str) -> String {
    Path::new(dir).join(name).to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("rustev-cli-io-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_aggregate_budget_admits_exactly_its_cap() {
        let d = scratch("budget");
        let f = d.join("f").to_string_lossy().into_owned();
        std::fs::write(&f, [b'x'; 10]).unwrap();
        let exact = Reads::with_cap(20);
        assert_eq!(exact.read(&f, 100).unwrap().len(), 10);
        assert_eq!(exact.read(&f, 100).unwrap().len(), 10);
        assert_eq!(exact.remaining(), 0);
        let short = Reads::with_cap(19);
        short.read(&f, 100).unwrap();
        let e = short.read(&f, 100).unwrap_err();
        assert!(e.detail.contains("budget"), "{e:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_is_read_to_at_most_its_limit_plus_one_byte() {
        let d = scratch("limit");
        let f = d.join("f").to_string_lossy().into_owned();
        std::fs::write(&f, [b'x'; 10]).unwrap();
        let r = Reads::default();
        assert_eq!(r.read(&f, 10).unwrap().len(), 10);
        assert_eq!(r.read(&f, 9).unwrap().len(), 10);
        assert_eq!(r.read(&f, 5).unwrap().len(), 6);
        assert_eq!(r.remaining(), MAX_TOTAL_BYTES - 26);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn create_never_overwrites_and_leaves_no_temporary_file() {
        let d = scratch("create");
        let f = d.join("out").to_string_lossy().into_owned();
        create(&f, b"first").unwrap();
        let e = create(&f, b"second").unwrap_err();
        assert!(e.detail.contains("already exists"), "{e:?}");
        assert_eq!(std::fs::read(&f).unwrap(), b"first");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        assert!(ensure_absent(&f).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Spec 006, 3.9.2 and 3.10.2: a set of outputs is published all or none.
    #[test]
    fn a_set_that_fails_part_way_leaves_nothing_behind() {
        use rustev_surface::host::Host;
        let d = scratch("write-all");
        let f = |name: &str| d.join(name).to_string_lossy().into_owned();
        std::fs::write(f("taken"), b"keep").unwrap();
        let files = ["a", "b", "taken", "c"].map(|n| (f(n), b"new".to_vec()));
        let e = Reads::default().write_all(&files).unwrap_err();
        assert_eq!(e.path, f("taken"));
        assert_eq!(std::fs::read(f("taken")).unwrap(), b"keep");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Removes a scratch directory even when an assertion fails.
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn filesystem_lists_immediate_names_in_byte_order_under_the_cap() {
        use rustev_surface::host::{EntryKind, Host};
        let root = scratch("list");
        let _cleanup = Cleanup(root.clone());
        for name in ["z", "é", "B"] {
            std::fs::write(root.join(name), b"").unwrap();
        }
        std::fs::create_dir(root.join("a")).unwrap();
        std::fs::write(root.join("a/one"), b"").unwrap();
        let host = Reads::default();
        let dir = root.to_str().unwrap();
        assert_eq!(host.list(dir, 0).unwrap(), Vec::<String>::new());
        assert_eq!(host.list(dir, 2).unwrap(), ["B", "a"]);
        assert_eq!(host.list(dir, 4).unwrap(), ["B", "a", "z", "é"]);
        assert_eq!(host.list(dir, 100).unwrap(), ["B", "a", "z", "é"]);
        assert_eq!(
            host.entry_kind(&host.join(dir, "a")).unwrap(),
            EntryKind::Directory
        );
        assert!(host.list(&host.join(dir, "missing"), 2).is_err());
        assert!(host.list(root.join("z").to_str().unwrap(), 2).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("a"), root.join("link")).unwrap();
            assert_eq!(
                host.entry_kind(root.join("link").to_str().unwrap())
                    .unwrap(),
                EntryKind::Symlink
            );
        }
    }
}
