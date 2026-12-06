//! Paired-device data plane. Noise encrypts each connection; both parties sign
//! its fresh transcript with the device key already trusted by the pairing.
mod files;
mod image_clipboard;
mod native_paste;
pub(crate) mod paste_overlay;

use crate::{
    commands::AppState,
    device::DeviceIdentity,
    lan::{Lan, PeerBinding},
    store::SharingSettings,
};
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    net::{Ipv4Addr, SocketAddr},
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    time::timeout,
};
use uuid::Uuid;

pub(crate) const PORT: u16 = 48221;
const CLIPBOARD: u8 = 1;
const DIAGNOSTICS: u8 = 2;
const IMAGE_CLIPBOARD: u8 = 5;
const EXPORT_REQUEST: &[u8] = b"export-v1";
const EXPORT_CHUNK: usize = MAX_WIRE - 16 - 1;
const IMAGE_CHUNK: usize = 32 * 1024;
const MAX_CLIPBOARD: usize = 44 * 1024;
const MAX_WIRE: usize = 49 * 1024;
const DEADLINE: Duration = Duration::from_secs(4);
const IMAGE_IDLE: Duration = Duration::from_secs(20);

type PairId = (Uuid, Option<Uuid>);
fn pair_id(binding: &PeerBinding) -> PairId {
    (binding.peer.id, binding.pairing_id)
}

#[derive(Default)]
pub struct Clipboard {
    contents: Mutex<Contents>,
    hook_ready: AtomicU8,
    sending_files: tokio::sync::Mutex<()>,
    pasting_files: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct Contents {
    seen: Option<(PairId, u64)>,
    last_hash: Option<(PairId, [u8; 32])>,
    source: Option<files::SourceFiles>,
    pending: Option<files::Manifest>,
    // Native file-list consumers may read paths asynchronously after Paste.
    // Keep a bounded number of batches alive; never recycle an active batch.
    cache: VecDeque<StagedFiles>,
}

struct StagedFiles {
    revision: Option<u64>,
    created: Instant,
    bytes: u64,
    _dir: tempfile::TempDir,
}

struct PasteIntent {
    pair: PairId,
    stamp: u64,
    manifest: files::Manifest,
    target: native_paste::Target,
}

enum Changed {
    Text(String),
    Image(Vec<u8>),
    Files(files::Manifest),
}

fn hash_text(text: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"screenswitch-text-v1:");
    for chunk in text.split("\r\n") {
        hasher.update(chunk.as_bytes());
        hasher.update(b"\n");
    }
    hasher.finalize().into()
}

fn hash_paths(paths: &[std::path::PathBuf]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"screenswitch-files-v1:");
    for path in paths {
        hasher.update(path.to_string_lossy().as_bytes());
        hasher.update(b"\0");
        if let Ok(meta) = path.metadata() {
            hasher.update(meta.len().to_le_bytes());
        }
    }
    hasher.finalize().into()
}

fn is_staged_temp_file(path: &std::path::Path) -> bool {
    path.components().any(|comp| {
        comp.as_os_str()
            .to_str()
            .is_some_and(|name| name.starts_with("screenswitch-paste-"))
    })
}

impl Clipboard {
    pub(crate) fn file_paste_ready(&self) -> Option<bool> {
        match self.hook_ready.load(Ordering::Acquire) {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        }
    }

    // Drop expired batches off the UI thread and outside the contents lock.
    fn prune_staging(&self) {
        let revision = native_paste::stamp();
        let mut expired = Vec::new();
        let mut contents = self.contents.lock().unwrap();
        let mut cache = std::mem::take(&mut contents.cache);
        while let Some(batch) = cache.pop_front() {
            if batch.revision == revision || batch.created.elapsed() < Duration::from_secs(600) {
                contents.cache.push_back(batch);
            } else {
                expired.push(batch);
            }
        }
        drop(contents);
        drop(expired);
    }

