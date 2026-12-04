//! Opt-in JSON diagnostics. Only ScreenSwitch events are recorded.
use std::{
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{filter::filter_fn, layer::SubscriberExt, util::SubscriberInitExt, Layer};

static ENABLED: AtomicBool = AtomicBool::new(false);
pub const MAX_TAIL: usize = 24 * 1024;

pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Release);
}

pub fn init(log_dir: &Path, enabled: bool) -> anyhow::Result<WorkerGuard> {
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("screenswitch.jsonl")
        .max_log_files(7)
        .build(log_dir)?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .json()
                .with_ansi(false)
                .with_writer(writer)
                .with_filter(filter_fn(|meta| {
                    meta.target() == "screenswitch" && *meta.level() <= tracing::Level::INFO
                }))
                .with_filter(tracing_subscriber::filter::dynamic_filter_fn(|_, _| {
                    ENABLED.load(Ordering::Acquire)
                })),
        )
        .try_init()?;
    set_enabled(enabled);
    Ok(guard)
}

pub fn tail(directory: &Path) -> anyhow::Result<String> {
    let mut newest = None;
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let valid = name
            .strip_prefix("screenswitch.jsonl.")
            .is_some_and(|date| {
                date.len() == 10
                    && date.bytes().enumerate().all(|(i, ch)| {
                        if i == 4 || i == 7 {
                            ch == b'-'
                        } else {
                            ch.is_ascii_digit()
                        }
                    })
            });
        if valid
            && entry.file_type()?.is_file()
            && newest.as_ref().map_or(true, |(old, _)| &name > old)
        {
            newest = Some((name, entry.path()));
        }
    }
    let Some((_, path)) = newest else {
        return Ok(String::new());
    };
    let mut file = std::fs::File::open(path)?;
    let offset = file.metadata()?.len().saturating_sub(MAX_TAIL as u64);
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    file.take(MAX_TAIL as u64).read_to_end(&mut bytes)?;
    if offset != 0 {
        let start = bytes
            .iter()
            .position(|&ch| ch == b'\n')
            .map_or(bytes.len(), |i| i + 1);
        bytes.drain(..start);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
