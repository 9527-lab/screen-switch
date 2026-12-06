//! Copy publishes a manifest, never file bodies or absolute paths. A paste
//! requests exactly the opaque IDs offered for this pairing and clipboard revision.
use super::{
    authorized, destination, native_paste, paste_overlay, Channel, CLIPBOARD, DEADLINE, PORT,
};
use crate::{commands::AppState, lan::PeerBinding};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};
use tauri::{AppHandle, Manager};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    task::spawn_blocking,
    time::timeout,
};
use uuid::Uuid;

pub(super) const REQUEST: u8 = 3;
pub(super) const OFFER: u8 = 4;
const MIME: &str = "application/x-screenswitch-file-list";
const CHUNK: usize = 32 * 1024;
const MAX_FILES: usize = 32;
pub(super) const MAX_BYTES: u64 = 20 * 1024 * 1024 * 1024;
const EAGER_IMAGE_BYTES: u64 = 25 * 1024 * 1024;
const IDLE: Duration = Duration::from_secs(30);
const OK: u8 = 1;
const UNAVAILABLE: u8 = 2;

pub(super) fn is_image_filename(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png"
                    | "jpg"
                    | "jpeg"
                    | "gif"
                    | "webp"
                    | "bmp"
                    | "tiff"
                    | "tif"
                    | "ico"
                    | "heic"
                    | "avif"
            )
        })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Entry {
    name: String,
    size: u64,
    transfer_id: Uuid,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Manifest {
    #[serde(rename = "type")]
    kind: String,
    content_type: String,
    files: Vec<Entry>,
}

impl Manifest {
    pub(super) fn new(files: Vec<Entry>) -> Self {
        Self {
            kind: "clipboard".into(),
            content_type: MIME.into(),
            files,
        }
    }

    pub(super) fn parse(bytes: &[u8]) -> Result<Self> {
        let offer: Self = serde_json::from_slice(bytes)?;
        ensure!(
            offer.kind == "clipboard" && offer.content_type == MIME,
            "unknown clipboard type"
        );
        if !offer.files.is_empty() {
            validate(&offer.files)?;
        }
        Ok(offer)
    }

    pub(super) fn bytes(&self) -> u64 {
        self.files.iter().map(|entry| entry.size).sum()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub(super) fn same_offer(&self, other: &Self) -> bool {
        self.files == other.files
    }

    pub(super) fn should_stage_eagerly(&self) -> bool {
        !self.files.is_empty()
            && self.bytes() <= EAGER_IMAGE_BYTES
            && self
                .files
                .iter()
                .all(|entry| is_image_filename(Path::new(&entry.name)))
    }

    fn ids(&self) -> Vec<Uuid> {
        self.files.iter().map(|file| file.transfer_id).collect()
    }
}

#[derive(Clone)]
pub(super) struct SourceFiles {
    pub(super) manifest: Manifest,
    paths: Vec<(PathBuf, Fingerprint)>,
}

#[derive(Clone, PartialEq, Eq)]
struct Fingerprint {
    size: u64,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    inode: (u64, u64),
}

impl Fingerprint {
    fn new(meta: &fs::Metadata) -> Result<Self> {
        ensure!(meta.is_file(), "not a regular file");
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
            ensure!(
                meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
                "not a regular file"
            );
        }
        Ok(Self {
            size: meta.len(),
            modified: meta.modified()?,
            #[cfg(unix)]
            inode: (meta.dev(), meta.ino()),
        })
    }
}

fn safe_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            (suffix.len() == 1 && suffix.as_bytes()[0].is_ascii_digit())
                || matches!(suffix, "¹" | "²" | "³")
        })
    });
    !name.is_empty()
        && name.len() <= 255
        && !name.ends_with(['.', ' '])
        && !reserved
        && !name
            .chars()
            .any(|c| c.is_control() || "/\\:<>\"|?*".contains(c))
}

