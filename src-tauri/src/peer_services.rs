//! Paired-device data plane. Noise encrypts each connection; both parties sign
//! its fresh transcript with the device key already trusted by the pairing.
pub(crate) mod files;

use crate::{
    commands::AppState,
    device::DeviceIdentity,
    lan::{Lan, PeerBinding},
    store::SharingSettings,
};
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{AppHandle, Manager};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    time::timeout,
};

const PORT: u16 = 48221;
const CLIPBOARD: u8 = 1;
const DIAGNOSTICS: u8 = 2;
const MAX_CLIPBOARD: usize = 32 * 1024;
const MAX_WIRE: usize = 49 * 1024;
const DEADLINE: Duration = Duration::from_secs(4);

#[derive(Default)]
pub struct Clipboard {
    // Serialize system clipboard writes with polling and track only a digest.
    seen: Mutex<Option<((uuid::Uuid, Option<uuid::Uuid>), [u8; 32])>>,
    sending_files: tokio::sync::Mutex<()>,
    pasting_files: tokio::sync::Mutex<()>,
}

impl Clipboard {
    fn observe(&self, binding: Option<&PeerBinding>) -> Option<String> {
        let mut seen = self.seen.lock().unwrap();
        let Some(binding) = binding else {
            *seen = None;
            return None;
        };
        let text = arboard::Clipboard::new().ok()?.get_text().ok()?;
        let hash = Sha256::digest(text.as_bytes()).into();
        let pair = (binding.peer.id, binding.pairing_id);
        let changed = seen
            .replace((pair, hash))
            .is_some_and(|(prior, old)| prior == pair && old != hash);
        (changed && text.len() <= MAX_CLIPBOARD).then_some(text)
    }

    fn apply(&self, binding: &PeerBinding, text: &str) -> Result<()> {
        let mut seen = self.seen.lock().unwrap();
        arboard::Clipboard::new()?.set_text(text)?;
        *seen = Some((
            (binding.peer.id, binding.pairing_id),
            Sha256::digest(text.as_bytes()).into(),
        ));
        Ok(())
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
        CLIPBOARD => settings.clipboard,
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
        let mut channel = Channel::open(stream, &state.lan, binding, true).await?;
        let mut request = vec![service];
        request.extend_from_slice(payload);
        {
            let store = state.store.lock().await;
            ensure!(authorized(&state.lan, &store.value, binding, service));
            // The authorization is checked immediately before disclosure.
            channel.write(&request).await?;
        }
        let response = channel.read(crate::diagnostics::MAX_TAIL * 2 + 1).await?;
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

pub async fn diagnostics(state: &AppState) -> Result<String> {
    let (binding, address) = destination(state, DIAGNOSTICS)
        .await
        .context("diagnostics unavailable")?;
    Ok(String::from_utf8(
        call(state, &binding, address, DIAGNOSTICS, &[]).await?,
    )?)
}

pub async fn clipboard(app: AppHandle) {
    let state = app.state::<AppState>();
    loop {
        tokio::time::sleep(Duration::from_millis(850)).await;
        let peer = destination(&state, CLIPBOARD).await;
        let selected = peer.as_ref().map(|(binding, _)| binding.clone());
        let clipboard = state.clipboard.clone();
        let text = tokio::task::spawn_blocking(move || clipboard.observe(selected.as_ref()))
            .await
            .ok()
            .flatten();
        if let (Some((binding, address)), Some(text)) = (peer, text) {
            let _ = call(&state, &binding, address, CLIPBOARD, text.as_bytes()).await;
        }
    }
}

pub async fn run(app: AppHandle) {
    let Ok(listener) = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT)).await else {
        tracing::warn!(target: "screenswitch", event = "peer_services_listener_failed");
        return;
    };
    let slots = Arc::new(Semaphore::new(6));
    while let Ok((stream, _)) = listener.accept().await {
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
    }).await??;
    let (&service, payload) = request.split_first().context("empty request")?;
    if service == files::SERVICE && payload.is_empty() {
        return files::serve(&state, &binding, &mut channel).await;
    }
    timeout(DEADLINE, serve_short(app, &state, &binding, &mut channel, service, payload)).await?
}

async fn serve_short(app: &AppHandle, state: &AppState, binding: &PeerBinding, channel: &mut Channel, service: u8, payload: &[u8]) -> Result<()> {
    let response = match service {
        DIAGNOSTICS if payload.is_empty() => {
            ensure!(authorized(
                &state.lan,
                &state.store.lock().await.value,
                binding,
                service
            ));
            let dir = app.path().app_log_dir()?;
            let log = tokio::task::spawn_blocking(move || crate::diagnostics::tail(&dir)).await??;
            let mut response = vec![1];
            response.extend_from_slice(log.as_bytes());
            response
        }
        CLIPBOARD => {
            let text = std::str::from_utf8(payload)?.to_owned();
            let store = state.store.lock().await;
            ensure!(authorized(&state.lan, &store.value, binding, service));
            let clipboard = state.clipboard.clone();
            let binding = binding.clone();
            tokio::task::spawn_blocking(move || clipboard.apply(&binding, &text)).await??;
            return channel.write(&[1]).await;
        }
        _ => anyhow::bail!("unknown service"),
    };
    let store = state.store.lock().await;
    ensure!(authorized(&state.lan, &store.value, binding, service));
    channel.write(&response).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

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
        let (client, server) = tokio::join!(async {
            Channel::open(TcpStream::connect(address).await.unwrap(), &a, &ab, true).await
        }, async {
            Channel::open(listener.accept().await.unwrap().0, &b, &ba, false).await
        });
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
    fn file_access_and_logs_are_opt_in() {
        let stored: crate::store::Stored = serde_json::from_str(r#"{"shareInput":false}"#).unwrap();
        assert!(enabled(stored.sharing, CLIPBOARD));
        assert!(stored.sharing.input);
        assert!(!enabled(stored.sharing, DIAGNOSTICS));
        assert!(!stored.clipboard_files);
        assert!(!enabled(stored.sharing, 0));
    }
}