    fn observe(&self, binding: Option<&PeerBinding>) -> anyhow::Result<Option<Changed>> {
        let mut contents = self.contents.lock().unwrap();
        let Some(pair) = binding.map(pair_id) else {
            contents.seen = None;
            contents.last_hash = None;
            contents.source = None;
            contents.pending = None;
            return Ok(None);
        };
        let Some(stamp) = native_paste::stamp() else {
            return Ok(None);
        };
        let previous = contents.seen;
        if previous == Some((pair, stamp)) {
            return Ok(None);
        }
        if previous.map(|(id, _)| id) != Some(pair) {
            contents.seen = Some((pair, stamp));
            contents.last_hash = None;
            contents.source = None;
            contents.pending = None;
            return Ok(None);
        }
        let prev_hash = contents
            .last_hash
            .filter(|(id, _)| *id == pair)
            .map(|(_, hash)| hash);
        drop(contents);

        let mut clipboard = arboard::Clipboard::new()?;
        let file_probe = match clipboard.get().file_list() {
            Ok(paths) if !paths.is_empty() => {
                if paths.iter().all(|p| is_staged_temp_file(p)) {
                    let mut contents = self.contents.lock().unwrap();
                    if contents.seen == previous {
                        contents.seen = Some((pair, stamp));
                    }
                    return Ok(None);
                }
                let hash = hash_paths(&paths);
                files::inspect(paths).ok().map(|source| {
                    (
                        Changed::Files(source.manifest.clone()),
                        Some(source),
                        Some(hash),
                    )
                })
            }
            Ok(_) | Err(arboard::Error::ContentNotAvailable) => None,
            Err(error) => return Err(error.into()),
        };

        let probe = if file_probe.is_some() {
            file_probe
        } else {
            let text_opt = match clipboard.get_text() {
                Ok(text) => Some(text),
                Err(arboard::Error::ContentNotAvailable) => None,
                Err(error) => return Err(error.into()),
            };
            let is_tsv_table = text_opt.as_ref().is_some_and(|t| t.contains('\t'));
            let image_opt = if !is_tsv_table {
                image_clipboard::read_png_with_hash().ok().flatten()
            } else {
                None
            };
            if let Some((png, pixel_hash)) = image_opt {
                Some((Changed::Image(png), None, Some(pixel_hash)))
            } else if let Some(html_img) = image_clipboard::read_html_image_path() {
                let hash = hash_paths(std::slice::from_ref(&html_img));
                files::inspect(vec![html_img]).ok().map(|source| {
                    (
                        Changed::Files(source.manifest.clone()),
                        Some(source),
                        Some(hash),
                    )
                })
            } else if let Some(text) = text_opt {
                let trimmed = text.trim_matches('\u{fffc}');
                if !trimmed.is_empty() && text.len() <= MAX_CLIPBOARD {
                    let hash = hash_text(&text);
                    Some((Changed::Text(text), None, Some(hash)))
                } else {
                    None
                }
            } else {
                None
            }
        };

        let mut contents = self.contents.lock().unwrap();
        if contents.seen != previous || native_paste::stamp() != Some(stamp) {
            return Ok(None);
        }
        contents.seen = Some((pair, stamp));
        if let Some((_, ref source, Some(hash))) = probe {
            if prev_hash == Some(hash) {
                if source.is_some() {
                    contents.source = source.clone();
                }
                return Ok(None);
            }
            contents.last_hash = Some((pair, hash));
        }
        let had_offer = contents.source.take().is_some();
        contents.pending = None;
        if let Some((change, source, _)) = probe {
            contents.source = source;
            return Ok(Some(change));
        }
        Ok(had_offer.then(|| Changed::Files(files::Manifest::new(Vec::new()))))
    }

    fn apply(&self, binding: &PeerBinding, text: &str) -> Result<()> {
        let mut contents = self.contents.lock().unwrap();
        let pair = pair_id(binding);
        let hash = hash_text(text);
        arboard::Clipboard::new()?.set_text(text)?;
        contents.seen = native_paste::stamp().map(|stamp| (pair, stamp));
        contents.last_hash = Some((pair, hash));
        contents.source = None;
        contents.pending = None;
        Ok(())
    }

    fn apply_image(&self, binding: &PeerBinding, png_bytes: &[u8]) -> Result<()> {
        let mut contents = self.contents.lock().unwrap();
        let pair = pair_id(binding);
        let pixel_hash = image_clipboard::write_png_and_hash(png_bytes)?;
        contents.seen = native_paste::stamp().map(|stamp| (pair, stamp));
        contents.last_hash = Some((pair, pixel_hash));
        contents.source = None;
        contents.pending = None;
        Ok(())
    }

    fn accept(
        &self,
        binding: &PeerBinding,
        manifest: files::Manifest,
    ) -> Result<Option<(PairId, u64, files::Manifest)>> {
        let mut contents = self.contents.lock().unwrap();
        let pair = pair_id(binding);
        if manifest.is_empty() {
            if contents.seen.is_some_and(|(id, _)| id == pair) {
                contents.pending = None;
            }
            return Ok(None);
        }
        // Take ownership of the clipboard now, but publish no placeholder
        // file paths. Small image copies are staged eagerly right after accept.
        if self.file_paste_ready() == Some(true) || manifest.should_stage_eagerly() {
            let _ = arboard::Clipboard::new().and_then(|mut cb| cb.clear());
        }
        let stamp = native_paste::stamp().context("no native clipboard revision")?;
        let eager = manifest
            .should_stage_eagerly()
            .then(|| (pair, stamp, manifest.clone()));
        contents.seen = Some((pair, stamp));
        contents.pending = Some(manifest);
        contents.source = None;
        Ok(eager)
    }