fn validate(entries: &[Entry]) -> Result<()> {
    ensure!(
        (1..=MAX_FILES).contains(&entries.len()),
        "一次最多粘贴 32 个文件 / Up to 32 files per paste"
    );
    let mut names = HashSet::new();
    let mut ids = HashSet::new();
    let mut total = 0_u64;
    for entry in entries {
        ensure!(
            safe_name(&entry.name)
                && names.insert(entry.name.to_lowercase())
                && !entry.transfer_id.is_nil()
                && ids.insert(entry.transfer_id),
            "文件名不兼容或重复 / Incompatible or duplicate filename"
        );
        total = total
            .checked_add(entry.size)
            .filter(|size| *size <= MAX_BYTES)
            .context("文件总大小超过 20 GiB / Files exceed the 20 GiB limit")?;
    }
    Ok(())
}

// Called on copy: inspect only metadata, and never open the referenced files.
pub(super) fn inspect(paths: Vec<PathBuf>) -> Result<SourceFiles> {
    ensure!((1..=MAX_FILES).contains(&paths.len()), "invalid file count");
    let mut entries = Vec::with_capacity(paths.len());
    let mut source = Vec::with_capacity(paths.len());
    for path in paths {
        ensure!(path.is_absolute(), "not an absolute path");
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .context("invalid filename")?;
        let meta = Fingerprint::new(&path.symlink_metadata()?)?;
        entries.push(Entry {
            name: name.into(),
            size: meta.size,
            transfer_id: Uuid::new_v4(),
        });
        source.push((path, meta));
    }
    validate(&entries)?;
    Ok(SourceFiles {
        manifest: Manifest::new(entries),
        paths: source,
    })
}

fn open(source: SourceFiles) -> Result<Vec<(Entry, fs::File)>> {
    source
        .manifest
        .files
        .into_iter()
        .zip(source.paths)
        .map(|(entry, (path, fingerprint))| {
            ensure!(
                Fingerprint::new(&path.symlink_metadata()?)? == fingerprint,
                "file changed since copy"
            );
            let mut options = fs::OpenOptions::new();
            options.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
                options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
            }
            let file = options.open(path)?;
            ensure!(
                Fingerprint::new(&file.metadata()?)? == fingerprint,
                "file changed since copy"
            );
            Ok((entry, file))
        })
        .collect()
}

async fn still_authorized(state: &AppState, binding: &PeerBinding) -> bool {
    let store = state.store.lock().await;
    authorized(&state.lan, &store.value, binding, CLIPBOARD)
}

pub(super) async fn serve(
    state: &AppState,
    binding: &PeerBinding,
    channel: &mut Channel,
    payload: &[u8],
) -> Result<()> {
    let _slot = state
        .clipboard
        .sending_files
        .try_lock()
        .context("another file paste is active")?;
    ensure!(
        still_authorized(state, binding).await,
        "clipboard sharing disabled"
    );
    let ids: Vec<Uuid> = serde_json::from_slice(payload)?;
    let clipboard = state.clipboard.clone();
    let binding_copy = binding.clone();
    let prepared = timeout(
        IDLE,
        spawn_blocking(move || {
            let source = clipboard.source(&binding_copy).context("no current copy")?;
            ensure!(source.manifest.ids() == ids, "outdated file offer");
            open(source)
        }),
    )
    .await??;
    let Ok(files) = prepared else {
        tracing::info!(target: "screenswitch", event = "clipboard_file_send_unavailable", reason = "source_unavailable");
        return timeout(IDLE, channel.write(&[UNAVAILABLE])).await?;
    };
    // Recheck after opening files; a new clipboard revision could arrive during I/O.
    let clipboard = state.clipboard.clone();
    let binding_copy = binding.clone();
    let ids = files
        .iter()
        .map(|(entry, _)| entry.transfer_id)
        .collect::<Vec<_>>();
    if !spawn_blocking(move || {
        clipboard
            .source(&binding_copy)
            .is_some_and(|s| s.manifest.ids() == ids)
    })
    .await?
    {
        tracing::info!(target: "screenswitch", event = "clipboard_file_send_unavailable", reason = "offer_expired");
        return timeout(IDLE, channel.write(&[UNAVAILABLE])).await?;
    }
    transmit(channel, files, || still_authorized(state, binding)).await?;
    tracing::info!(target: "screenswitch", event = "clipboard_file_sent");
    Ok(())
}

