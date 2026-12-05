//! Opt-in, size-bounded JSONL diagnostics. Never record user payloads.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
};
use tracing_subscriber::{
    filter::{dynamic_filter_fn, filter_fn},
    layer::SubscriberExt,
    util::SubscriberInitExt,
    Layer,
};

const ACTIVE: &str = "screenswitch.jsonl";
const PREVIOUS: &str = "screenswitch.jsonl.previous";
const FILE_LIMIT: u64 = 512 * 1024;
pub(crate) const EXPORT_LIMIT: usize = 1024 * 1024;
pub(crate) const LEGACY_TAIL: usize = 24 * 1024;
static LOG: OnceLock<Arc<Log>> = OnceLock::new();
static SESSION: AtomicU64 = AtomicU64::new(0);

struct Log {
    dir: PathBuf,
    enabled: AtomicBool,
    io: Mutex<()>,
}

pub fn init(dir: &Path, enabled: bool) -> anyhow::Result<()> {
    let log = Arc::new(Log {
        dir: dir.into(),
        enabled: AtomicBool::new(enabled),
        io: Mutex::new(()),
    });
    subscriber(&log).try_init()?;
    let _ = LOG.set(log);
    Ok(())
}

fn subscriber(log: &Arc<Log>) -> impl tracing::Subscriber + Send + Sync {
    let writer = log.clone();
    let filter = log.clone();
    tracing_subscriber::registry().with(
        tracing_subscriber::fmt::layer()
            .json()
            .with_ansi(false)
            .log_internal_errors(false)
            .with_writer(move || EventWriter(writer.clone()))
            .with_filter(filter_fn(|meta| {
                meta.target() == "screenswitch" && *meta.level() <= tracing::Level::INFO
            }))
            .with_filter(dynamic_filter_fn(move |_, _| {
                filter.enabled.load(Ordering::Acquire)
            })),
    )
}

pub fn set_enabled(enabled: bool) {
    if let Some(log) = LOG.get() {
        let _io = log.io.lock().unwrap();
        if enabled && !log.enabled.load(Ordering::Acquire) {
            SESSION.fetch_add(1, Ordering::Relaxed);
        }
        log.enabled.store(enabled, Ordering::Release);
    }
}

// Used by pollers to emit their initial state once per opt-in session.
pub(crate) fn session() -> Option<u64> {
    LOG.get()?
        .enabled
        .load(Ordering::Acquire)
        .then(|| SESSION.load(Ordering::Relaxed))
}

fn logger() -> io::Result<&'static Log> {
    LOG.get()
        .map(Arc::as_ref)
        .ok_or_else(|| io::Error::other("diagnostics not initialized"))
}

pub fn snapshot(limit: usize) -> io::Result<Vec<u8>> {
    let log = logger()?;
    let _io = log.io.lock().unwrap();
    if !log.enabled.load(Ordering::Acquire) {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied));
    }
    log.read_recent(limit.min(EXPORT_LIMIT))
}

pub fn clear() -> io::Result<()> {
    logger()?.clear_files()
}

pub fn save_export(path: &Path, local: &[u8], peer: Option<&[u8]>) -> io::Result<()> {
    save_export_file(path, local, peer, &logger()?.dir)
}

fn save_export_file(
    path: &Path,
    local: &[u8],
    peer: Option<&[u8]>,
    log_dir: &Path,
) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    if let Ok(dir) = log_dir.canonicalize() {
        if parent.canonicalize()?.starts_with(dir) {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
    }
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    if let Some(peer) = peer {
        file.write_all(b"=== ScreenSwitch: local ===\n")?;
        file.write_all(local)?;
        file.write_all(b"\n=== ScreenSwitch: peer ===\n")?;
        file.write_all(peer)?;
    } else {
        file.write_all(local)?;
    }
    file.persist(path)?;
    Ok(())
}