    fn is_pending_offer(&self, pair: PairId, stamp: u64, manifest: &files::Manifest) -> bool {
        let contents = self.contents.lock().unwrap();
        native_paste::stamp() == Some(stamp)
            && contents.seen == Some((pair, stamp))
            && contents
                .pending
                .as_ref()
                .is_some_and(|pending| pending.same_offer(manifest))
    }

    fn source(&self, binding: &PeerBinding) -> Option<files::SourceFiles> {
        let contents = self.contents.lock().unwrap();
        let stamp = native_paste::stamp()?;
        if contents.seen != Some((pair_id(binding), stamp)) {
            return None;
        }
        contents.source.clone()
    }

    fn staging_dir(&self, bytes: u64) -> Result<tempfile::TempDir> {
        self.prune_staging();
        let contents = self.contents.lock().unwrap();
        ensure!(
            contents.cache.len() < 32
                && contents.cache.iter().map(|batch| batch.bytes).sum::<u64>() + bytes
                    <= 2 * files::MAX_BYTES,
            "clipboard staging cache is full"
        );
        drop(contents);
        Ok(tempfile::Builder::new()
            .prefix("screenswitch-paste-")
            .tempdir()?)
    }

    fn publish(
        &self,
        intent: &PasteIntent,
        stage: tempfile::TempDir,
        paths: &[std::path::PathBuf],
    ) -> Result<()> {
        let mut contents = self.contents.lock().unwrap();
        ensure!(
            native_paste::stamp() == Some(intent.stamp)
                && contents.seen == Some((intent.pair, intent.stamp))
                && contents
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.same_offer(&intent.manifest)),
            "clipboard changed during paste"
        );
        arboard::Clipboard::new()?.set().file_list(paths)?;
        let stamp = native_paste::stamp();
        contents.seen = stamp.map(|revision| (intent.pair, revision));
        contents.last_hash = Some((intent.pair, hash_paths(paths)));
        contents.pending = None;
        contents.cache.push_back(StagedFiles {
            revision: stamp,
            created: Instant::now(),
            bytes: intent.manifest.bytes(),
            _dir: stage,
        });
        Ok(())
    }

    fn publish_eager(
        &self,
        pair: PairId,
        expected_stamp: u64,
        manifest: &files::Manifest,
        stage: tempfile::TempDir,
        paths: &[std::path::PathBuf],
    ) -> Result<()> {
        let mut contents = self.contents.lock().unwrap();
        ensure!(
            native_paste::stamp() == Some(expected_stamp)
                && contents.seen == Some((pair, expected_stamp))
                && contents
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.same_offer(manifest)),
            "clipboard changed during eager image stage"
        );
        arboard::Clipboard::new()?.set().file_list(paths)?;
        let stamp = native_paste::stamp();
        contents.seen = stamp.map(|revision| (pair, revision));
        contents.last_hash = Some((pair, hash_paths(paths)));
        contents.pending = None;
        contents.cache.push_back(StagedFiles {
            revision: stamp,
            created: Instant::now(),
            bytes: manifest.bytes(),
            _dir: stage,
        });
        Ok(())
    }
}

fn shortcut(app: &AppHandle, target: native_paste::Target) -> bool {
    let state = app.state::<AppState>();
    let intent = {
        let Ok(store) = state.store.try_lock() else {
            return false;
        };
        let Some(binding) = store.value.peer_binding.as_ref() else {
            return false;
        };
        if !authorized(&state.lan, &store.value, binding, CLIPBOARD) {
            return false;
        }
        let Ok(contents) = state.clipboard.contents.try_lock() else {
            return false;
        };
        let (Some(manifest), Some((pair, stamp))) = (&contents.pending, contents.seen) else {
            return false;
        };
        if pair != pair_id(binding) || native_paste::stamp() != Some(stamp) {
            return false;
        }
        PasteIntent {
            pair,
            stamp,
            manifest: manifest.clone(),
            target,
        }
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tracing::info!(target: "screenswitch", event = "clipboard_file_paste_requested");
        match files::paste(app, intent).await {
            Ok(true) => {
                tracing::info!(target: "screenswitch", event = "clipboard_file_paste_completed")
            }
            Ok(false) => {
                tracing::info!(target: "screenswitch", event = "clipboard_file_paste_staged")
            }
            Err(error) if error.is::<PasteBusy>() => {
                tracing::info!(target: "screenswitch", event = "clipboard_file_paste_already_running");
            }
            Err(_) => {
                // Never record filenames, clipboard text or raw filesystem errors.
                tracing::warn!(target: "screenswitch", event = "clipboard_file_paste_failed");
            }
        }
    });
    true
}