async fn transmit<F: std::future::Future<Output = bool>>(
    channel: &mut Channel,
    files: Vec<(Entry, fs::File)>,
    allowed: impl Fn() -> F,
) -> Result<()> {
    let (entries, files): (Vec<_>, Vec<_>) = files.into_iter().unzip();
    validate(&entries)?;
    ensure!(allowed().await, "clipboard sharing was disabled");
    timeout(IDLE, channel.write(&[OK])).await??;
    let mut buffer = vec![0; CHUNK];
    for (entry, file) in entries.into_iter().zip(files) {
        let mut file = tokio::fs::File::from_std(file);
        let mut remaining = entry.size;
        while remaining > 0 {
            let count = remaining.min(CHUNK as u64) as usize;
            timeout(IDLE, file.read_exact(&mut buffer[..count])).await??;
            ensure!(allowed().await, "clipboard sharing was disabled");
            timeout(IDLE, channel.write(&buffer[..count])).await??;
            remaining -= count as u64;
        }
        ensure!(
            file.metadata().await?.len() == entry.size,
            "file changed during paste"
        );
    }
    ensure!(allowed().await, "clipboard sharing was disabled");
    timeout(IDLE, channel.write(&[OK])).await?
}

pub(super) async fn paste(app: AppHandle, intent: super::PasteIntent) -> Result<bool> {
    let state = app.state::<AppState>();
    let _slot = state
        .clipboard
        .pasting_files
        .try_lock()
        .map_err(|_| super::PasteBusy)?;
    let mut transfer = paste_overlay::Transfer::begin(&app, intent.manifest.bytes());
    let result = receive_and_paste(&app, &state, intent, &mut transfer).await;
    transfer.finish(&result);
    result
}

async fn receive_and_paste(
    app: &AppHandle,
    state: &AppState,
    intent: super::PasteIntent,
    transfer: &mut paste_overlay::Transfer<'_>,
) -> Result<bool> {
    let (binding, address) = destination(state, CLIPBOARD)
        .await
        .context("peer clipboard unavailable")?;
    ensure!(intent.pair == super::pair_id(&binding), "pairing changed");
    let clipboard = state.clipboard.clone();
    let bytes = intent.manifest.bytes();
    let staging = spawn_blocking(move || clipboard.staging_dir(bytes)).await??;
    let mut channel = timeout(DEADLINE, async {
        let stream = TcpStream::connect(SocketAddr::new(address.ip(), PORT)).await?;
        let _ = stream.set_nodelay(true);
        let mut channel = Channel::open(stream, &state.lan, &binding, true).await?;
        ensure!(
            still_authorized(state, &binding).await,
            "clipboard sharing disabled"
        );
        let mut request = vec![REQUEST];
        serde_json::to_writer(&mut request, &intent.manifest.ids())?;
        channel.write(&request).await?;
        Ok::<_, anyhow::Error>(channel)
    })
    .await??;
    let paths = receive(
        &mut channel,
        &intent.manifest,
        staging.path(),
        || still_authorized(state, &binding),
        |bytes| transfer.written(bytes),
    )
    .await?;
    transfer.finalize();
    let handle = app.clone();
    let (result, done) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let apply = || -> Result<bool> {
            let state = handle.state::<AppState>();
            let store = state
                .store
                .try_lock()
                .context("sharing state changed during paste")?;
            ensure!(
                authorized(&state.lan, &store.value, &binding, CLIPBOARD),
                "clipboard sharing disabled"
            );
            state.clipboard.publish(&intent, staging, &paths)?;
            Ok(native_paste::replay(&intent))
        };
        let _ = result.send(apply());
    })?;
    done.await?
}

