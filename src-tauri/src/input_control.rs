//! Authenticated, bounded control connection for one paired monitor switch.
//! Only the initiating app writes DDC. Deskflow separately authenticates both
//! endpoints using the certificate fingerprints carried in these signed frames.
use crate::{
    commands::{record_switch, AppState, DesiredInputSession, Side},
    device::DeviceIdentity,
    lan::{InputAlert, Lan, PeerBinding, Port},
    sharing::{host_for_target, EngineHealth, EngineRole, Offer, RouteFailure},
    store::SwitchRecord,
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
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

pub(crate) const CONTROL_PORT: u16 = 48219; // TCP; discovery and display readiness use UDP.
const MAX_FRAME: usize = 2048;
const NETWORK: Duration = Duration::from_secs(8);
const FINISH: Duration = Duration::from_secs(20);
const SWITCH_LOCK_GRACE: Duration = Duration::from_millis(2500);
const MAX_NEGOTIATE_ATTEMPTS: usize = 3;

/// Stable diagnostic stages; do not emit raw socket errors or Deskflow output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    LocalOffer,
    ControlConnect,
    Challenge,
    PrepareWrite,
    PeerAcceptance,
    PrepareRead,
    SwitchBusy,
    PairingState,
    PrepareVerify,
    RoleAgreement,
    #[cfg(windows)]
    FirewallPreflight,
    EngineStart,
    EngineConnect,
    InputRoute,
    Commit,
}

impl std::fmt::Display for Stage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

pub(crate) fn failure_stage(error: &anyhow::Error) -> Option<Stage> {
    error.downcast_ref::<Stage>().copied()
}