#[derive(Debug)]
struct PasteBusy;
impl std::fmt::Display for PasteBusy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("another file paste is active")
    }
}
impl std::error::Error for PasteBusy {}

fn proof(transcript: &[u8], from: uuid::Uuid, to: uuid::Uuid, binding: &PeerBinding) -> Vec<u8> {
    let mut bytes = b"ScreenSwitch/peer-services/v1\0".to_vec();
    bytes.extend_from_slice(transcript);
    bytes.extend_from_slice(from.as_bytes());
    bytes.extend_from_slice(to.as_bytes());
    bytes.extend_from_slice(binding.pairing_id.unwrap_or_default().as_bytes());
    bytes
}

async fn send(stream: &mut TcpStream, bytes: &[u8]) -> Result<()> {
    ensure!(
        (1..=MAX_WIRE).contains(&bytes.len()),
        "invalid frame length"
    );
    stream.write_u16(bytes.len() as u16).await?;
    stream.write_all(bytes).await?;
    Ok(())
}

async fn recv(stream: &mut TcpStream, max: usize) -> Result<Vec<u8>> {
    let size = stream.read_u16().await? as usize;
    ensure!((1..=max).contains(&size), "invalid frame length");
    let mut bytes = vec![0; size];
    stream.read_exact(&mut bytes).await?;
    Ok(bytes)
}

struct Channel {
    stream: TcpStream,
    noise: snow::TransportState,
}

impl Channel {
    async fn write(&mut self, plaintext: &[u8]) -> Result<()> {
        ensure!(plaintext.len() <= MAX_WIRE - 16);
        let mut encrypted = vec![0; plaintext.len() + 16];
        let len = self.noise.write_message(plaintext, &mut encrypted)?;
        send(&mut self.stream, &encrypted[..len]).await
    }

    async fn read(&mut self, limit: usize) -> Result<Vec<u8>> {
        let encrypted = recv(&mut self.stream, limit + 16).await?;
        let mut data = vec![0; encrypted.len()];
        let len = self.noise.read_message(&encrypted, &mut data)?;
        data.truncate(len);
        Ok(data)
    }

    async fn open(
        mut stream: TcpStream,
        lan: &Lan,
        binding: &PeerBinding,
        initiator: bool,
    ) -> Result<Self> {
        let builder = snow::Builder::new("Noise_NN_25519_ChaChaPoly_SHA256".parse()?);
        let mut handshake = if initiator {
            builder.build_initiator()?
        } else {
            builder.build_responder()?
        };
        let mut buffer = [0; 64];
        if !initiator {
            ensure!(handshake.read_message(&recv(&mut stream, 64).await?, &mut buffer)? == 0);
        }
        let len = handshake.write_message(&[], &mut buffer)?;
        send(&mut stream, &buffer[..len]).await?;
        if initiator {
            ensure!(handshake.read_message(&recv(&mut stream, 64).await?, &mut buffer)? == 0);
        }
        let transcript = handshake.get_handshake_hash().to_vec();
        let mut channel = Self {
            stream,
            noise: handshake.into_transport_mode()?,
        };
        let local = lan.local().id;
        let peer = binding.peer.id;
        let sig = lan.sign(&proof(&transcript, local, peer, binding));
        if initiator {
            channel.write(sig.as_bytes()).await?;
        }
        let remote = channel.read(128).await?;
        DeviceIdentity::verify(
            &peer.to_string(),
            &binding.peer.public_key,
            &proof(&transcript, peer, local, binding),
            std::str::from_utf8(&remote)?,
        )?;
        if !initiator {
            channel.write(sig.as_bytes()).await?;
        }
        Ok(channel)
    }
}

fn enabled(settings: SharingSettings, service: u8) -> bool {
    match service {
        CLIPBOARD | IMAGE_CLIPBOARD | files::OFFER => settings.clipboard,
        DIAGNOSTICS => settings.diagnostics,
        _ => false,
    }
}