struct EventWriter(Arc<Log>);
impl Write for EventWriter {
    fn write(&mut self, event: &[u8]) -> io::Result<usize> {
        self.0.append(event)?;
        Ok(event.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Log {
    fn append(&self, event: &[u8]) -> io::Result<()> {
        let _io = self.io.lock().unwrap();
        if !self.enabled.load(Ordering::Acquire) || event.len() as u64 > FILE_LIMIT {
            return Ok(());
        }
        fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(ACTIVE);
        if fs::symlink_metadata(&path).is_ok_and(|meta| !meta.is_file()) {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        if fs::metadata(&path).is_ok_and(|meta| meta.len() + event.len() as u64 > FILE_LIMIT) {
            remove_if_exists(&self.dir.join(PREVIOUS))?;
            fs::rename(&path, self.dir.join(PREVIOUS))?;
        }
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path)?.write_all(event)
    }

    // Newest first, including the former daily files so upgrades can export/clear them.
    fn files(&self) -> io::Result<Vec<PathBuf>> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut files = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let rank = match name.as_ref() {
                ACTIVE => 2,
                PREVIOUS => 1,
                name if legacy_file(name) => 0,
                _ => continue,
            };
            if entry.file_type()?.is_file() {
                files.push((rank, name.into_owned(), entry.path()));
            }
        }
        files.sort_unstable_by(|a, b| (b.0, &b.1).cmp(&(a.0, &a.1)));
        Ok(files.into_iter().map(|(_, _, path)| path).collect())
    }

    fn read_recent(&self, limit: usize) -> io::Result<Vec<u8>> {
        let mut parts = Vec::new();
        let mut remaining = limit;
        for path in self.files()? {
            if remaining == 0 {
                break;
            }
            let mut file = File::open(path)?;
            let offset = file.metadata()?.len().saturating_sub(remaining as u64);
            file.seek(SeekFrom::Start(offset.saturating_sub(1)))?;
            if offset > 0 {
                let mut before = [0];
                file.read_exact(&mut before)?;
                let mut bytes = Vec::new();
                file.take(remaining as u64).read_to_end(&mut bytes)?;
                let start = if before == [b'\n'] {
                    0
                } else {
                    bytes
                        .iter()
                        .position(|&ch| ch == b'\n')
                        .map_or(bytes.len(), |i| i + 1)
                };
                parts.push(bytes.split_off(start));
                break;
            }
            let mut bytes = Vec::new();
            file.take(remaining as u64).read_to_end(&mut bytes)?;
            remaining -= bytes.len();
            parts.push(bytes);
        }
        Ok(parts.into_iter().rev().flatten().collect())
    }

    fn clear_files(&self) -> io::Result<()> {
        let _io = self.io.lock().unwrap();
        for path in self.files()? {
            remove_if_exists(&path)?;
        }
        Ok(())
    }
}

fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn legacy_file(name: &str) -> bool {
    name.strip_prefix("screenswitch.jsonl.")
        .is_some_and(|date| {
            date.len() == 10
                && date.bytes().enumerate().all(|(i, ch)| {
                    if i == 4 || i == 7 {
                        ch == b'-'
                    } else {
                        ch.is_ascii_digit()
                    }
                })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recording_is_lazy_and_clear_only_removes_local_diagnostics() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("logs");
        let log = Log {
            dir: dir.clone(),
            enabled: AtomicBool::new(false),
            io: Mutex::new(()),
        };
        log.append(b"disabled\n").unwrap();
        assert!(!dir.exists());
        log.enabled.store(true, Ordering::Release);
        log.append(b"enabled\n").unwrap();
        log.enabled.store(false, Ordering::Release);
        log.append(b"not logged\n").unwrap();
        fs::write(dir.join("screenswitch.jsonl.2026-12-04"), b"old\n").unwrap();
        fs::write(dir.join("other.txt"), b"keep").unwrap();
        assert_eq!(log.read_recent(EXPORT_LIMIT).unwrap(), b"old\nenabled\n");
        assert_eq!(log.read_recent(8).unwrap(), b"enabled\n");
        assert!(log.read_recent(7).unwrap().is_empty());
        log.clear_files().unwrap();
        assert_eq!(fs::read(dir.join("other.txt")).unwrap(), b"keep");
        assert!(log.read_recent(EXPORT_LIMIT).unwrap().is_empty());
    }

    #[test]
    fn subscriber_records_only_opted_in_app_events_as_json() {
        let tmp = tempfile::tempdir().unwrap();
        let log = Arc::new(Log {
            dir: tmp.path().join("logs"),
            enabled: AtomicBool::new(false),
            io: Mutex::new(()),
        });
        tracing::subscriber::with_default(subscriber(&log), || {
            let emit = || tracing::info!(target: "screenswitch", event = "test_event");
            emit();
            assert!(!log.dir.exists());
            log.enabled.store(true, Ordering::Release);
            emit();
            tracing::info!(target: "dependency", "not a ScreenSwitch event");
            log.enabled.store(false, Ordering::Release);
            emit();
        });
        let bytes = log.read_recent(EXPORT_LIMIT).unwrap();
        let line: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(line["fields"]["event"], "test_event");
    }

    #[test]
    fn combined_export_labels_both_sources_without_overwriting_live_logs() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("logs");
        fs::create_dir(&dir).unwrap();
        let path = tmp.path().join("export.log");
        save_export_file(&path, b"local\n", Some(b"peer\n"), &dir).unwrap();
        assert_eq!(
            fs::read(path).unwrap(),
            b"=== ScreenSwitch: local ===\nlocal\n\n=== ScreenSwitch: peer ===\npeer\n"
        );
        assert!(save_export_file(&dir.join(ACTIVE), b"local", None, &dir).is_err());
    }

    #[test]
    fn rotation_keeps_the_last_two_files_in_chronological_order() {
        let tmp = tempfile::tempdir().unwrap();
        let log = Log {
            dir: tmp.path().into(),
            enabled: AtomicBool::new(true),
            io: Mutex::new(()),
        };
        for byte in [b'a', b'b', b'c'] {
            let mut line = vec![byte; FILE_LIMIT as usize];
            *line.last_mut().unwrap() = b'\n';
            log.append(&line).unwrap();
        }
        let output = log.read_recent(EXPORT_LIMIT).unwrap();
        assert_eq!(output.len(), EXPORT_LIMIT);
        assert_eq!((output[0], output[FILE_LIMIT as usize]), (b'b', b'c'));
    }
}