// Re-check immediately before starting a listener: the firewall state may
// have changed since the readiness probe.
#[cfg(windows)]
async fn check_host_firewall(state: &AppState, local_host: bool) -> Result<()> {
    if local_host {
        if let Some(issue) = crate::permissions::deskflow_firewall_issue(state).await {
            tracing::warn!(target: "screenswitch", event = "input_engine_firewall_blocked", ?issue);
            return Err(
                anyhow::anyhow!("Deskflow firewall not ready").context(Stage::FirewallPreflight)
            );
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Message {
    Prepare {
        target: Uuid,
        offer: Offer,
        expected_port: Port,
        own_port: Port,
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
    Failed(RouteFailure),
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
            "screenswitch/input-control/v3",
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
}

async fn local_offer(state: &AppState) -> Result<Offer> {
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut offer = state.sharing.offer().await?;
    #[cfg(target_os = "macos")]
    {
        let store = state.store.lock().await;
        offer.reverse_mouse_scroll = store.value.sharing.input && store.value.reverse_mouse_scroll;
    }
    Ok(offer)
}

async fn engine_role(
    state: &AppState,
    binding: &PeerBinding,
    local_is_host: bool,
    peer_offer: &Offer,
) -> EngineRole {
    // Only the persisted, authenticated peer identity determines its platform.
    let local_platform = &state.lan.local().platform;
    let (local_reverse, local_key_map, host_shortcut) = {
        let store = state.store.lock().await;
        #[cfg(target_os = "macos")]
        let (reverse, key_map) = (
            store.value.sharing.input && store.value.reverse_mouse_scroll,
            (store.value.sharing.input && store.value.macos_key_map_enabled)
                .then_some(store.value.macos_key_map),
        );
        #[cfg(not(target_os = "macos"))]
        let (reverse, key_map) = (false, None);
        let shortcut = if local_is_host && store.value.shortcut_enabled {
            crate::sharing::deskflow_keystroke(&store.value.config.shortcut, local_platform)
        } else {
            None
        };
        (reverse, key_map, shortcut)
    };
    EngineRole::for_sharing(
        local_is_host,
        local_platform,
        &binding.peer.platform,
        local_reverse,
        peer_offer.reverse_mouse_scroll,
        host_shortcut,
        local_key_map,
    )
}

async fn sequence_shortcut_handoff<T, SetYield, SetYieldFut, PrepareFut>(
    yield_shortcut: bool,
    mut set_yield: SetYield,
    prepare: PrepareFut,
) -> T
where
    SetYield: FnMut(bool) -> SetYieldFut,
    SetYieldFut: std::future::Future<Output = ()>,
    PrepareFut: std::future::Future<Output = T>,
{
    if yield_shortcut {
        // Release the OS hotkey before Deskflow Server starts and calls RegisterHotKey.
        set_yield(true).await;
    }
    let result = prepare.await;
    if !yield_shortcut {
        // Reclaim the OS hotkey only after `sharing.prepare` has terminated any
        // previous Deskflow Server process that was still holding RegisterHotKey.
        set_yield(false).await;
    }
    result
}

async fn prepare_engine(
    app: &AppHandle,
    state: &AppState,
    local: Uuid,
    peer_id: Uuid,
    address: std::net::IpAddr,
    offer: Offer,
    role: EngineRole,
    transition: Uuid,
) -> Result<()> {
    let yield_shortcut = role.host_shortcut().is_some();
    sequence_shortcut_handoff(
        yield_shortcut,
        |yielded| crate::shortcut::set_host_yielded(app, state, yielded),
        async {
            state
                .sharing
                .prepare(local, peer_id, address, offer, role, transition)
                .await
                .context(Stage::EngineStart)
        },
    )
    .await
}

pub(crate) async fn negotiate_with_retry(
    app: &AppHandle,
    state: &AppState,
    binding: PeerBinding,
    address: SocketAddr,
    transition: Uuid,
    target: Uuid,
    own_port: Port,
    expected_port: Port,
) -> Result<()> {
    let mut last_error = None;
    for attempt in 1..=MAX_NEGOTIATE_ATTEMPTS {
        let peer_addr = state.lan.peer_address(&binding).unwrap_or(address);
        let result = async {
            let control = Control::prepare(
                app,
                state,
                binding.clone(),
                peer_addr,
                transition,
                target,
                own_port.clone(),
                expected_port.clone(),
            )
            .await?;
            control.finish(&state.lan).await
        }
        .await;
        match result {
            Ok(()) => {
                if attempt > 1 {
                    tracing::info!(
                        target: "screenswitch",
                        event = "input_negotiate_retry_succeeded",
                        %transition,
                        attempt
                    );
                }
                return Ok(());
            }
            Err(error) => {
                state.sharing.stop().await;
                crate::shortcut::set_host_yielded(app, state, false).await;
                if matches!(
                    error.downcast_ref::<RouteFailure>(),
                    Some(RouteFailure::MacAccessibility | RouteFailure::SessionSuperseded)
                ) {
                    return Err(error);
                }
                tracing::warn!(
                    target: "screenswitch",
                    event = "input_negotiate_attempt_failed",
                    %transition,
                    attempt,
                    stage = ?failure_stage(&error)
                );
                last_error = Some(error);
                if attempt < MAX_NEGOTIATE_ATTEMPTS {
                    tokio::time::sleep(Duration::from_millis(280 * attempt as u64)).await;
                }
            }
        }
    }
    Err(last_error.unwrap_or_else(|| anyhow::anyhow!("input negotiation failed")))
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
        match frame.message {
            Message::Failed(reason) => Err(reason.into()),
            message => Ok(message),
        }
    }

    pub async fn prepare(
        app: &AppHandle,
        state: &AppState,
        binding: PeerBinding,
        address: SocketAddr,
        transition: Uuid,
        target: Uuid,
        own_port: Port,
        expected_port: Port,
    ) -> Result<Self> {
        let offer = local_offer(state).await.context(Stage::LocalOffer)?;
        let local = state.lan.local().id;
        let peer_id = binding.peer.id;
        ensure!(target == local || target == peer_id, "invalid target");
        let mut stream = timeout(
            NETWORK,
            TcpStream::connect(SocketAddr::new(address.ip(), CONTROL_PORT)),
        )
        .await
        .context(Stage::ControlConnect)?
        .context(Stage::ControlConnect)?;
        let _ = stream.set_nodelay(true);
        let mut nonce = [0; 16];
        timeout(NETWORK, stream.read_exact(&mut nonce))
            .await
            .context(Stage::Challenge)?
            .context(Stage::Challenge)?;
        let mut control = Self {
            stream,
            nonce: Uuid::from_bytes(nonce),
            transition,
            binding,
        };
        control
            .send(
                &state.lan,
                Message::Prepare {
                    target,
                    offer: offer.clone(),
                    expected_port,
                    own_port,
                },
            )
            .await
            .context(Stage::PrepareWrite)?;
        let Message::Accepted { offer: peer, host } = control
            .recv(&state.lan, NETWORK)
            .await
            .context(Stage::PeerAcceptance)?
        else {
            return Err(anyhow::anyhow!("expected acceptance").context(Stage::PeerAcceptance));
        };
        let local_host = host_for_target(&offer, &peer, target == local)
            .map_err(anyhow::Error::msg)
            .context(Stage::RoleAgreement)?;
        if host != if local_host { local } else { peer_id } {
            return Err(anyhow::anyhow!("unexpected host").context(Stage::RoleAgreement));
        }
        #[cfg(windows)]
        check_host_firewall(state, local_host).await?;
        tracing::info!(target: "screenswitch", event = "input_peer_accepted", %transition, host = local_host);
        let role = engine_role(state, &control.binding, local_host, &peer).await;
        prepare_engine(
            app,
            state,
            local,
            peer_id,
            address.ip(),
            peer.clone(),
            role,
            transition,
        )
        .await?;
        // Listen for authenticated peer failure even before the TLS session is up.
        tokio::try_join!(state.sharing.wait_connected(transition), async {
            ensure!(
                control.recv(&state.lan, NETWORK).await? == Message::Connected,
                "peer not connected"
            );
            Ok(())
        })
        .context(Stage::EngineConnect)?;
        async {
            if local_host {
                state.sharing.route(transition, target).await?;
            }
            control.send(&state.lan, Message::Route).await?;
            ensure!(
                control.recv(&state.lan, NETWORK).await? == Message::Routed,
                "not routed"
            );
            Ok(())
        }
        .await
        .context(Stage::InputRoute)?;
        Ok(control)
    }

    pub async fn finish(mut self, lan: &Lan) -> Result<()> {
        async {
            self.send(lan, Message::Complete).await?;
            ensure!(
                self.recv(lan, NETWORK).await? == Message::Finished,
                "not committed on peer"
            );
            Ok(())
        }
        .await
        .context(Stage::Commit)?;
        tracing::info!(target: "screenswitch", event = "input_switch_committed", transition = %self.transition);
        Ok(())
    }
}

pub async fn run(app: AppHandle, listener: TcpListener) {
    let slots = Arc::new(Semaphore::new(8));
    while let Ok((stream, addr)) = listener.accept().await {
        let _ = stream.set_nodelay(true);
        let Ok(slot) = slots.clone().try_acquire_owned() else {
            continue;
        };
        let app = app.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let state = app.state::<AppState>();
            if let Err(error) = serve(&app, &state, stream, addr).await {
                tracing::warn!(target: "screenswitch", event = "input_control_ended_without_commit",
                    stage = ?failure_stage(&error));
            }
        });
    }
}

pub async fn listener() -> std::io::Result<TcpListener> {
    TcpListener::bind((Ipv4Addr::UNSPECIFIED, CONTROL_PORT)).await
}

async fn serve(
    app: &AppHandle,
    state: &AppState,
    mut stream: TcpStream,
    address: SocketAddr,
) -> Result<()> {
    let nonce = Uuid::new_v4();
    timeout(NETWORK, stream.write_all(nonce.as_bytes()))
        .await
        .context(Stage::Challenge)?
        .context(Stage::Challenge)?;
    let frame = Control::frame(&mut stream, NETWORK)
        .await
        .context(Stage::PrepareRead)?;
    // Allow the just-received Applied notice to release DDC access, but never
    // wait for an entire independent local switch (it may be waiting for us).
    let _ddc = timeout(SWITCH_LOCK_GRACE, state.ddc_access.lock())
        .await
        .context(Stage::SwitchBusy)?;
    let (binding, local_port) = {
        let store = state.store.lock().await;
        if !store.value.sharing.input {
            return Err(anyhow::anyhow!("sharing disabled").context(Stage::PairingState));
        }
        (
            store
                .value
                .peer_binding
                .clone()
                .context("no peer")
                .context(Stage::PairingState)?,
            Port::from_config(&store.value.config)
                .context("local source missing")
                .context(Stage::PairingState)?,
        )
    };
    let local = state.lan.local().id;
    frame
        .verify(local, &binding, nonce, None)
        .context(Stage::PrepareVerify)?;
    let Message::Prepare {
        target,
        offer,
        expected_port,
        own_port,
    } = frame.message
    else {
        return Err(anyhow::anyhow!("expected prepare").context(Stage::PrepareRead));
    };
    let transition = frame.context.transition;
    if (target != local && target != binding.peer.id)
        || expected_port != local_port
        || own_port.value == 0
    {
        return Err(
            anyhow::anyhow!("invalid target or sources changed").context(Stage::PairingState)
        );
    }
    let mut control = Control {
        stream,
        transition,
        binding,
        nonce,
    };
    let side = if target == local {
        Side::Local
    } else {
        Side::Peer
    };
    let expected = SwitchRecord { side, transition };
    let already_applied = {
        let targets = state.targets.lock().await;
        let matches = targets.record == Some(expected);
        if (matches && targets.route_released) || crate::system_wake::system_asleep() {
            let _ = control
                .send(&state.lan, Message::Failed(RouteFailure::SessionSuperseded))
                .await;
            return Err(anyhow::anyhow!("input route released").context(Stage::PairingState));
        }
        matches
    };
    if !already_applied {
        if !state.wake_sync.has_peer(transition, Instant::now()) {
            let _ = control
                .send(&state.lan, Message::Failed(RouteFailure::SessionSuperseded))
                .await;
            return Err(anyhow::anyhow!("no matching display handoff").context(Stage::PairingState));
        }
        // A signed Prepare is sent only after a successful DDC write. It can
        // arrive before the UDP Applied, so settle the same reserved switch.
        state.wake_sync.cancel_peer(transition);
        record_switch(app, state, transition, side).await;
    }
    let own = local_offer(state).await.context(Stage::LocalOffer)?;
    let peer = control.binding.peer.id;
    let local_host = host_for_target(&own, &offer, target == local)
        .map_err(anyhow::Error::msg)
        .context(Stage::RoleAgreement)?;
    let host = if local_host { local } else { peer };
    let saved_binding = control.binding.clone();
    let saved_local_port = local_port.clone();
    let saved_peer_port = own_port.clone();
    tracing::info!(target: "screenswitch", event = "input_prepare_verified", %transition, host = local_host);
    let result: Result<()> = async {
        #[cfg(windows)]
        check_host_firewall(state, local_host).await?;
        control
            .send(&state.lan, Message::Accepted { offer: own, host })
            .await
            .context(Stage::PeerAcceptance)?;
        let role = engine_role(state, &control.binding, local_host, &offer).await;
        prepare_engine(
            app,
            state,
            local,
            peer,
            address.ip(),
            offer.clone(),
            role,
            transition,
        )
        .await?;
        state
            .sharing
            .wait_connected(transition)
            .await
            .context(Stage::EngineConnect)?;
        async {
            control.send(&state.lan, Message::Connected).await?;
            ensure!(
                control.recv(&state.lan, NETWORK).await? == Message::Route,
                "expected route"
            );
            if local_host {
                state.sharing.route(transition, target).await?;
            }
            control.send(&state.lan, Message::Routed).await?;
            Ok(())
        }
        .await
        .context(Stage::InputRoute)?;
        async {
            ensure!(
                control.recv(&state.lan, FINISH).await? == Message::Complete,
                "expected complete"
            );
            control.send(&state.lan, Message::Finished).await
        }
        .await
        .context(Stage::Commit)?;
        tracing::info!(target: "screenswitch", event = "input_switch_committed", %transition);
        if local_host {
            state.targets.lock().await.desired_input = Some(DesiredInputSession {
                transition,
                binding: saved_binding.clone(),
                peer_address: address,
                target_id: target,
                local_port: saved_local_port.clone(),
                peer_port: saved_peer_port.clone(),
            });
        } else {
            state.targets.lock().await.desired_input = None;
        }
        Ok(())
    }
    .await;
    if let Err(error) = &result {
        tracing::warn!(target: "screenswitch", event = "input_switch_aborted", %transition,
            stage = ?failure_stage(error));
        let alert = match error.downcast_ref::<RouteFailure>() {
            Some(&RouteFailure::MacAccessibility) => {
                let _ = control
                    .send(&state.lan, Message::Failed(RouteFailure::MacAccessibility))
                    .await;
                InputAlert::MacPermission
            }
            Some(&reason) => {
                let _ = control.send(&state.lan, Message::Failed(reason)).await;
                InputAlert::Failed
            }
            None => InputAlert::Failed,
        };
        state.sharing.stop().await;
        crate::shortcut::set_host_yielded(app, state, false).await;
        if !local_host {
            let app = app.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(2400)).await;
                let state = app.state::<AppState>();
                let still_local = state.targets.lock().await.record == Some(expected);
                if still_local && state.sharing.health().await != EngineHealth::Healthy {
                    crate::commands::show_input_alert_overlay(&app, &state, alert).await;
                }
            });
        }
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
    fn diagnostic_stage_preserves_the_accessibility_failure() {
        let error =
            anyhow::Error::new(RouteFailure::MacAccessibility).context(Stage::EngineConnect);
        assert_eq!(failure_stage(&error), Some(Stage::EngineConnect));
        assert_eq!(
            error.downcast_ref::<RouteFailure>(),
            Some(&RouteFailure::MacAccessibility)
        );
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

    #[tokio::test]
    async fn handoff_releases_before_host_start_and_reclaims_after_receiver_start() {
        let log = std::sync::Mutex::new(Vec::new());
        sequence_shortcut_handoff(
            true,
            |yielded| {
                let log = &log;
                async move { log.lock().unwrap().push(format!("yield:{yielded}")) }
            },
            async { log.lock().unwrap().push("prepare:host".into()) },
        )
        .await;
        sequence_shortcut_handoff(
            false,
            |yielded| {
                let log = &log;
                async move { log.lock().unwrap().push(format!("yield:{yielded}")) }
            },
            async { log.lock().unwrap().push("prepare:receiver".into()) },
        )
        .await;
        assert_eq!(
            *log.lock().unwrap(),
            vec![
                "yield:true",
                "prepare:host",
                "prepare:receiver",
                "yield:false"
            ]
        );
    }
}