async fn destination(state: &AppState, service: u8) -> Option<(PeerBinding, SocketAddr)> {
    let store = state.store.lock().await;
    if !enabled(store.value.sharing, service) {
        return None;
    }
    let binding = store.value.peer_binding.as_ref()?;
    let (address, remote) = state.lan.peer_services(binding)?;
    enabled(remote, service).then(|| (binding.clone(), address))
}

async fn call(
    state: &AppState,
    binding: &PeerBinding,
    address: SocketAddr,
    service: u8,
    payload: &[u8],
) -> Result<Vec<u8>> {
    timeout(DEADLINE, async {
        let stream = TcpStream::connect(SocketAddr::new(address.ip(), PORT)).await?;
        let _ = stream.set_nodelay(true);
        let mut channel = Channel::open(stream, &state.lan, binding, true).await?;
        let mut request = vec![service];
        request.extend_from_slice(payload);
        {
            let store = state.store.lock().await;
            ensure!(authorized(&state.lan, &store.value, binding, service));
            // The authorization is checked immediately before disclosure.
            channel.write(&request).await?;
        }
        let response = channel.read(1).await?;
        let store = state.store.lock().await;
        ensure!(authorized(&state.lan, &store.value, binding, service));
        ensure!(response.first() == Some(&1), "service refused");
        Ok(response[1..].to_vec())
    })
    .await?
}

fn authorized(lan: &Lan, store: &crate::store::Stored, binding: &PeerBinding, service: u8) -> bool {
    enabled(store.sharing, service)
        && lan
            .peer_services(binding)
            .is_some_and(|(_, peer)| enabled(peer, service))
        && store
            .peer_binding
            .as_ref()
            .is_some_and(|b| b.same_pairing(binding))
}

pub(crate) fn diagnostics_authorized(
    lan: &Lan,
    store: &crate::store::Stored,
    binding: &PeerBinding,
) -> bool {
    authorized(lan, store, binding, DIAGNOSTICS)
}

async fn send_image(
    state: &AppState,
    binding: &PeerBinding,
    address: SocketAddr,
    png: &[u8],
) -> Result<()> {
    ensure!(
        !png.is_empty() && png.len() <= image_clipboard::MAX_PNG_BYTES,
        "invalid clipboard image size"
    );
    let mut channel = timeout(DEADLINE, async {
        let stream = TcpStream::connect(SocketAddr::new(address.ip(), PORT)).await?;
        let _ = stream.set_nodelay(true);
        let mut channel = Channel::open(stream, &state.lan, binding, true).await?;
        let store = state.store.lock().await;
        ensure!(authorized(
            &state.lan,
            &store.value,
            binding,
            IMAGE_CLIPBOARD
        ));
        let mut header = vec![IMAGE_CLIPBOARD];
        header.extend_from_slice(&(png.len() as u32).to_be_bytes());
        channel.write(&header).await?;
        Ok::<_, anyhow::Error>(channel)
    })
    .await??;

    for chunk in png.chunks(IMAGE_CHUNK) {
        {
            let store = state.store.lock().await;
            ensure!(authorized(
                &state.lan,
                &store.value,
                binding,
                IMAGE_CLIPBOARD
            ));
        }
        timeout(IMAGE_IDLE, channel.write(chunk)).await??;
    }
    let ack = timeout(IMAGE_IDLE, channel.read(1)).await??;
    ensure!(ack == [1], "peer rejected clipboard image");
    Ok(())
}

async fn serve_image(
    app: &AppHandle,
    state: &AppState,
    binding: &PeerBinding,
    channel: &mut Channel,
    payload: &[u8],
) -> Result<()> {
    ensure!(payload.len() == 4, "invalid image header");
    let total = u32::from_be_bytes(payload.try_into()?) as usize;
    ensure!(
        (1..=image_clipboard::MAX_PNG_BYTES).contains(&total),
        "clipboard image exceeds limit"
    );
    {
        let store = state.store.lock().await;
        ensure!(authorized(
            &state.lan,
            &store.value,
            binding,
            IMAGE_CLIPBOARD
        ));
    }
    let mut png = Vec::with_capacity(total);
    while png.len() < total {
        let want = (total - png.len()).min(IMAGE_CHUNK);
        let chunk = timeout(IMAGE_IDLE, channel.read(want)).await??;
        ensure!(chunk.len() == want, "unexpected image chunk size");
        png.extend_from_slice(&chunk);
    }
    {
        let store = state.store.lock().await;
        ensure!(authorized(
            &state.lan,
            &store.value,
            binding,
            IMAGE_CLIPBOARD
        ));
    }
    let binding_copy = binding.clone();
    let handle = app.clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let state = handle.state::<AppState>();
        let res = state.clipboard.apply_image(&binding_copy, &png);
        let _ = tx.send(res);
    })?;
    let result = rx.await?;
    log_clipboard_receive("image", result)?;
    timeout(DEADLINE, channel.write(&[1])).await?
}

