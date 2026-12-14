//! Paired-device data plane. Noise encrypts each connection; both parties sign
//! its fresh transcript with the device key already trusted by the pairing.
mod delayed_clipboard;
mod image_clipboard;
pub(crate) mod paste_overlay;
mod payload;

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
        atomic::{AtomicBool, Ordering},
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
const EXPORT_REQUEST: &[u8] = b"export-v1";
const EXPORT_CHUNK: usize = MAX_WIRE - 16 - 1;
const MAX_CLIPBOARD: usize = 44 * 1024;
const MAX_WIRE: usize = 49 * 1024;
const DEADLINE: Duration = Duration::from_secs(4);
const MAX_ACTIVE_SOURCES: usize = 8;
const MAX_CACHED_IMAGE_BYTES: usize = 64 * 1024 * 1024;
const MAX_SEND_RETRIES: u32 = 5;
const BASE_RETRY_BACKOFF: Duration = Duration::from_secs(1);
const MAX_RETRY_BACKOFF: Duration = Duration::from_secs(8);

type PairId = (Uuid, Option<Uuid>);
fn pair_id(binding: &PeerBinding) -> PairId {
    (binding.peer.id, binding.pairing_id)
}

#[derive(Default)]
pub struct Clipboard {
    contents: Mutex<Contents>,
    rendering: AtomicBool,
    sync_lock: tokio::sync::Mutex<()>,
    sending_files: tokio::sync::Mutex<()>,
    pasting_files: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct Contents {
    active_pair: Option<PairId>,
    synced_stamp: Option<u64>,
    last_hash: Option<[u8; 32]>,
    failed_stamp: Option<u64>,
    retry_not_before: Option<Instant>,
    retry_failures: u32,
    sources: VecDeque<payload::SourcePayload>,
    pending_offer_stamp: Option<u64>,
    // Native file-list consumers may read paths asynchronously after Paste.
    // Keep a bounded number of batches alive; never recycle an active batch.
    cache: VecDeque<StagedFiles>,
}

impl Contents {
    fn reset_pair(&mut self, active_pair: Option<PairId>, synced_stamp: Option<u64>) {
        self.active_pair = active_pair;
        self.synced_stamp = synced_stamp;
        self.last_hash = None;
        self.failed_stamp = None;
        self.retry_not_before = None;
        self.retry_failures = 0;
        self.sources.clear();
        self.pending_offer_stamp = None;
    }

    fn clear_retry(&mut self) {
        self.failed_stamp = None;
        self.retry_not_before = None;
        self.retry_failures = 0;
    }

    fn prepare_poll(&mut self, pair: PairId, stamp: u64, now: Instant) -> Option<Option<[u8; 32]>> {
        if self.active_pair != Some(pair) {
            self.reset_pair(Some(pair), Some(stamp));
            return None;
        }
        if self.synced_stamp == Some(stamp) {
            return None;
        }
        if self.failed_stamp == Some(stamp) {
            if self.retry_not_before.is_some_and(|until| now < until) {
                return None;
            }
        } else {
            self.clear_retry();
        }
        Some(self.last_hash)
    }

    fn push_source(&mut self, source: payload::SourcePayload) {
        self.sources.push_back(source);
        while self.sources.len() > MAX_ACTIVE_SOURCES
            || (self.sources.len() > 1 && self.cached_image_bytes() > MAX_CACHED_IMAGE_BYTES)
        {
            self.sources.pop_front();
        }
    }

    fn cached_image_bytes(&self) -> usize {
        self.sources
            .iter()
            .map(|src| match src {
                payload::SourcePayload::Image { png, .. } => png.len(),
                payload::SourcePayload::Paths(_) => 0,
            })
            .sum()
    }
}

struct StagedFiles {
    revision: Option<u64>,
    created: Instant,
    bytes: u64,
    _dir: tempfile::TempDir,
}

enum Changed {
    Text(String),
    Offer(payload::Manifest),
}

struct ObservedChange {
    stamp: u64,
    hash: Option<[u8; 32]>,
    change: Changed,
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

fn hash_paths(paths: &[std::path::PathBuf], mode: payload::TransferMode) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"screenswitch-paths-v2:");
    hasher.update(match mode {
        payload::TransferMode::Copy => b"copy:" as &[u8],
        payload::TransferMode::Cut => b"cut:",
    });
    for path in paths {
        hasher.update(path.to_string_lossy().as_bytes());
        hasher.update(b"\0");
        if let Ok(meta) = std::fs::symlink_metadata(path) {
            hasher.update(meta.len().to_le_bytes());
            if let Ok(modified) = meta.modified() {
                if let Ok(since) = modified.duration_since(std::time::UNIX_EPOCH) {
                    hasher.update(since.as_nanos().to_le_bytes());
                }
            }
        }
    }
    hasher.finalize().into()
}