/// Pre-stage small image file copies onto the native OS file-list clipboard so
/// pasting into chat input boxes, browsers, or folders works immediately on the
/// first shortcut press even without paste-interception permissions.
pub(super) async fn stage_eager(
    app: AppHandle,
    pair: super::PairId,
    stamp: u64,
    manifest: Manifest,
) -> Result<()> {
    let state = app.state::<AppState>();
    let _slot = state.clipboard.pasting_files.lock().await;
    if !state.clipboard.is_pending_offer(pair, stamp, &manifest) {
        return Ok(());
    }
    let (binding, address) = destination(&state, CLIPBOARD)
        .await
        .context("peer clipboard unavailable")?;
    ensure!(pair == super::pair_id(&binding), "pairing changed");
    let clipboard = state.clipboard.clone();
    let bytes = manifest.bytes();
    let staging = spawn_blocking(move || clipboard.staging_dir(bytes)).await??;
    let mut channel = timeout(DEADLINE, async {
        let stream = TcpStream::connect(SocketAddr::new(address.ip(), PORT)).await?;
        let _ = stream.set_nodelay(true);
        let mut channel = Channel::open(stream, &state.lan, &binding, true).await?;
        ensure!(
            still_authorized(&state, &binding).await,
            "clipboard sharing disabled"
        );
        let mut request = vec![REQUEST];
        serde_json::to_writer(&mut request, &manifest.ids())?;
        channel.write(&request).await?;
        Ok::<_, anyhow::Error>(channel)
    })
    .await??;
    let paths = receive(
        &mut channel,
        &manifest,
        staging.path(),
        || still_authorized(&state, &binding),
        |_| {},
    )
    .await?;
    let handle = app.clone();
    let (result, done) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let apply = || -> Result<()> {
            let state = handle.state::<AppState>();
            let store = state
                .store
                .try_lock()
                .context("sharing state changed during eager stage")?;
            ensure!(
                authorized(&state.lan, &store.value, &binding, CLIPBOARD),
                "clipboard sharing disabled"
            );
            state
                .clipboard
                .publish_eager(pair, stamp, &manifest, staging, &paths)
        };
        let _ = result.send(apply());
    })?;
    done.await?
}