pub async fn diagnostics(state: &AppState) -> Result<(PeerBinding, Vec<u8>)> {
    let (binding, address) = destination(state, DIAGNOSTICS)
        .await
        .context("diagnostics unavailable")?;
    let output = timeout(DEADLINE, async {
        let stream = TcpStream::connect(SocketAddr::new(address.ip(), PORT)).await?;
        let _ = stream.set_nodelay(true);
        let mut channel = Channel::open(stream, &state.lan, &binding, true).await?;
        {
            let store = state.store.lock().await;
            ensure!(diagnostics_authorized(&state.lan, &store.value, &binding));
            let mut request = vec![DIAGNOSTICS];
            request.extend_from_slice(EXPORT_REQUEST);
            channel.write(&request).await?;
        }
        let mut output = Vec::new();
        loop {
            let frame = channel.read(EXPORT_CHUNK + 1).await?;
            if append_log_frame(&mut output, &frame)? {
                break;
            }
        }
        let store = state.store.lock().await;
        ensure!(diagnostics_authorized(&state.lan, &store.value, &binding));
        Ok::<_, anyhow::Error>(output)
    })
    .await??;
    Ok((binding, output))
}

fn append_log_frame(output: &mut Vec<u8>, frame: &[u8]) -> Result<bool> {
    match frame {
        [0] => Ok(true),
        [1, data @ ..]
            if !data.is_empty()
                && output.len() + data.len() <= crate::diagnostics::EXPORT_LIMIT =>
        {
            output.extend_from_slice(data);
            Ok(false)
        }
        _ => anyhow::bail!("invalid diagnostics frame"),
    }
}

async fn serve_diagnostics(
    state: &AppState,
    binding: &PeerBinding,
    channel: &mut Channel,
) -> Result<()> {
    ensure!(diagnostics_authorized(
        &state.lan,
        &state.store.lock().await.value,
        binding
    ));
    let log = tokio::task::spawn_blocking(|| {
        crate::diagnostics::snapshot(crate::diagnostics::EXPORT_LIMIT)
    })
    .await??;
    for chunk in log.chunks(EXPORT_CHUNK) {
        let store = state.store.lock().await;
        ensure!(diagnostics_authorized(&state.lan, &store.value, binding));
        let mut frame = vec![1];
        frame.extend_from_slice(chunk);
        channel.write(&frame).await?;
    }
    let store = state.store.lock().await;
    ensure!(diagnostics_authorized(&state.lan, &store.value, binding));
    channel.write(&[0]).await
}

