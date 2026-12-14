//! Unified manifest, on-demand streaming, and verified cut-source deletion
//! for clipboard images, files, and recursive folder trees.
use super::{
    authorized, destination, image_clipboard, paste_overlay, Channel, CLIPBOARD, DEADLINE, PORT,
};
use crate::{commands::AppState, lan::PeerBinding};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs, io,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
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

pub(super) const FETCH: u8 = 3;
pub(super) const OFFER: u8 = 4;
const MIME: &str = "application/x-screenswitch-payload-v2";
const CHUNK: usize = 32 * 1024;
const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
const MAX_TOP_ITEMS: usize = 256;
const MAX_NODES: usize = 4096;
const MAX_DEPTH: usize = 32;
pub(super) const MAX_BYTES: u64 = 20 * 1024 * 1024 * 1024;
const IDLE: Duration = Duration::from_secs(30);
const OK: u8 = 1;
const UNAVAILABLE: u8 = 2;
const COMMIT_CUT: u8 = 3;

#[cfg_attr(not(windows), allow(dead_code))]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum TransferMode {
    Copy,
    Cut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum PayloadKind {
    Files,
    Image,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum TopKind {
    File,
    Dir,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TopItem {
    pub name: String,
    pub kind: TopKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(super) enum Node {
    Dir {
        #[serde(rename = "relPath")]
        rel_path: String,
    },
    File {
        #[serde(rename = "relPath")]
        rel_path: String,
        size: u64,
    },
}

impl Node {
    fn rel_path(&self) -> &str {
        match self {
            Self::Dir { rel_path } | Self::File { rel_path, .. } => rel_path,
        }
    }

    fn size(&self) -> u64 {
        match self {
            Self::Dir { .. } => 0,
            Self::File { size, .. } => *size,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Manifest {
    #[serde(rename = "type")]
    kind: String,
    content_type: String,
    pub offer_id: Uuid,
    pub mode: TransferMode,
    pub payload_kind: PayloadKind,
    pub top: Vec<TopItem>,
    pub nodes: Vec<Node>,
}

impl Manifest {
    pub(super) fn empty() -> Self {
        Self {
            kind: "clipboard".into(),
            content_type: MIME.into(),
            offer_id: Uuid::nil(),
            mode: TransferMode::Copy,
            payload_kind: PayloadKind::Files,
            top: Vec::new(),
            nodes: Vec::new(),
        }
    }

    fn new(
        offer_id: Uuid,
        mode: TransferMode,
        payload_kind: PayloadKind,
        top: Vec<TopItem>,
        nodes: Vec<Node>,
    ) -> Self {
        Self {
            kind: "clipboard".into(),
            content_type: MIME.into(),
            offer_id,
            mode,
            payload_kind,
            top,
            nodes,
        }
    }

    pub(super) fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(
            bytes.len() <= MAX_MANIFEST_BYTES,
            "clipboard manifest exceeds limit"
        );
        let offer: Self = serde_json::from_slice(bytes)?;
        ensure!(
            offer.kind == "clipboard" && offer.content_type == MIME,
            "unknown clipboard type"
        );
        if offer.top.is_empty() {
            ensure!(offer.nodes.is_empty(), "empty offer cannot carry nodes");
            return Ok(offer);
        }
        ensure!(!offer.offer_id.is_nil(), "missing offer_id");
        validate_tree(&offer.top, &offer.nodes, offer.payload_kind)?;
        Ok(offer)
    }

    pub(super) fn bytes(&self) -> u64 {
        self.nodes.iter().map(Node::size).sum()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.top.is_empty()
    }

    pub(super) fn file_count(&self) -> usize {
        self.nodes
            .iter()
            .filter(|node| matches!(node, Node::File { .. }))
            .count()
    }

    pub(super) fn mode_str(&self) -> &'static str {
        match self.mode {
            TransferMode::Copy => "copy",
            TransferMode::Cut => "cut",
        }
    }
}

#[derive(Clone)]
pub(super) enum SourcePayload {
    Image { manifest: Manifest, png: Arc<[u8]> },
    Paths(SourcePaths),
}

impl SourcePayload {
    pub(super) fn manifest(&self) -> &Manifest {
        match self {
            Self::Image { manifest, .. } => manifest,
            Self::Paths(paths) => &paths.manifest,
        }
    }
}

#[derive(Clone)]
pub(super) struct SourcePaths {
    pub(super) manifest: Manifest,
    files: Vec<SourceFile>,
    dirs: Vec<SourceDir>,
}

#[derive(Clone)]
struct SourceFile {
    abs_path: PathBuf,
    size: u64,
    fingerprint: Fingerprint,
}

#[derive(Clone)]
struct SourceDir {
    abs_path: PathBuf,
    identity: DirIdentity,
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
        ensure!(
            meta.is_file() && !meta.file_type().is_symlink(),
            "not a regular file"
        );
        reject_windows_reparse_point(meta)?;
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Self {
            size: meta.len(),
            modified: meta.modified()?,
            #[cfg(unix)]
            inode: (meta.dev(), meta.ino()),
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
struct DirIdentity {
    #[cfg(unix)]
    dev_ino: (u64, u64),
    #[cfg(windows)]
    attrs: u32,
}

impl DirIdentity {
    fn new(meta: &fs::Metadata) -> Result<Self> {
        ensure!(
            meta.is_dir() && !meta.file_type().is_symlink(),
            "not a regular directory"
        );
        reject_windows_reparse_point(meta)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Ok(Self {
                dev_ino: (meta.dev(), meta.ino()),
            })
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            Ok(Self {
                attrs: meta.file_attributes(),
            })
        }
        #[cfg(not(any(unix, windows)))]
        {
            Ok(Self {})
        }
    }
}

fn reject_windows_reparse_point(meta: &fs::Metadata) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        ensure!(
            meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "reparse point rejected"
        );
    }
    #[cfg(not(windows))]
    let _ = meta;
    Ok(())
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

fn validate_tree(top: &[TopItem], nodes: &[Node], payload_kind: PayloadKind) -> Result<()> {
    ensure!(
        (1..=MAX_TOP_ITEMS).contains(&top.len()),
        "clipboard top item count exceeds limit"
    );
    ensure!(
        (1..=MAX_NODES).contains(&nodes.len()),
        "clipboard node count exceeds limit"
    );

    let mut top_seen = HashSet::with_capacity(top.len());
    let mut expected_roots = HashSet::with_capacity(top.len());
    for item in top {
        ensure!(
            safe_name(&item.name) && top_seen.insert(item.name.to_ascii_lowercase()),
            "invalid or duplicate top-level item name"
        );
        expected_roots.insert((item.name.clone(), item.kind));
    }

    let mut seen_paths = HashSet::with_capacity(nodes.len());
    let mut dir_paths = HashSet::new();
    let mut matched_roots = HashSet::with_capacity(top.len());
    let mut total_bytes = 0_u64;

    for node in nodes {
        let rel = node.rel_path();
        ensure!(!rel.contains('\\'), "backslash forbidden in relPath");
        let segments: Vec<&str> = rel.split('/').collect();
        ensure!(
            (1..=MAX_DEPTH).contains(&segments.len()),
            "directory depth exceeds limit"
        );
        ensure!(
            segments.iter().all(|seg| safe_name(seg)),
            "unsafe path segment in relPath"
        );
        ensure!(
            seen_paths.insert(rel.to_ascii_lowercase()),
            "duplicate relPath"
        );

        if let Some((parent, _)) = rel.rsplit_once('/') {
            ensure!(
                dir_paths.contains(parent),
                "child appears before parent directory"
            );
        } else {
            let top_kind = match node {
                Node::Dir { .. } => TopKind::Dir,
                Node::File { .. } => TopKind::File,
            };
            let key = (rel.to_owned(), top_kind);
            ensure!(
                expected_roots.contains(&key) && matched_roots.insert(key),
                "root node does not match top items"
            );
        }

        match node {
            Node::Dir { rel_path } => {
                dir_paths.insert(rel_path.clone());
            }
            Node::File { size, .. } => {
                total_bytes = total_bytes
                    .checked_add(*size)
                    .filter(|total| *total <= MAX_BYTES)
                    .context("clipboard payload exceeds 20 GiB limit")?;
            }
        }
    }

    ensure!(
        matched_roots.len() == expected_roots.len(),
        "missing root nodes from manifest"
    );

    if payload_kind == PayloadKind::Image {
        ensure!(
            top.len() == 1
                && top[0].kind == TopKind::File
                && nodes.len() == 1
                && matches!(
                    &nodes[0],
                    Node::File { rel_path, size }
                        if rel_path == &top[0].name
                            && *size <= image_clipboard::MAX_PNG_BYTES as u64
                ),
            "invalid image manifest structure"
        );
    }

    Ok(())
}

fn format_clipboard_image_name() -> String {
    #[cfg(unix)]
    {
        let mut now = 0 as libc::time_t;
        unsafe { libc::time(&mut now) };
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        if !unsafe { libc::localtime_r(&now, &mut tm) }.is_null() {
            return format!(
                "Clipboard-{:04}{:02}{:02}-{:02}{:02}{:02}.png",
                tm.tm_year + 1900,
                tm.tm_mon + 1,
                tm.tm_mday,
                tm.tm_hour,
                tm.tm_min,
                tm.tm_sec
            );
        }
    }
    #[cfg(windows)]
    {
        let mut st: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut st) };
        return format!(
            "Clipboard-{:04}{:02}{:02}-{:02}{:02}{:02}.png",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
        );
    }
    #[allow(unreachable_code)]
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        format!("Clipboard-{secs}.png")
    }
}

pub(super) fn inspect_image(png: Vec<u8>) -> Result<SourcePayload> {
    ensure!(
        !png.is_empty() && png.len() <= image_clipboard::MAX_PNG_BYTES,
        "invalid clipboard PNG size"
    );
    let name = format_clipboard_image_name();
    let size = png.len() as u64;
    let top = vec![TopItem {
        name: name.clone(),
        kind: TopKind::File,
    }];
    let nodes = vec![Node::File {
        rel_path: name,
        size,
    }];
    validate_tree(&top, &nodes, PayloadKind::Image)?;
    Ok(SourcePayload::Image {
        manifest: Manifest::new(
            Uuid::new_v4(),
            TransferMode::Copy,
            PayloadKind::Image,
            top,
            nodes,
        ),
        png: Arc::from(png),
    })
}

struct WalkState {
    nodes: Vec<Node>,
    files: Vec<SourceFile>,
    dirs: Vec<SourceDir>,
    total_bytes: u64,
}

fn walk_dir(abs_dir: &Path, rel_dir: &str, depth: usize, state: &mut WalkState) -> Result<()> {
    ensure!(depth <= MAX_DEPTH, "directory depth exceeds limit");
    let mut children = Vec::new();
    for entry in fs::read_dir(abs_dir)? {
        let entry = entry?;
        let name_os = entry.file_name();
        let name = name_os.to_str().context("non-UTF8 filename")?.to_owned();
        if name == ".DS_Store" {
            continue;
        }
        children.push((name, entry.path()));
    }
    children.sort_by(|a, b| a.0.cmp(&b.0));

    for (name, child_abs) in children {
        ensure!(safe_name(&name), "unsafe filename inside folder");
        ensure!(state.nodes.len() < MAX_NODES, "too many items in folder");
        let meta = fs::symlink_metadata(&child_abs)?;
        reject_windows_reparse_point(&meta)?;
        ensure!(!meta.file_type().is_symlink(), "symlink rejected");
        let rel_path = format!("{rel_dir}/{name}");

        if meta.is_dir() {
            let identity = DirIdentity::new(&meta)?;
            state.nodes.push(Node::Dir {
                rel_path: rel_path.clone(),
            });
            state.dirs.push(SourceDir {
                abs_path: child_abs.clone(),
                identity,
            });
            walk_dir(&child_abs, &rel_path, depth + 1, state)?;
        } else {
            let fp = Fingerprint::new(&meta)?;
            state.total_bytes = state
                .total_bytes
                .checked_add(fp.size)
                .filter(|total| *total <= MAX_BYTES)
                .context("folder exceeds 20 GiB limit")?;
            state.nodes.push(Node::File {
                rel_path,
                size: fp.size,
            });
            state.files.push(SourceFile {
                abs_path: child_abs,
                size: fp.size,
                fingerprint: fp,
            });
        }
    }
    Ok(())
}

// Inspects metadata only and walks folders synchronously on copy without opening
// regular file contents until the peer actually requests the payload.
pub(super) fn inspect_paths(paths: Vec<PathBuf>, mode: TransferMode) -> Result<SourcePayload> {
    ensure!(
        (1..=MAX_TOP_ITEMS).contains(&paths.len()),
        "invalid item count"
    );
    let mut top = Vec::with_capacity(paths.len());
    let mut state = WalkState {
        nodes: Vec::with_capacity(paths.len()),
        files: Vec::new(),
        dirs: Vec::new(),
        total_bytes: 0,
    };

    for abs_path in paths {
        ensure!(abs_path.is_absolute(), "not an absolute path");
        let name = abs_path
            .file_name()
            .and_then(|n| n.to_str())
            .context("invalid filename")?
            .to_owned();
        ensure!(safe_name(&name), "unsafe top-level filename");
        ensure!(state.nodes.len() < MAX_NODES, "node limit exceeded");

        let meta = fs::symlink_metadata(&abs_path)?;
        reject_windows_reparse_point(&meta)?;
        ensure!(!meta.file_type().is_symlink(), "symlink rejected");

        if meta.is_dir() {
            let identity = DirIdentity::new(&meta)?;
            top.push(TopItem {
                name: name.clone(),
                kind: TopKind::Dir,
            });
            state.nodes.push(Node::Dir {
                rel_path: name.clone(),
            });
            state.dirs.push(SourceDir {
                abs_path: abs_path.clone(),
                identity,
            });
            walk_dir(&abs_path, &name, 1, &mut state)?;
        } else {
            let fp = Fingerprint::new(&meta)?;
            state.total_bytes = state
                .total_bytes
                .checked_add(fp.size)
                .filter(|total| *total <= MAX_BYTES)
                .context("files exceed 20 GiB limit")?;
            top.push(TopItem {
                name: name.clone(),
                kind: TopKind::File,
            });
            state.nodes.push(Node::File {
                rel_path: name,
                size: fp.size,
            });
            state.files.push(SourceFile {
                abs_path,
                size: fp.size,
                fingerprint: fp,
            });
        }
    }

    validate_tree(&top, &state.nodes, PayloadKind::Files)?;
    Ok(SourcePayload::Paths(SourcePaths {
        manifest: Manifest::new(Uuid::new_v4(), mode, PayloadKind::Files, top, state.nodes),
        files: state.files,
        dirs: state.dirs,
    }))
}

fn open_source_files(source: &SourcePaths) -> Result<Vec<(u64, fs::File)>> {
    source
        .files
        .iter()
        .map(|sf| {
            ensure!(
                Fingerprint::new(&fs::symlink_metadata(&sf.abs_path)?)? == sf.fingerprint,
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
            let file = options.open(&sf.abs_path)?;
            ensure!(
                Fingerprint::new(&file.metadata()?)? == sf.fingerprint,
                "file changed since copy"
            );
            Ok((sf.size, file))
        })
        .collect()
}

fn delete_cut_sources(source: SourcePaths) -> Result<()> {
    for sf in &source.files {
        let Ok(meta) = fs::symlink_metadata(&sf.abs_path) else {
            continue;
        };
        if Fingerprint::new(&meta).is_ok_and(|fp| fp == sf.fingerprint) {
            let _ = fs::remove_file(&sf.abs_path);
        }
    }
    for sd in source.dirs.iter().rev() {
        let Ok(meta) = fs::symlink_metadata(&sd.abs_path) else {
            continue;
        };
        if !DirIdentity::new(&meta).is_ok_and(|id| id == sd.identity) {
            continue;
        }
        match fs::remove_dir(&sd.abs_path) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::DirectoryNotEmpty => {
                #[cfg(target_os = "macos")]
                {
                    let ds_store = sd.abs_path.join(".DS_Store");
                    if let Ok(entries) = fs::read_dir(&sd.abs_path) {
                        let names: Vec<_> = entries
                            .filter_map(|e| e.ok().map(|e| e.file_name()))
                            .collect();
                        if names.len() == 1 && names[0] == ".DS_Store" {
                            if let Ok(ds_meta) = fs::symlink_metadata(&ds_store) {
                                if ds_meta.is_file() && !ds_meta.file_type().is_symlink() {
                                    let _ = fs::remove_file(&ds_store);
                                    let _ = fs::remove_dir(&sd.abs_path);
                                }
                            }
                        }
                    }
                }
            }
            Err(_) => {}
        }
    }
    Ok(())
}

async fn still_authorized(state: &AppState, binding: &PeerBinding) -> bool {
    let store = state.store.lock().await;
    authorized(&state.lan, &store.value, binding, CLIPBOARD)
}

pub(super) async fn send_offer(
    state: &AppState,
    binding: &PeerBinding,
    address: SocketAddr,
    manifest: &Manifest,
) -> Result<()> {
    let bytes = serde_json::to_vec(manifest)?;
    ensure!(
        bytes.len() <= MAX_MANIFEST_BYTES,
        "clipboard manifest exceeds limit"
    );
    let mut channel = timeout(DEADLINE, async {
        let stream = TcpStream::connect(SocketAddr::new(address.ip(), PORT)).await?;
        let _ = stream.set_nodelay(true);
        let mut channel = Channel::open(stream, &state.lan, binding, true).await?;
        ensure!(
            still_authorized(state, binding).await,
            "clipboard sharing disabled"
        );
        let mut header = Vec::with_capacity(5);
        header.push(OFFER);
        header.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        channel.write(&header).await?;
        Ok::<_, anyhow::Error>(channel)
    })
    .await??;

    for chunk in bytes.chunks(CHUNK) {
        ensure!(
            still_authorized(state, binding).await,
            "clipboard sharing disabled"
        );
        timeout(IDLE, channel.write(chunk)).await??;
    }
    let ack = timeout(DEADLINE, channel.read(1)).await??;
    ensure!(ack == [1], "peer rejected clipboard offer");
    Ok(())
}

pub(super) async fn read_offer(
    state: &AppState,
    binding: &PeerBinding,
    channel: &mut Channel,
    header_payload: &[u8],
) -> Result<Manifest> {
    ensure!(header_payload.len() == 4, "invalid offer header");
    let total = u32::from_be_bytes(header_payload.try_into()?) as usize;
    ensure!(total <= MAX_MANIFEST_BYTES, "clipboard offer exceeds limit");
    let mut json = Vec::with_capacity(total);
    while json.len() < total {
        ensure!(
            still_authorized(state, binding).await,
            "clipboard sharing disabled"
        );
        let want = (total - json.len()).min(CHUNK);
        let chunk = timeout(IDLE, channel.read(want)).await??;
        ensure!(chunk.len() == want, "unexpected offer chunk size");
        json.extend_from_slice(&chunk);
    }
    Manifest::parse(&json)
}

pub(super) async fn serve_fetch(
    state: &AppState,
    binding: &PeerBinding,
    channel: &mut Channel,
    payload: &[u8],
) -> Result<()> {
    let _slot = state
        .clipboard
        .sending_files
        .try_lock()
        .context("another file transfer is active")?;
    ensure!(
        still_authorized(state, binding).await,
        "clipboard sharing disabled"
    );
    let id_bytes: [u8; 16] = payload.try_into().context("invalid offer_id")?;
    let offer_id = Uuid::from_bytes(id_bytes);
    ensure!(!offer_id.is_nil(), "nil offer_id");

    let clipboard = state.clipboard.clone();
    let binding_copy = binding.clone();
    enum PreparedSource {
        Image(Arc<[u8]>),
        Files(Vec<(u64, fs::File)>),
    }
    enum SourceOpenError {
        NoMatchingOffer,
        SourceOpenFailed,
    }
    let prepared = timeout(
        IDLE,
        spawn_blocking(move || -> Result<PreparedSource, SourceOpenError> {
            let Some(source) = clipboard.source(&binding_copy, offer_id) else {
                return Err(SourceOpenError::NoMatchingOffer);
            };
            match source {
                SourcePayload::Image { png, .. } => Ok(PreparedSource::Image(png)),
                SourcePayload::Paths(paths) => open_source_files(&paths)
                    .map(PreparedSource::Files)
                    .map_err(|_| SourceOpenError::SourceOpenFailed),
            }
        }),
    )
    .await??;

    let prepared = match prepared {
        Ok(prepared) => prepared,
        Err(reason) => {
            let reason = match reason {
                SourceOpenError::NoMatchingOffer => "no_matching_offer",
                SourceOpenError::SourceOpenFailed => "source_open_failed",
            };
            tracing::info!(
                target: "screenswitch",
                event = "clipboard_file_send_unavailable",
                reason
            );
            return timeout(IDLE, channel.write(&[UNAVAILABLE])).await?;
        }
    };

    let clipboard = state.clipboard.clone();
    let binding_copy = binding.clone();
    let Some((mode, total_bytes)) = spawn_blocking(move || {
        clipboard
            .source(&binding_copy, offer_id)
            .map(|src| (src.manifest().mode, src.manifest().bytes()))
    })
    .await?
    else {
        tracing::info!(target: "screenswitch", event = "clipboard_file_send_unavailable", reason = "offer_expired");
        return timeout(IDLE, channel.write(&[UNAVAILABLE])).await?;
    };

    match prepared {
        PreparedSource::Image(png) => {
            transmit_bytes(channel, &png, || still_authorized(state, binding)).await?;
        }
        PreparedSource::Files(files) => {
            transmit_files(channel, files, || still_authorized(state, binding)).await?;
        }
    }

    if mode == TransferMode::Cut {
        if let Ok(Ok(frame)) = timeout(DEADLINE, channel.read(1)).await {
            if frame == [COMMIT_CUT] && still_authorized(state, binding).await {
                let clipboard = state.clipboard.clone();
                let binding_copy = binding.clone();
                let deleted = spawn_blocking(move || {
                    if let Some(SourcePayload::Paths(paths)) =
                        clipboard.consume_cut_source(&binding_copy, offer_id)
                    {
                        delete_cut_sources(paths)?;
                        Ok::<_, anyhow::Error>(true)
                    } else {
                        Ok(false)
                    }
                })
                .await??;
                if deleted {
                    tracing::info!(target: "screenswitch", event = "clipboard_cut_sources_deleted");
                    let _ = timeout(DEADLINE, channel.write(&[OK])).await;
                }
            }
        }
    }

    tracing::info!(target: "screenswitch", event = "clipboard_file_sent", bytes = total_bytes);
    Ok(())
}

async fn transmit_bytes<F: std::future::Future<Output = bool>>(
    channel: &mut Channel,
    bytes: &[u8],
    allowed: impl Fn() -> F,
) -> Result<()> {
    ensure!(allowed().await, "clipboard sharing was disabled");
    timeout(IDLE, channel.write(&[OK])).await??;
    for chunk in bytes.chunks(CHUNK) {
        ensure!(allowed().await, "clipboard sharing was disabled");
        timeout(IDLE, channel.write(chunk)).await??;
    }
    ensure!(allowed().await, "clipboard sharing was disabled");
    timeout(IDLE, channel.write(&[OK])).await?
}

async fn transmit_files<F: std::future::Future<Output = bool>>(
    channel: &mut Channel,
    files: Vec<(u64, fs::File)>,
    allowed: impl Fn() -> F,
) -> Result<()> {
    ensure!(allowed().await, "clipboard sharing was disabled");
    timeout(IDLE, channel.write(&[OK])).await??;
    let mut buffer = vec![0; CHUNK];
    for (size, file) in files {
        let mut file = tokio::fs::File::from_std(file);
        let mut remaining = size;
        while remaining > 0 {
            let count = remaining.min(CHUNK as u64) as usize;
            timeout(IDLE, file.read_exact(&mut buffer[..count])).await??;
            ensure!(allowed().await, "clipboard sharing was disabled");
            timeout(IDLE, channel.write(&buffer[..count])).await??;
            remaining -= count as u64;
        }
        ensure!(
            file.metadata().await?.len() == size,
            "file changed during paste"
        );
    }
    ensure!(allowed().await, "clipboard sharing was disabled");
    timeout(IDLE, channel.write(&[OK])).await?
}

pub(super) struct ResolvedBatch {
    pub stage_root: PathBuf,
}

pub(super) async fn fetch_to_staging(
    app: AppHandle,
    pair: super::PairId,
    manifest: Manifest,
) -> Result<ResolvedBatch> {
    let state = app.state::<AppState>();
    let _slot = state.clipboard.pasting_files.lock().await;
    let mut transfer = paste_overlay::Transfer::begin(&app, manifest.bytes());
    let result = receive_and_stage(&app, &state, pair, &manifest, &mut transfer).await;
    transfer.finish(result.is_ok());
    result
}

async fn receive_and_stage(
    _app: &AppHandle,
    state: &AppState,
    pair: super::PairId,
    manifest: &Manifest,
    transfer: &mut paste_overlay::Transfer<'_>,
) -> Result<ResolvedBatch> {
    let (binding, address) = destination(state, CLIPBOARD)
        .await
        .context("peer clipboard unavailable")?;
    ensure!(pair == super::pair_id(&binding), "pairing changed");
    let clipboard = state.clipboard.clone();
    let total_bytes = manifest.bytes();
    let staging = spawn_blocking(move || clipboard.staging_dir(total_bytes)).await??;

    let mut channel = timeout(DEADLINE, async {
        let stream = TcpStream::connect(SocketAddr::new(address.ip(), PORT)).await?;
        let _ = stream.set_nodelay(true);
        let mut channel = Channel::open(stream, &state.lan, &binding, true).await?;
        ensure!(
            still_authorized(state, &binding).await,
            "clipboard sharing disabled"
        );
        let mut request = Vec::with_capacity(17);
        request.push(FETCH);
        request.extend_from_slice(manifest.offer_id.as_bytes());
        channel.write(&request).await?;
        Ok::<_, anyhow::Error>(channel)
    })
    .await??;

    receive_tree(
        &mut channel,
        manifest,
        staging.path(),
        || still_authorized(state, &binding),
        |written| transfer.written(written),
    )
    .await?;

    transfer.finalize();

    if manifest.mode == TransferMode::Cut {
        let _ = timeout(DEADLINE, async {
            channel.write(&[COMMIT_CUT]).await?;
            let _ = channel.read(1).await;
            Ok::<_, anyhow::Error>(())
        })
        .await;
    }

    let stage_root = staging.path().to_path_buf();
    let top_paths: Vec<PathBuf> = manifest
        .top
        .iter()
        .map(|item| stage_root.join(&item.name))
        .collect();
    let pixel_hash = if manifest.payload_kind == PayloadKind::Image && top_paths.len() == 1 {
        let path = top_paths[0].clone();
        spawn_blocking(move || {
            let png = fs::read(&path).ok()?;
            image_clipboard::decode_png(&png).ok().map(|d| d.pixel_hash)
        })
        .await?
    } else {
        None
    };

    state.clipboard.record_staged(
        pair,
        staging,
        &top_paths,
        total_bytes,
        manifest.mode,
        pixel_hash,
    );

    Ok(ResolvedBatch { stage_root })
}

async fn receive_tree<F: std::future::Future<Output = bool>>(
    channel: &mut Channel,
    manifest: &Manifest,
    folder: &Path,
    allowed: impl Fn() -> F,
    mut written: impl FnMut(u64),
) -> Result<()> {
    validate_tree(&manifest.top, &manifest.nodes, manifest.payload_kind)?;
    ensure!(
        timeout(IDLE, channel.read(1)).await?? == [OK],
        "source changed or files unavailable"
    );

    let mut bytes = 0_u64;
    let expected_files = manifest.file_count();
    let mut received_files = 0_usize;

    for node in &manifest.nodes {
        let mut target = folder.to_path_buf();
        for seg in node.rel_path().split('/') {
            target.push(seg);
        }
        match node {
            Node::Dir { .. } => {
                tokio::fs::create_dir(&target).await?;
            }
            Node::File { size, .. } => {
                received_files += 1;
                let mut file = tokio::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)
                    .await?;
                let mut remaining = *size;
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
            }
        }
    }

    ensure!(received_files == expected_files, "incomplete file tree");
    ensure!(
        timeout(IDLE, channel.read(1)).await?? == [OK] && allowed().await,
        "file transfer did not complete"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_safe_names_and_valid_trees() {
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

        let oversize = validate_tree(
            &[TopItem {
                name: "large".into(),
                kind: TopKind::File,
            }],
            &[Node::File {
                rel_path: "large".into(),
                size: MAX_BYTES + 1,
            }],
            PayloadKind::Files,
        );
        assert!(oversize.is_err());

        let collision = validate_tree(
            &[
                TopItem {
                    name: "a".into(),
                    kind: TopKind::File,
                },
                TopItem {
                    name: "A".into(),
                    kind: TopKind::File,
                },
            ],
            &[
                Node::File {
                    rel_path: "a".into(),
                    size: 0,
                },
                Node::File {
                    rel_path: "A".into(),
                    size: 0,
                },
            ],
            PayloadKind::Files,
        );
        assert!(collision.is_err());

        let orphan = validate_tree(
            &[TopItem {
                name: "dir".into(),
                kind: TopKind::Dir,
            }],
            &[Node::File {
                rel_path: "dir/child.txt".into(),
                size: 1,
            }],
            PayloadKind::Files,
        );
        assert!(orphan.is_err());
    }

    #[test]
    fn inspects_recursive_folders_empty_dirs_and_rejects_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let root_folder = dir.path().join("Project");
        let empty_sub = root_folder.join("Empty");
        let nested = root_folder.join("Sub/Deep");
        fs::create_dir_all(&empty_sub).unwrap();
        fs::create_dir_all(&nested).unwrap();
        fs::write(root_folder.join(".DS_Store"), b"ignored").unwrap();
        fs::write(nested.join("hello.txt"), b"hello").unwrap();
        let standalone = dir.path().join("note.txt");
        fs::write(&standalone, b"note").unwrap();

        let payload = inspect_paths(vec![root_folder, standalone], TransferMode::Copy).unwrap();
        let manifest = payload.manifest().clone();
        assert_eq!(manifest.top.len(), 2);
        assert_eq!(manifest.bytes(), 9);
        assert!(manifest.nodes.iter().any(|n| n
            == &Node::Dir {
                rel_path: "Project/Empty".into()
            }));
        assert!(manifest.nodes.iter().any(|n| n
            == &Node::File {
                rel_path: "Project/Sub/Deep/hello.txt".into(),
                size: 5
            }));
        assert!(!manifest
            .nodes
            .iter()
            .any(|n| n.rel_path().ends_with(".DS_Store")));

        let json = serde_json::to_vec(&manifest).unwrap();
        assert!(!String::from_utf8(json.clone())
            .unwrap()
            .contains(dir.path().to_str().unwrap()));
        let parsed = Manifest::parse(&json).unwrap();
        assert_eq!(parsed, manifest);

        #[cfg(unix)]
        {
            let link = dir.path().join("link.txt");
            std::os::unix::fs::symlink(dir.path().join("note.txt"), &link).unwrap();
            assert!(inspect_paths(vec![link], TransferMode::Copy).is_err());
        }
    }

    #[tokio::test]
    async fn streams_folder_tree_and_synthesized_image_over_noise() {
        let source_root = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let folder = source_root.path().join("Bundle");
        fs::create_dir_all(folder.join("EmptyDir")).unwrap();
        fs::create_dir_all(folder.join("Assets")).unwrap();
        let payload_bytes: Vec<u8> = (0..CHUNK * 2 + 19).map(|i| (i % 251) as u8).collect();
        fs::write(folder.join("Assets/blob.bin"), &payload_bytes).unwrap();
        fs::write(folder.join("empty.txt"), []).unwrap();

        let source = inspect_paths(vec![folder], TransferMode::Copy).unwrap();
        let manifest = source.manifest().clone();
        let SourcePayload::Paths(paths) = source else {
            panic!("expected path payload");
        };
        let files = open_source_files(&paths).unwrap();
        let (mut a, mut b) = super::super::tests::connected_channels().await;
        let mut progress = Vec::new();
        let (sent, received) = tokio::join!(
            transmit_files(&mut a, files, || async { true }),
            receive_tree(
                &mut b,
                &manifest,
                dest.path(),
                || async { true },
                |bytes| progress.push(bytes)
            )
        );
        sent.unwrap();
        received.unwrap();
        assert!(dest.path().join("Bundle/EmptyDir").is_dir());
        assert_eq!(
            fs::read(dest.path().join("Bundle/Assets/blob.bin")).unwrap(),
            payload_bytes
        );
        assert_eq!(fs::read(dest.path().join("Bundle/empty.txt")).unwrap(), b"");
        assert_eq!(
            progress,
            [CHUNK as u64, (2 * CHUNK) as u64, payload_bytes.len() as u64]
        );

        let png = image_clipboard::encode_rgba_png(1, 1, &[255, 0, 0, 255]).unwrap();
        let img_source = inspect_image(png.clone()).unwrap();
        let img_manifest = img_source.manifest().clone();
        assert_eq!(img_manifest.payload_kind, PayloadKind::Image);
        let SourcePayload::Image { png: img_bytes, .. } = img_source else {
            panic!("expected image payload");
        };
        let img_dest = tempfile::tempdir().unwrap();
        let (mut c, mut d) = super::super::tests::connected_channels().await;
        let (sent_img, recv_img) = tokio::join!(
            transmit_bytes(&mut c, &img_bytes, || async { true }),
            receive_tree(
                &mut d,
                &img_manifest,
                img_dest.path(),
                || async { true },
                |_| {}
            )
        );
        sent_img.unwrap();
        recv_img.unwrap();
        assert_eq!(
            fs::read(img_dest.path().join(&img_manifest.top[0].name)).unwrap(),
            png
        );
    }

    #[test]
    fn cut_deletes_verified_tree_and_preserves_modified_or_new_files() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("CutMe");
        let unchanged_sub = folder.join("Sub");
        fs::create_dir_all(&unchanged_sub).unwrap();
        let deleted_file = unchanged_sub.join("ok.txt");
        let modified_file = folder.join("edited.txt");
        fs::write(&deleted_file, b"cut content").unwrap();
        fs::write(&modified_file, b"original").unwrap();

        let SourcePayload::Paths(paths) =
            inspect_paths(vec![folder.clone()], TransferMode::Cut).unwrap()
        else {
            panic!("expected path payload");
        };

        // Simulate user modifying one file and adding a new file after pressing Cut.
        fs::write(&modified_file, b"edited after cut").unwrap();
        let extra_file = folder.join("new.txt");
        fs::write(&extra_file, b"keep me").unwrap();

        delete_cut_sources(paths).unwrap();
        assert!(!deleted_file.exists());
        assert!(!unchanged_sub.exists());
        assert!(modified_file.exists());
        assert!(extra_file.exists());
        assert!(folder.exists());
    }

    #[tokio::test]
    async fn interrupted_batch_fails_and_staging_is_removed() {
        let parent = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir_in(parent.path()).unwrap();
        let (mut sender, mut receiver) = super::super::tests::connected_channels().await;
        let manifest = Manifest::new(
            Uuid::new_v4(),
            TransferMode::Cut,
            PayloadKind::Files,
            vec![TopItem {
                name: "partial".into(),
                kind: TopKind::File,
            }],
            vec![Node::File {
                rel_path: "partial".into(),
                size: CHUNK as u64 + 1,
            }],
        );
        sender.write(&[OK]).await.unwrap();
        sender.write(&vec![0; CHUNK]).await.unwrap();
        drop(sender);
        let mut progress = Vec::new();
        assert!(receive_tree(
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