async fn receive<F: std::future::Future<Output = bool>>(
    channel: &mut Channel,
    manifest: &Manifest,
    folder: &Path,
    allowed: impl Fn() -> F,
    mut written: impl FnMut(u64),
) -> Result<Vec<PathBuf>> {
    validate(&manifest.files)?;
    ensure!(
        timeout(IDLE, channel.read(1)).await?? == [OK],
        "source changed or files unavailable"
    );
    let mut paths = Vec::new();
    let mut bytes = 0;
    for entry in &manifest.files {
        let target = folder.join(&entry.name);
        // Private staging directory: no data is exposed on the clipboard until
        // the entire batch and its final authenticated acknowledgment arrive.
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .await?;
        let mut remaining = entry.size;
        while remaining > 0 {
            let count = remaining.min(CHUNK as u64) as usize;
            let buffer = timeout(IDLE, channel.read(count)).await??;
            ensure!(
                buffer.len() == count && allowed().await,
                "file transfer canceled"
            );
            timeout(IDLE, file.write_all(&buffer)).await??;
            remaining -= count as u64;
            bytes += count as u64;
            written(bytes);
        }
        file.flush().await?;
        paths.push(target);
    }
    ensure!(
        timeout(IDLE, channel.read(1)).await?? == [OK] && allowed().await,
        "file transfer did not complete"
    );
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_safe_leaf_names_and_bounded_manifests() {
        for name in [
            "",
            ".",
            "..",
            "../file",
            "a\\b",
            "a:/b",
            "a:hidden",
            "NUL.txt",
            "LPT¹.txt",
            "file.",
            "file ",
        ] {
            assert!(!safe_name(name), "{name}");
        }
        assert!(safe_name("文档 1.pdf"));
        assert!(validate(&[Entry {
            name: "large".into(),
            transfer_id: Uuid::new_v4(),
            size: MAX_BYTES + 1
        }])
        .is_err());
        assert!(validate(&[
            Entry {
                name: "a".into(),
                transfer_id: Uuid::new_v4(),
                size: 0
            },
            Entry {
                name: "A".into(),
                transfer_id: Uuid::new_v4(),
                size: 0
            }
        ])
        .is_err());
    }

    #[test]
    fn the_manifest_contains_only_opaque_ids_and_portable_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.txt");
        fs::write(&path, b"not sent on copy").unwrap();
        let first = inspect(vec![path.clone()]).unwrap();
        let second = inspect(vec![path.clone()]).unwrap();
        assert_ne!(first.manifest.ids(), second.manifest.ids());
        let json = serde_json::to_vec(&first.manifest).unwrap();
        let parsed = Manifest::parse(&json).unwrap();
        assert_eq!(parsed.files, first.manifest.files);
        assert!(!String::from_utf8(json)
            .unwrap()
            .contains(dir.path().to_str().unwrap()));
        fs::write(path, b"new file size").unwrap();
        assert!(open(first).is_err());
    }

    #[tokio::test]
    async fn streams_multiple_chunks_and_an_empty_file_after_request() {
        let source = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let bytes: Vec<_> = (0..CHUNK * 3 + 21).map(|i| (i % 251) as u8).collect();
        let path = source.path().join("sample.dat");
        let empty = source.path().join("empty");
        fs::write(&path, &bytes).unwrap();
        fs::write(&empty, []).unwrap();
        let source = inspect(vec![path, empty]).unwrap();
        let manifest = source.manifest.clone();
        let (mut a, mut b) = super::super::tests::connected_channels().await;
        let mut progress = Vec::new();
        let (sent, received) = tokio::join!(
            transmit(&mut a, open(source).unwrap(), || async { true }),
            receive(
                &mut b,
                &manifest,
                dest.path(),
                || async { true },
                |bytes| progress.push(bytes)
            )
        );
        sent.unwrap();
        assert_eq!(
            progress,
            [
                CHUNK as u64,
                (2 * CHUNK) as u64,
                (3 * CHUNK) as u64,
                bytes.len() as u64
            ]
        );
        let paths = received.unwrap();
        assert_eq!(fs::read(&paths[0]).unwrap(), bytes);
        assert_eq!(fs::read(&paths[1]).unwrap(), b"");
    }

    #[tokio::test]
    async fn zero_byte_batch_still_requires_final_acknowledgment() {
        let dest = tempfile::tempdir().unwrap();
        let (mut sender, mut receiver) = super::super::tests::connected_channels().await;
        let manifest = Manifest::new(vec![Entry {
            name: "empty".into(),
            transfer_id: Uuid::new_v4(),
            size: 0,
        }]);
        sender.write(&[OK]).await.unwrap();
        drop(sender);
        assert!(receive(
            &mut receiver,
            &manifest,
            dest.path(),
            || async { true },
            |_| {
                panic!("empty files must not report bytes written");
            }
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn interrupted_batch_is_not_returned_and_staging_is_removed() {
        let parent = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir_in(parent.path()).unwrap();
        let (mut sender, mut receiver) = super::super::tests::connected_channels().await;
        let manifest = Manifest::new(vec![Entry {
            name: "partial".into(),
            transfer_id: Uuid::new_v4(),
            size: CHUNK as u64 + 1,
        }]);
        sender.write(&[OK]).await.unwrap();
        sender.write(&vec![0; CHUNK]).await.unwrap();
        drop(sender);
        let mut progress = Vec::new();
        assert!(receive(
            &mut receiver,
            &manifest,
            stage.path(),
            || async { true },
            |bytes| progress.push(bytes)
        )
        .await
        .is_err());
        assert_eq!(progress, [CHUNK as u64]);
        drop(stage);
        assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
    }
}