pub async fn clipboard(app: AppHandle) {
    let state = app.state::<AppState>();
    let mut last_hook_check = None::<Instant>;
    let mut last_hook_log = None;
    let mut last_peer_log = None;
    loop {
        tokio::time::sleep(Duration::from_millis(350)).await;
        let peer = destination(&state, CLIPBOARD).await;
        let session = crate::diagnostics::session();
        let peer_status = session.map(|session| (session, peer.is_some()));
        if peer_status != last_peer_log {
            last_peer_log = peer_status;
            if peer_status.is_some() {
                tracing::info!(target: "screenswitch", event = "clipboard_peer_status", available = peer.is_some());
            }
        }
        let hook_status = session.map(|session| (session, state.clipboard.file_paste_ready()));
        if hook_status != last_hook_log {
            last_hook_log = hook_status;
            if let Some((_, supported)) = hook_status {
                tracing::info!(target: "screenswitch", event = "clipboard_paste_hook_status", enabled = supported.is_some(), ready = supported.unwrap_or(false));
            }
        }
        if last_hook_check.map_or(true, |then| then.elapsed() >= Duration::from_secs(2)) {
            last_hook_check = Some(Instant::now());
            let handle = app.clone();
            let enabled = {
                let store = state.store.lock().await;
                store.value.sharing.clipboard && store.value.peer_binding.is_some()
            };
            let _ = app.run_on_main_thread(move || {
                let ready = native_paste::set_enabled(&handle, enabled);
                let status = if !enabled {
                    0
                } else if ready {
                    2
                } else {
                    1
                };
                handle
                    .state::<AppState>()
                    .clipboard
                    .hook_ready
                    .store(status, Ordering::Release);
            });
            let clipboard = state.clipboard.clone();
            let _ = tokio::task::spawn_blocking(move || clipboard.prune_staging()).await;
        }
        let selected = peer.as_ref().map(|(binding, _)| binding.clone());
        let clipboard = state.clipboard.clone();
        let change =
            tokio::task::spawn_blocking(move || clipboard.observe(selected.as_ref())).await;
        if let (Some((binding, address)), Ok(Ok(Some(change)))) = (peer, change) {
            match change {
                Changed::Image(png) => {
                    if send_image(&state, &binding, address, &png).await.is_ok() {
                        tracing::info!(target: "screenswitch", event = "clipboard_sent", kind = "image");
                    } else {
                        tracing::warn!(target: "screenswitch", event = "clipboard_send_failed", kind = "image");
                    }
                }
                Changed::Text(text) => {
                    if call(&state, &binding, address, CLIPBOARD, text.as_bytes())
                        .await
                        .is_ok()
                    {
                        tracing::info!(target: "screenswitch", event = "clipboard_sent", kind = "text");
                    } else {
                        tracing::warn!(target: "screenswitch", event = "clipboard_send_failed", kind = "text");
                    }
                }
                Changed::Files(offer) => {
                    let Ok(payload) = serde_json::to_vec(&offer) else {
                        continue;
                    };
                    if call(&state, &binding, address, files::OFFER, &payload)
                        .await
                        .is_ok()
                    {
                        tracing::info!(target: "screenswitch", event = "clipboard_sent", kind = "files");
                    } else {
                        tracing::warn!(target: "screenswitch", event = "clipboard_send_failed", kind = "files");
                    }
                }
            }
        }
    }
}

pub async fn run(app: AppHandle) {
    let Ok(listener) = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT)).await else {
        tracing::warn!(target: "screenswitch", event = "peer_services_listener_failed");
        return;
    };
    tracing::info!(target: "screenswitch", event = "peer_services_listener_ready");
    let slots = Arc::new(Semaphore::new(6));
    while let Ok((stream, _)) = listener.accept().await {
        let _ = stream.set_nodelay(true);
        let Ok(slot) = slots.clone().try_acquire_owned() else {
            continue;
        };
        let app = app.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let _ = serve(&app, stream).await;
        });
    }
}

async fn serve(app: &AppHandle, stream: TcpStream) -> Result<()> {
    let state = app.state::<AppState>();
    let binding = state
        .store
        .lock()
        .await
        .value
        .peer_binding
        .clone()
        .context("no pairing")?;
    let (mut channel, request) = timeout(DEADLINE, async {
        let mut channel = Channel::open(stream, &state.lan, &binding, false).await?;
        let request = channel.read(MAX_CLIPBOARD + 1).await?;
        Ok::<_, anyhow::Error>((channel, request))
    })
    .await??;
    let (&service, payload) = request.split_first().context("empty request")?;
    if service == IMAGE_CLIPBOARD {
        return serve_image(app, &state, &binding, &mut channel, payload).await;
    }
    if service == files::REQUEST && !payload.is_empty() && payload.len() <= 2048 {
        let result = files::serve(&state, &binding, &mut channel, payload).await;
        if result.is_err() {
            tracing::warn!(target: "screenswitch", event = "clipboard_file_send_failed");
        }
        return result;
    }
    timeout(
        DEADLINE,
        serve_short(app, &state, &binding, &mut channel, service, payload),
    )
    .await?
}

async fn serve_short(
    app: &AppHandle,
    state: &AppState,
    binding: &PeerBinding,
    channel: &mut Channel,
    service: u8,
    payload: &[u8],
) -> Result<()> {
    match service {
        DIAGNOSTICS if payload == EXPORT_REQUEST => {
            serve_diagnostics(state, binding, channel).await
        }
        CLIPBOARD => {
            let text = std::str::from_utf8(payload)?.to_owned();
            let store = state.store.lock().await;
            ensure!(authorized(&state.lan, &store.value, binding, service));
            let clipboard = state.clipboard.clone();
            let binding = binding.clone();
            let result =
                tokio::task::spawn_blocking(move || clipboard.apply(&binding, &text)).await?;
            log_clipboard_receive("text", result)?;
            channel.write(&[1]).await
        }
        files::OFFER => {
            let offer = files::Manifest::parse(payload)?;
            let store = state.store.lock().await;
            ensure!(authorized(&state.lan, &store.value, binding, service));
            let clipboard = state.clipboard.clone();
            let binding = binding.clone();
            let accepted =
                tokio::task::spawn_blocking(move || clipboard.accept(&binding, offer)).await?;
            let eager = match accepted {
                Ok(eager) => {
                    tracing::info!(target: "screenswitch", event = "clipboard_received", kind = "files");
                    eager
                }
                Err(error) => {
                    tracing::warn!(target: "screenswitch", event = "clipboard_receive_failed", kind = "files");
                    return Err(error);
                }
            };
            channel.write(&[1]).await?;
            if let Some((pair, stamp, manifest)) = eager {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if files::stage_eager(app, pair, stamp, manifest).await.is_ok() {
                        tracing::info!(target: "screenswitch", event = "clipboard_image_files_staged_eagerly");
                    }
                });
            }
            Ok(())
        }
        _ => anyhow::bail!("unknown service"),
    }
}

