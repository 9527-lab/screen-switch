//! Authenticated, bounded control connection for one paired monitor switch.
//! Only the initiating app writes DDC. Deskflow separately authenticates both
//! endpoints using the certificate fingerprints carried in these signed frames.
use crate::{
    commands::AppState,
    device::DeviceIdentity,
    lan::{Lan, PeerBinding, Port},
    sharing::{is_host, Offer},
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tauri::{AppHandle, Manager};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    time::timeout,
};
use uuid::Uuid;

const CONTROL_PORT: u16 = 48219; // TCP; discovery and display readiness use UDP.
const MAX_FRAME: usize = 2048;
const NETWORK: Duration = Duration::from_secs(5);
const FINISH: Duration = Duration::from_secs(18);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Message {
    Prepare {
        target: Uuid,
        offer: Offer,
        expected_port: Port,
        own_port: Port,
        active_host: Option<Uuid>,
    },
    Accepted {
        offer: Offer,
        host: Uuid,
    },
    Connected,
    Route,
    Routed,
    Complete,
    Finished,
}

#[derive(Debug, Serialize, Deserialize)]
struct ContextId {
    nonce: Uuid,
    transition: Uuid,
    from: Uuid,
    to: Uuid,
    pairing_id: Option<Uuid>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Frame {
    context: ContextId,
    message: Message,
    signature: String,
}

impl Frame {
    fn canonical(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&(
            "screenswitch/input-control/v2",
            &self.context,
            &self.message,
        ))?)
    }

    fn verify(
        &self,
        local: Uuid,
        binding: &PeerBinding,
        nonce: Uuid,
        transition: Option<Uuid>,
    ) -> Result<()> {
        ensure!(
            self.context.from == binding.peer.id
                && self.context.to == local
                && self.context.pairing_id == binding.pairing_id
                && self.context.nonce == nonce
                && !self.context.transition.is_nil()
                && transition.map_or(true, |value| value == self.context.transition),
            "invalid context"
        );
        DeviceIdentity::verify(
            &binding.peer.id.to_string(),
            &binding.peer.public_key,
            &self.canonical()?,
            &self.signature,
        )
    }
}

pub struct Control {
    stream: TcpStream,
    nonce: Uuid,
    transition: Uuid,
    binding: PeerBinding,
    releases_host: bool,
}

impl Control {
    async fn send(&mut self, lan: &Lan, message: Message) -> Result<()> {
        let mut frame = Frame {
            context: ContextId {
                nonce: self.nonce,
                transition: self.transition,
                from: lan.local().id,
                to: self.binding.peer.id,
                pairing_id: self.binding.pairing_id,
            },
            message,
            signature: String::new(),
        };
        frame.signature = lan.sign(&frame.canonical()?);
        let bytes = serde_json::to_vec(&frame)?;
        ensure!(bytes.len() <= MAX_FRAME, "frame too large");
        timeout(NETWORK, async {
            self.stream.write_u16(bytes.len() as u16).await?;
            self.stream.write_all(&bytes).await
        })
        .await??;
        Ok(())
    }

    async fn frame(stream: &mut TcpStream, deadline: Duration) -> Result<Frame> {
        timeout(deadline, async {
            let len = stream.read_u16().await? as usize;
            ensure!((1..=MAX_FRAME).contains(&len), "invalid frame length");
            let mut bytes = vec![0; len];
            stream.read_exact(&mut bytes).await?;
            Ok(serde_json::from_slice(&bytes)?)
        })
        .await?
    }

    async fn recv(&mut self, lan: &Lan, deadline: Duration) -> Result<Message> {
        let frame = Self::frame(&mut self.stream, deadline).await?;
        frame.verify(
            lan.local().id,
            &self.binding,
            self.nonce,
            Some(self.transition),
        )?;
        Ok(frame.message)
    }

    pub async fn prepare(
        state: &AppState,
        binding: PeerBinding,
        address: SocketAddr,
        transition: Uuid,
        target: Uuid,
        own_port: Port,
        expected_port: Port,
    ) -> Result<Self> {
        let offer = state.sharing.offer().await?;
        let local = state.lan.local().id;
        let peer_id = binding.peer.id;
        let active_host = state.sharing.active_host(peer_id, local).await;
        let mut stream = timeout(
            NETWORK,
            TcpStream::connect(SocketAddr::new(address.ip(), CONTROL_PORT)),
        )
        .await??;
        let mut nonce = [0; 16];
        timeout(NETWORK, stream.read_exact(&mut nonce)).await??;
        let mut control = Self {
            stream,
            nonce: Uuid::from_bytes(nonce),
            transition,
            binding,
            releases_host: false,
        };
        control
            .send(
                &state.lan,
                Message::Prepare {
                    target,
                    offer: offer.clone(),
                    expected_port,
                    own_port,
                    active_host,
                },
            )
            .await?;
        let Message::Accepted { offer: peer, host } = control.recv(&state.lan, NETWORK).await?
        else {
            anyhow::bail!("expected acceptance");
        };
        ensure!(host == local || host == peer_id, "invalid host");
        control.releases_host = target == host;
        let local_host = is_host(&offer, &peer, host == local).map_err(anyhow::Error::msg)?;
        ensure!(local_host == (host == local), "unsupported host");
        state
            .sharing
            .prepare(
                state.lan.local().id,
                control.binding.peer.id,
                address.ip(),
                peer,
                local_host,
                transition,
            )
            .await?;
        state.sharing.wait_connected(transition).await?;
        ensure!(
            control.recv(&state.lan, NETWORK).await? == Message::Connected,
            "peer not connected"
        );
        if local_host {
            state.sharing.route(transition, target).await?;
        }
        control.send(&state.lan, Message::Route).await?;
        ensure!(
            control.recv(&state.lan, NETWORK).await? == Message::Routed,
            "not routed"
        );
        Ok(control)
    }