fn is_staged_temp_file(path: &std::path::Path) -> bool {
    path.components().any(|comp| {
        comp.as_os_str().to_str().is_some_and(|name| {
            name.starts_with("screenswitch-paste-") || name == "screenswitch-clipboard-stage"
        })
    })
}

impl Clipboard {
    // Drop expired batches off the UI thread and outside the contents lock.
    fn prune_staging(&self) {
        let revision = delayed_clipboard::stamp();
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

    fn observe(
        &self,
        binding: Option<&PeerBinding>,
        now: Instant,
    ) -> Result<Option<ObservedChange>> {
        if self.rendering.load(Ordering::Acquire) {
            return Ok(None);
        }
        let Some(pair) = binding.map(pair_id) else {
            self.contents.lock().unwrap().reset_pair(None, None);
            return Ok(None);
        };
        let Some(stamp) = delayed_clipboard::stamp() else {
            return Ok(None);
        };
        let prev_hash = {
            let mut contents = self.contents.lock().unwrap();
            if delayed_clipboard::is_active_offer_stamp(stamp) {
                contents.active_pair = Some(pair);
                contents.synced_stamp = Some(stamp);
                contents.clear_retry();
                return Ok(None);
            }
            let Some(prev_hash) = contents.prepare_poll(pair, stamp, now) else {
                return Ok(None);
            };
            prev_hash
        };

        let mut clipboard = arboard::Clipboard::new()?;
        let file_probe = match clipboard.get().file_list() {
            Ok(paths) if !paths.is_empty() => {
                if paths.iter().all(|p| is_staged_temp_file(p)) {
                    let mut contents = self.contents.lock().unwrap();
                    if contents.active_pair == Some(pair)
                        && delayed_clipboard::stamp() == Some(stamp)
                    {
                        contents.synced_stamp = Some(stamp);
                        contents.clear_retry();
                    }
                    return Ok(None);
                }
                let mode = delayed_clipboard::read_transfer_mode();
                let hash = hash_paths(&paths, mode);
                payload::inspect_paths(paths, mode).ok().map(|source| {
                    (
                        Changed::Offer(source.manifest().clone()),
                        Some(source),
                        hash,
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
                payload::inspect_image(png).ok().map(|source| {
                    (
                        Changed::Offer(source.manifest().clone()),
                        Some(source),
                        pixel_hash,
                    )
                })
            } else if let Some(html_img) = image_clipboard::read_html_image_path() {
                let hash = hash_paths(std::slice::from_ref(&html_img), payload::TransferMode::Copy);
                payload::inspect_paths(vec![html_img], payload::TransferMode::Copy)
                    .ok()
                    .map(|source| {
                        (
                            Changed::Offer(source.manifest().clone()),
                            Some(source),
                            hash,
                        )
                    })
            } else if let Some(text) = text_opt {
                let trimmed = text.trim_matches('\u{fffc}');
                if !trimmed.is_empty() && text.len() <= MAX_CLIPBOARD {
                    let hash = hash_text(&text);
                    Some((Changed::Text(text), None, hash))
                } else {
                    None
                }
            } else {
                None
            }
        };

        let mut contents = self.contents.lock().unwrap();
        if contents.active_pair != Some(pair) || delayed_clipboard::stamp() != Some(stamp) {
            return Ok(None);
        }
        contents.synced_stamp = Some(stamp);
        if let Some((change, source, hash)) = probe {
            let duplicate = prev_hash == Some(hash)
                && match &change {
                    Changed::Text(_) => true,
                    Changed::Offer(_) => !contents.sources.is_empty(),
                };
            if duplicate {
                contents.clear_retry();
                return Ok(None);
            }
            contents.last_hash = Some(hash);
            contents.pending_offer_stamp = None;
            if let Some(source) = source {
                contents.push_source(source);
            }
            return Ok(Some(ObservedChange {
                stamp,
                hash: Some(hash),
                change,
            }));
        }
        let had_offer = !contents.sources.is_empty();
        contents.sources.clear();
        contents.pending_offer_stamp = None;
        if !had_offer {
            contents.clear_retry();
        }
        Ok(had_offer.then(|| ObservedChange {
            stamp,
            hash: None,
            change: Changed::Offer(payload::Manifest::empty()),
        }))
    }

    fn mark_send_succeeded(&self, binding: &PeerBinding) {
        let pair = pair_id(binding);
        let mut contents = self.contents.lock().unwrap();
        if contents.active_pair == Some(pair) {
            contents.clear_retry();
        }
    }

    fn rollback_failed_send(
        &self,
        binding: &PeerBinding,
        stamp: u64,
        hash: Option<[u8; 32]>,
        offer_id: Option<Uuid>,
        now: Instant,
    ) -> u32 {
        let pair = pair_id(binding);
        let mut contents = self.contents.lock().unwrap();
        if contents.active_pair != Some(pair) {
            return 0;
        }
        if let Some(id) = offer_id {
            if let Some(pos) = contents
                .sources
                .iter()
                .position(|src| src.manifest().offer_id == id)
            {
                contents.sources.remove(pos);
            }
        }
        if hash.is_some() && contents.last_hash == hash {
            contents.last_hash = None;
        }
        if contents.synced_stamp == Some(stamp) {
            contents.retry_failures = contents.retry_failures.saturating_add(1);
            if contents.retry_failures <= MAX_SEND_RETRIES {
                contents.synced_stamp = None;
                contents.failed_stamp = Some(stamp);
                let shift = (contents.retry_failures - 1).min(3);
                let delay = (BASE_RETRY_BACKOFF * (1 << shift)).min(MAX_RETRY_BACKOFF);
                contents.retry_not_before = Some(now + delay);
            } else {
                contents.retry_not_before = None;
            }
        }
        contents.retry_failures
    }

    fn notify_peer_online(&self) {
        let mut contents = self.contents.lock().unwrap();
        contents.retry_not_before = None;
        contents.retry_failures = 0;
        if contents.failed_stamp.is_some() {
            contents.synced_stamp = None;
        }
    }

    fn apply(&self, app: &AppHandle, binding: &PeerBinding, text: &str) -> Result<()> {
        let pair = pair_id(binding);
        let active_stamp = {
            let mut contents = self.contents.lock().unwrap();
            contents.pending_offer_stamp.take()
        };
        if active_stamp.is_some() {
            delayed_clipboard::clear_offer(app, None);
        }
        let mut contents = self.contents.lock().unwrap();
        let hash = hash_text(text);
        arboard::Clipboard::new()?.set_text(text)?;
        contents.active_pair = Some(pair);
        contents.synced_stamp = delayed_clipboard::stamp();
        contents.last_hash = Some(hash);
        contents.clear_retry();
        contents.sources.clear();
        contents.pending_offer_stamp = None;
        Ok(())
    }

    fn accept_manifest(
        &self,
        app: &AppHandle,
        binding: &PeerBinding,
        manifest: payload::Manifest,
    ) -> Result<bool> {
        let pair = pair_id(binding);
        if manifest.is_empty() {
            let active_stamp = {
                let mut contents = self.contents.lock().unwrap();
                if contents.active_pair == Some(pair) {
                    contents.pending_offer_stamp.take()
                } else {
                    None
                }
            };
            if let Some(expected_stamp) = active_stamp {
                delayed_clipboard::clear_offer(app, Some(expected_stamp));
                let mut contents = self.contents.lock().unwrap();
                contents.synced_stamp = delayed_clipboard::stamp();
                contents.clear_retry();
            }
            return Ok(false);
        }

        let stamp = delayed_clipboard::publish_offer(app, pair, manifest)?;
        let mut contents = self.contents.lock().unwrap();
        contents.active_pair = Some(pair);
        contents.synced_stamp = Some(stamp);
        contents.clear_retry();
        contents.pending_offer_stamp = Some(stamp);
        contents.sources.clear();
        Ok(true)
    }

    fn source(&self, binding: &PeerBinding, offer_id: Uuid) -> Option<payload::SourcePayload> {
        let contents = self.contents.lock().unwrap();
        if contents.active_pair != Some(pair_id(binding)) {
            return None;
        }
        contents
            .sources
            .iter()
            .rev()
            .find(|source| source.manifest().offer_id == offer_id)
            .cloned()
    }

    fn consume_cut_source(
        &self,
        binding: &PeerBinding,
        offer_id: Uuid,
    ) -> Option<payload::SourcePayload> {
        let mut contents = self.contents.lock().unwrap();
        if contents.active_pair != Some(pair_id(binding)) {
            return None;
        }
        let idx = contents.sources.iter().position(|source| {
            source.manifest().offer_id == offer_id
                && source.manifest().mode == payload::TransferMode::Cut
        })?;
        contents.pending_offer_stamp = None;
        contents.sources.remove(idx)
    }

    fn staging_dir(&self, bytes: u64) -> Result<tempfile::TempDir> {
        self.prune_staging();
        let contents = self.contents.lock().unwrap();
        ensure!(
            contents.cache.len() < 32
                && contents.cache.iter().map(|batch| batch.bytes).sum::<u64>() + bytes
                    <= 2 * payload::MAX_BYTES,
            "clipboard staging cache is full"
        );
        drop(contents);
        Ok(tempfile::Builder::new()
            .prefix("screenswitch-paste-")
            .tempdir()?)
    }

    fn record_staged(
        &self,
        pair: PairId,
        stage: tempfile::TempDir,
        paths: &[std::path::PathBuf],
        bytes: u64,
        mode: payload::TransferMode,
        pixel_hash: Option<[u8; 32]>,
    ) {
        let mut contents = self.contents.lock().unwrap();
        let stamp = delayed_clipboard::stamp();
        contents.active_pair = Some(pair);
        contents.synced_stamp = stamp;
        contents.last_hash = Some(pixel_hash.unwrap_or_else(|| hash_paths(paths, mode)));
        contents.clear_retry();
        contents.pending_offer_stamp = None;
        contents.cache.push_back(StagedFiles {
            revision: stamp,
            created: Instant::now(),
            bytes,
            _dir: stage,
        });
    }
}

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
        CLIPBOARD | payload::OFFER => settings.clipboard,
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
    let mut last_prune = Instant::now();
    let mut last_peer_log = None;
    let mut last_peer_available = false;
    loop {
        tokio::time::sleep(Duration::from_millis(350)).await;
        let configured_binding = {
            let store = state.store.lock().await;
            store
                .value
                .sharing
                .clipboard
                .then(|| store.value.peer_binding.clone())
                .flatten()
        };
        let peer = destination(&state, CLIPBOARD).await;
        let peer_available = peer.is_some();
        if peer_available && !last_peer_available {
            state.clipboard.notify_peer_online();
        }
        last_peer_available = peer_available;
        let session = crate::diagnostics::session();
        let peer_status = session.map(|session| (session, peer_available));
        if peer_status != last_peer_log {
            last_peer_log = peer_status;
            if peer_status.is_some() {
                tracing::info!(target: "screenswitch", event = "clipboard_peer_status", available = peer_available);
            }
        }
        if last_prune.elapsed() >= Duration::from_secs(2) {
            last_prune = Instant::now();
            let clipboard = state.clipboard.clone();
            let _ = tokio::task::spawn_blocking(move || clipboard.prune_staging()).await;
        }
        let change = if configured_binding.is_none() || peer.is_some() {
            let _sync = state.clipboard.sync_lock.lock().await;
            let clipboard = state.clipboard.clone();
            tokio::task::spawn_blocking(move || {
                clipboard.observe(configured_binding.as_ref(), Instant::now())
            })
            .await
        } else {
            Ok(Ok(None))
        };
        if let (Some((binding, address)), Ok(Ok(Some(observed)))) = (peer, change) {
            match observed.change {
                Changed::Text(text) => {
                    let bytes = text.len();
                    if call(&state, &binding, address, CLIPBOARD, text.as_bytes())
                        .await
                        .is_ok()
                    {
                        state.clipboard.mark_send_succeeded(&binding);
                        tracing::info!(target: "screenswitch", event = "clipboard_sent", kind = "text", bytes);
                        crate::tray::notify_clipboard_shared(&app);
                    } else {
                        let attempt = state.clipboard.rollback_failed_send(
                            &binding,
                            observed.stamp,
                            observed.hash,
                            None,
                            Instant::now(),
                        );
                        tracing::warn!(target: "screenswitch", event = "clipboard_send_failed", kind = "text", attempt);
                    }
                }
                Changed::Offer(offer) => {
                    let non_empty = !offer.is_empty();
                    let mode = offer.mode_str();
                    let nodes = offer.nodes.len();
                    let bytes = offer.bytes();
                    if payload::send_offer(&state, &binding, address, &offer)
                        .await
                        .is_ok()
                    {
                        state.clipboard.mark_send_succeeded(&binding);
                        tracing::info!(target: "screenswitch", event = "clipboard_sent", kind = "payload", mode, nodes, bytes);
                        if non_empty {
                            crate::tray::notify_clipboard_shared(&app);
                        }
                    } else {
                        let attempt = state.clipboard.rollback_failed_send(
                            &binding,
                            observed.stamp,
                            observed.hash,
                            non_empty.then_some(offer.offer_id),
                            Instant::now(),
                        );
                        tracing::warn!(target: "screenswitch", event = "clipboard_send_failed", kind = "payload", attempt, mode, nodes, bytes);
                    }
                }
            }
        }
    }
}

pub(crate) fn shutdown() {
    delayed_clipboard::shutdown();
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
    if service == payload::FETCH {
        let result = payload::serve_fetch(&state, &binding, &mut channel, payload).await;
        if result.is_err() {
            tracing::warn!(target: "screenswitch", event = "clipboard_file_send_failed");
        }
        return result;
    }
    if service == payload::OFFER {
        let offer = payload::read_offer(&state, &binding, &mut channel, payload).await?;
        let mode = offer.mode_str();
        let nodes = offer.nodes.len();
        let bytes = offer.bytes();
        let store = state.store.lock().await;
        ensure!(authorized(&state.lan, &store.value, &binding, service));
        drop(store);
        let _sync = state.clipboard.sync_lock.lock().await;
        let clipboard = state.clipboard.clone();
        let binding = binding.clone();
        let handle = app.clone();
        let accepted = tokio::task::spawn_blocking(move || {
            clipboard.accept_manifest(&handle, &binding, offer)
        })
        .await?;
        match accepted {
            Ok(non_empty) => {
                tracing::info!(target: "screenswitch", event = "clipboard_received", kind = "payload", non_empty, mode, nodes, bytes);
                if non_empty {
                    crate::tray::notify_clipboard_shared(app);
                }
            }
            Err(error) => {
                tracing::warn!(target: "screenswitch", event = "clipboard_receive_failed", kind = "payload", mode, nodes, bytes);
                return Err(error);
            }
        }
        return timeout(DEADLINE, channel.write(&[1])).await?;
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
            let non_empty = !text.is_empty();
            let store = state.store.lock().await;
            ensure!(authorized(&state.lan, &store.value, binding, service));
            drop(store);
            let _sync = state.clipboard.sync_lock.lock().await;
            let clipboard = state.clipboard.clone();
            let binding = binding.clone();
            let handle = app.clone();
            let result =
                tokio::task::spawn_blocking(move || clipboard.apply(&handle, &binding, &text))
                    .await?;
            log_clipboard_receive("text", result)?;
            if non_empty {
                crate::tray::notify_clipboard_shared(app);
            }
            channel.write(&[1]).await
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
    fn clipboard_includes_payload_offers_but_not_unscoped_requests() {
        let stored: crate::store::Stored = serde_json::from_str(r#"{"shareInput":false}"#).unwrap();
        assert!(enabled(stored.sharing, CLIPBOARD));
        assert!(stored.sharing.input);
        assert!(!enabled(stored.sharing, DIAGNOSTICS));
        assert!(enabled(stored.sharing, payload::OFFER));
        assert!(!enabled(stored.sharing, payload::FETCH));
        assert!(!enabled(stored.sharing, 0));
    }

    #[test]
    fn offer_ring_preserves_existing_offers_consumes_cut_once_and_allows_retry() {
        let clipboard = Clipboard::default();
        let peer = device();
        let binding = PeerBinding::new(peer.local().clone());
        let pair = pair_id(&binding);
        let png = image_clipboard::encode_rgba_png(1, 1, &[10, 20, 30, 255]).unwrap();

        let first = payload::inspect_image(png.clone()).unwrap();
        let first_id = first.manifest().offer_id;
        {
            let mut contents = clipboard.contents.lock().unwrap();
            contents.active_pair = Some(pair);
            contents.synced_stamp = Some(100);
            contents.last_hash = Some([7u8; 32]);
            contents.push_source(first);
        }

        // Lookup succeeds even after clipboard revision counter advances.
        assert!(clipboard.source(&binding, first_id).is_some());

        // Push up to MAX_ACTIVE_SOURCES additional offers; first remains until evicted.
        for _ in 0..MAX_ACTIVE_SOURCES {
            let next = payload::inspect_image(png.clone()).unwrap();
            clipboard.contents.lock().unwrap().push_source(next);
        }
        assert!(clipboard.source(&binding, first_id).is_none());
        assert_eq!(
            clipboard.contents.lock().unwrap().sources.len(),
            MAX_ACTIVE_SOURCES
        );

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cut.txt");
        std::fs::write(&path, b"move me").unwrap();
        let cut = payload::inspect_paths(vec![path], payload::TransferMode::Cut).unwrap();
        let cut_id = cut.manifest().offer_id;
        clipboard.contents.lock().unwrap().push_source(cut);
        assert!(clipboard.consume_cut_source(&binding, cut_id).is_some());
        assert!(clipboard.consume_cut_source(&binding, cut_id).is_none());

        clipboard.rollback_failed_send(&binding, 100, Some([7u8; 32]), None, Instant::now());
        let contents = clipboard.contents.lock().unwrap();
        assert_eq!(contents.active_pair, Some(pair));
        assert!(contents.synced_stamp.is_none());
        assert!(contents.last_hash.is_none());
    }

    #[test]
    fn send_failure_rolls_back_without_reseeding_and_honors_backoff() {
        let clipboard = Clipboard::default();
        let peer = device();
        let binding = PeerBinding::new(peer.local().clone());
        let pair = pair_id(&binding);
        let t0 = Instant::now();

        // Initial poll seeds the baseline for `pair`.
        assert!(clipboard
            .contents
            .lock()
            .unwrap()
            .prepare_poll(pair, 10, t0)
            .is_none());
        assert_eq!(clipboard.contents.lock().unwrap().active_pair, Some(pair));
        assert_eq!(clipboard.contents.lock().unwrap().synced_stamp, Some(10));

        // Stamp 11 arrives and is observed, then sending fails transiently.
        assert!(clipboard
            .contents
            .lock()
            .unwrap()
            .prepare_poll(pair, 11, t0)
            .is_some());
        let png = image_clipboard::encode_rgba_png(1, 1, &[1, 2, 3, 255]).unwrap();
        let src = payload::inspect_image(png).unwrap();
        let offer_id = src.manifest().offer_id;
        let hash = [42u8; 32];
        {
            let mut contents = clipboard.contents.lock().unwrap();
            contents.synced_stamp = Some(11);
            contents.last_hash = Some(hash);
            contents.push_source(src);
        }

        let attempt = clipboard.rollback_failed_send(&binding, 11, Some(hash), Some(offer_id), t0);
        assert_eq!(attempt, 1);
        assert!(clipboard.source(&binding, offer_id).is_none());

        // Before backoff elapses, stamp 11 is gated, while a newer stamp 12 proceeds immediately.
        assert!(clipboard
            .contents
            .lock()
            .unwrap()
            .prepare_poll(pair, 11, t0 + Duration::from_millis(500))
            .is_none());
        assert!(clipboard
            .contents
            .lock()
            .unwrap()
            .prepare_poll(pair, 12, t0 + Duration::from_millis(500))
            .is_some());

        // Simulate peer coming online while stamp 11 failed: retry opens immediately.
        {
            let mut contents = clipboard.contents.lock().unwrap();
            contents.failed_stamp = Some(11);
            contents.retry_not_before = Some(t0 + Duration::from_secs(5));
            contents.retry_failures = 1;
            contents.synced_stamp = Some(11);
        }
        clipboard.notify_peer_online();
        assert!(clipboard
            .contents
            .lock()
            .unwrap()
            .prepare_poll(pair, 11, t0 + Duration::from_millis(10))
            .is_some());

        // Exhausting retries stops automatic retries for stamp 11 until stamp changes.
        for n in 1..=MAX_SEND_RETRIES {
            clipboard.contents.lock().unwrap().synced_stamp = Some(11);
            let failures = clipboard.rollback_failed_send(&binding, 11, Some(hash), None, t0);
            assert_eq!(failures, n);
        }
        clipboard.contents.lock().unwrap().synced_stamp = Some(11);
        let exhausted = clipboard.rollback_failed_send(&binding, 11, Some(hash), None, t0);
        assert_eq!(exhausted, MAX_SEND_RETRIES + 1);
        assert!(clipboard
            .contents
            .lock()
            .unwrap()
            .prepare_poll(pair, 11, t0 + Duration::from_secs(60))
            .is_none());

        // Successful send clears retry state.
        clipboard.mark_send_succeeded(&binding);
        assert_eq!(clipboard.contents.lock().unwrap().retry_failures, 0);
        assert!(clipboard.contents.lock().unwrap().failed_stamp.is_none());
    }
}