fn log_clipboard_receive(kind: &str, result: Result<()>) -> Result<()> {
    if result.is_ok() {
        tracing::info!(target: "screenswitch", event = "clipboard_received", kind);
    } else {
        tracing::warn!(target: "screenswitch", event = "clipboard_receive_failed", kind);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn diagnostics_frames_require_explicit_end_and_are_bounded() {
        let mut output = Vec::new();
        assert!(!append_log_frame(&mut output, &[1, b'a']).unwrap());
        assert!(append_log_frame(&mut output, &[0]).unwrap());
        assert_eq!(output, b"a");
        assert!(append_log_frame(&mut output, &[1]).is_err());
        assert!(append_log_frame(&mut output, &[0, b'a']).is_err());
        output.resize(crate::diagnostics::EXPORT_LIMIT, 0);
        assert!(append_log_frame(&mut output, &[1, b'a']).is_err());
    }

    fn device() -> Lan {
        let path = std::env::temp_dir().join(format!("screenswitch-{}.json", Uuid::new_v4()));
        let result = Lan::new(DeviceIdentity::load_or_create(&path).unwrap()).unwrap();
        std::fs::remove_file(path).unwrap();
        result
    }

    pub(super) async fn connected_channels() -> (Channel, Channel) {
        let a = device();
        let b = device();
        let mut ab = PeerBinding::new(b.local().clone());
        let mut ba = PeerBinding::new(a.local().clone());
        ab.pairing_id = Some(Uuid::new_v4());
        ba.pairing_id = ab.pairing_id;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let (client, server) = tokio::join!(
            async {
                Channel::open(TcpStream::connect(address).await.unwrap(), &a, &ab, true).await
            },
            async { Channel::open(listener.accept().await.unwrap().0, &b, &ba, false).await }
        );
        (client.unwrap(), server.unwrap())
    }

    #[tokio::test]
    async fn encrypted_channel_requires_identical_pairing_and_trusted_keys() {
        for mismatch in [0, 1, 2] {
            let a = device();
            let b = device();
            let mut ab = PeerBinding::new(b.local().clone());
            let mut ba = PeerBinding::new(a.local().clone());
            ab.pairing_id = Some(Uuid::new_v4());
            ba.pairing_id = if mismatch == 1 {
                Some(Uuid::new_v4())
            } else {
                ab.pairing_id
            };
            if mismatch == 2 {
                ba.peer = device().local().clone();
            }
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = async move {
                let (stream, _) = listener.accept().await?;
                let mut channel = Channel::open(stream, &b, &ba, false).await?;
                ensure!(channel.read(24).await? == b"paired test data");
                channel.write(b"ack").await
            };
            let client = async move {
                let mut channel =
                    Channel::open(TcpStream::connect(address).await?, &a, &ab, true).await?;
                channel.write(b"paired test data").await?;
                ensure!(channel.read(4).await? == b"ack");
                Ok::<_, anyhow::Error>(())
            };
            let (client, server) = timeout(DEADLINE, async { tokio::join!(client, server) })
                .await
                .unwrap();
            assert_eq!(client.is_ok(), mismatch == 0);
            assert_eq!(server.is_ok(), mismatch == 0);
        }
    }

    #[test]
    fn clipboard_includes_file_offers_but_not_unscoped_requests() {
        let stored: crate::store::Stored = serde_json::from_str(r#"{"shareInput":false}"#).unwrap();
        assert!(enabled(stored.sharing, CLIPBOARD));
        assert!(stored.sharing.input);
        assert!(!enabled(stored.sharing, DIAGNOSTICS));
        assert!(enabled(stored.sharing, files::OFFER));
        assert!(!enabled(stored.sharing, files::REQUEST));
        assert!(!enabled(stored.sharing, 0));
    }
}