    pub async fn finish(mut self, lan: &Lan) -> Result<bool> {
        self.send(lan, Message::Complete).await?;
        ensure!(
            self.recv(lan, NETWORK).await? == Message::Finished,
            "not committed on peer"
        );
        Ok(self.releases_host)
    }
}

pub async fn run(app: AppHandle, listener: TcpListener) {
    let slots = Arc::new(Semaphore::new(8));
    while let Ok((stream, addr)) = listener.accept().await {
        let Ok(slot) = slots.clone().try_acquire_owned() else {
            continue;
        };
        let app = app.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let state = app.state::<AppState>();
            if serve(&state, stream, addr).await.is_err() {
                tracing::warn!(target: "screenswitch", event = "input_control_ended_without_commit");
            }
        });
    }
}

pub async fn listener() -> std::io::Result<TcpListener> {
    TcpListener::bind((Ipv4Addr::UNSPECIFIED, CONTROL_PORT)).await
}

async fn serve(state: &AppState, mut stream: TcpStream, address: SocketAddr) -> Result<()> {
    let nonce = Uuid::new_v4();
    timeout(NETWORK, stream.write_all(nonce.as_bytes())).await??;
    let frame = Control::frame(&mut stream, NETWORK).await?;
    // Do not queue an incoming switch behind a local one. If the users try
    // simultaneously both attempts fail without touching the monitor.
    let _ddc = state
        .ddc_access
        .try_lock()
        .context("switch already in progress")?;
    let (binding, local_port) = {
        let store = state.store.lock().await;
        ensure!(store.value.sharing.input, "sharing disabled");
        (
            store.value.peer_binding.clone().context("no peer")?,
            Port::from_config(&store.value.config).context("local source missing")?,
        )
    };
    let local = state.lan.local().id;
    frame.verify(local, &binding, nonce, None)?;
    let Message::Prepare {
        target,
        offer,
        expected_port,
        own_port,
        active_host,
    } = frame.message
    else {
        anyhow::bail!("expected prepare");
    };
    let transition = frame.context.transition;
    ensure!(
        target == local || target == binding.peer.id,
        "invalid target"
    );
    ensure!(
        expected_port == local_port && own_port.value != 0,
        "sources changed"
    );
    let own = state.sharing.offer().await?;
    let peer = binding.peer.id;
    ensure!(
        active_host.map_or(true, |host| host == local || host == peer),
        "invalid host"
    );
    let chosen = state
        .sharing
        .active_host(peer, local)
        .await
        .or(active_host)
        .unwrap_or(peer);
    let local_host = is_host(&own, &offer, chosen == local).map_err(anyhow::Error::msg)?;
    let host = if local_host { local } else { peer };
    let mut control = Control {
        stream,
        transition,
        binding,
        nonce,
        releases_host: target == host,
    };
    tracing::info!(target: "screenswitch", event = "input_prepare_verified", %transition, host = local_host);
    let result: Result<()> = async {
        control
            .send(&state.lan, Message::Accepted { offer: own, host })
            .await?;
        state
            .sharing
            .prepare(
                local,
                control.binding.peer.id,
                address.ip(),
                offer,
                local_host,
                transition,
            )
            .await?;
        state.sharing.wait_connected(transition).await?;
        control.send(&state.lan, Message::Connected).await?;
        ensure!(
            control.recv(&state.lan, NETWORK).await? == Message::Route,
            "expected route"
        );
        if local_host {
            state.sharing.route(transition, target).await?;
        }
        control.send(&state.lan, Message::Routed).await?;
        ensure!(
            control.recv(&state.lan, FINISH).await? == Message::Complete,
            "expected complete"
        );
        control.send(&state.lan, Message::Finished).await?;
        tracing::info!(target: "screenswitch", event = "input_switch_committed", %transition);
        Ok(())
    }
    .await;
    if result.is_err() {
        tracing::warn!(target: "screenswitch", event = "input_switch_aborted", %transition);
    }
    if result.is_err() || control.releases_host {
        state.sharing.stop().await;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device() -> Lan {
        let file = std::env::temp_dir().join(format!("screenswitch-test-{}.json", Uuid::new_v4()));
        let identity = DeviceIdentity::load_or_create(&file).unwrap();
        std::fs::remove_file(file).unwrap();
        Lan::new(identity).unwrap()
    }

    #[test]
    fn signatures_bind_the_pair_challenge_transition_and_phase() {
        let sender = device();
        let receiver = device();
        let stranger = device();
        let nonce = Uuid::new_v4();
        let transition = Uuid::new_v4();
        let binding = PeerBinding::new(sender.local().clone());
        let mut frame = Frame {
            context: ContextId {
                nonce,
                transition,
                from: sender.local().id,
                to: receiver.local().id,
                pairing_id: binding.pairing_id,
            },
            message: Message::Route,
            signature: String::new(),
        };
        frame.signature = sender.sign(&frame.canonical().unwrap());
        assert!(frame
            .verify(receiver.local().id, &binding, nonce, Some(transition))
            .is_ok());
        assert!(frame
            .verify(
                receiver.local().id,
                &binding,
                Uuid::new_v4(),
                Some(transition)
            )
            .is_err());
        assert!(frame
            .verify(receiver.local().id, &binding, nonce, Some(Uuid::new_v4()))
            .is_err());
        assert!(frame
            .verify(
                receiver.local().id,
                &PeerBinding::new(stranger.local().clone()),
                nonce,
                Some(transition)
            )
            .is_err());
        frame.message = Message::Complete;
        assert!(frame
            .verify(receiver.local().id, &binding, nonce, Some(transition))
            .is_err());
    }
}
