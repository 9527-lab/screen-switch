//! A short-lived, mutually confirmed pairing session. The four digits are a
//! comparison code, not a password: the initiator commits before the responder
//! chooses a challenge, and the two people/screens compare the result in person.
use super::{LanDevice, PeerBinding, Ports, SERVICE};
use crate::{device::DeviceIdentity, model::Config};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::VecDeque, net::SocketAddr, time::Duration};
use tokio::time::Instant;
use uuid::Uuid;

const SESSION_TTL: Duration = Duration::from_secs(90);
const RETRY_GRACE: Duration = Duration::from_secs(12);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "lowercase")]
pub(super) enum Step {
    Offer { commitment: [u8; 32], ports: Ports },
    Answer { salt: Uuid, ports: Ports },
    Reveal { salt: Uuid },
    Confirm { saved: bool },
    Reject { reason: Issue },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Issue {
    Ports,
    Bound,
    Cancelled,
    Expired,
    Save,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Message {
    pub(super) session: Uuid,
    pub(super) from: LanDevice,
    to: Uuid,
    pub(super) step: Step,
}

impl Message {
    pub(super) fn new(session: Uuid, from: LanDevice, to: Uuid, step: Step) -> Self {
        Self {
            session,
            from,
            to,
            step,
        }
    }

    fn bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&(SERVICE, "pair", self)).expect("serializable pairing message")
    }

    pub(super) fn sign(&self, identity: &DeviceIdentity) -> String {
        identity.sign_hex(&self.bytes())
    }

    pub(super) fn verify(&self, local: Uuid, signature: &str) -> Result<()> {
        ensure!(
            self.to == local
                && self.from.id != local
                && self.from.valid()
                && !self.session.is_nil()
        );
        DeviceIdentity::verify(
            &self.from.id.to_string(),
            &self.from.public_key,
            &self.bytes(),
            signature,
        )
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    id: Uuid,
    peer: LanDevice,
    pub(super) code: Option<String>,
    confirmed: bool,
}

struct Session {
    id: Uuid,
    binding: PeerBinding,
    address: SocketAddr,
    deadline: Instant,
    // No commitment means this side initiated the request.
    commitment: Option<[u8; 32]>,
    salt: Uuid,
    peer_salt: Option<Uuid>,
    peer_ports: Option<Ports>,
    code: Option<String>,
    confirmed: bool,
    peer_confirmed: bool,
    saved: bool,
    peer_saved: bool,
    finish_at: Option<Instant>,
}

fn commit(id: Uuid, salt: Uuid) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"screenswitch-pair-commit-v1");
    hash.update(id.as_bytes());
    hash.update(salt.as_bytes());
    hash.finalize().into()
}

impl Session {
    fn new(id: Uuid, mut binding: PeerBinding, address: SocketAddr, now: Instant) -> Self {
        binding.last_address = Some(address);
        Self {
            id,
            binding,
            address,
            deadline: now + SESSION_TTL,
            commitment: None,
            salt: Uuid::new_v4(),
            peer_salt: None,
            peer_ports: None,
            code: None,
            confirmed: false,
            peer_confirmed: false,
            saved: false,
            peer_saved: false,
            finish_at: None,
        }
    }

    fn install_code(&mut self, local: &LanDevice, peer_salt: Uuid, peer_ports: Ports) {
        // Both sides hash the same ordered transcript, including the exact keys
        // and port mappings they'll pin. No PIN is sent over the wire.
        let local = (local.id, &local.public_key, self.salt, &self.binding.ports);
        let peer = (
            self.binding.peer.id,
            &self.binding.peer.public_key,
            peer_salt,
            &peer_ports,
        );
        let (initiator, responder) = if self.commitment.is_none() {
            (local, peer)
        } else {
            (peer, local)
        };
        let transcript =
            serde_json::to_vec(&(SERVICE, "pair-code", self.id, initiator, responder)).unwrap();
        let digest = Sha256::digest(transcript);
        let value = u32::from_be_bytes(digest[..4].try_into().unwrap()) % 10_000;
        self.code = Some(format!("{value:04}"));
        self.peer_salt = Some(peer_salt);
        self.peer_ports = Some(peer_ports);
    }

    fn frames(&self) -> Vec<Step> {
        let step = match (self.commitment, self.peer_salt) {
            (None, None) => Step::Offer {
                commitment: commit(self.id, self.salt),
                ports: self.binding.ports.clone(),
            },
            (None, Some(_)) => Step::Reveal { salt: self.salt },
            (Some(_), _) => Step::Answer {
                salt: self.salt,
                ports: self.binding.ports.clone(),
            },
        };
        let mut frames = vec![step];
        if self.confirmed {
            frames.push(Step::Confirm { saved: self.saved });
        }
        frames
    }
}

#[derive(Default)]
pub(super) struct Room {
    active: Option<Session>,
    recent: VecDeque<(Uuid, Instant)>,
    pub(super) issue: Option<Issue>,
}

impl Room {
    fn close(&mut self, now: Instant, issue: Option<Issue>) -> Option<Session> {
        let active = self.active.take()?;
        if self.recent.len() >= 64 {
            self.recent.pop_front();
        }
        self.recent.push_back((active.id, now + SESSION_TTL));
        self.issue = issue;
        Some(active)
    }

    pub(super) fn expire(&mut self, now: Instant) {
        self.recent.retain(|&(_, expiry)| now < expiry);
        if let Some(active) = &self.active {
            if active.finish_at.is_some_and(|finish| now >= finish) || now >= active.deadline {
                let issue = (!active.saved).then_some(Issue::Expired);
                self.close(now, issue);
            }
        }
    }

    pub(super) fn begin(
        &mut self,
        peer: LanDevice,
        address: SocketAddr,
        config: &Config,
        now: Instant,
    ) -> Result<()> {
        self.expire(now);
        ensure!(
            self.active.is_none(),
            "已在配对 / Pairing already in progress"
        );
        let binding = PeerBinding::new(peer, config).context("Missing input mapping")?;
        self.active = Some(Session::new(Uuid::new_v4(), binding, address, now));
        self.issue = None;
        Ok(())
    }

    pub(super) fn pending(&self) -> Option<Pending> {
        self.active
            .as_ref()
            .filter(|session| !session.saved)
            .map(|session| Pending {
                id: session.id,
                peer: session.binding.peer.clone(),
                code: session.code.clone(),
                confirmed: session.confirmed,
            })
    }

    pub(super) fn confirm(&mut self, id: Uuid, config: &Config, now: Instant) -> Result<()> {
        self.expire(now);
        let session = self
            .active
            .as_mut()
            .filter(|session| session.id == id && session.code.is_some())
            .context("配对已失效 / Pairing request is no longer active")?;
        ensure!(
            session.binding.matches(config),
            "输入源已更改 / Input mapping changed"
        );
        session.confirmed = true;
        Ok(())
    }

    pub(super) fn cancel(
        &mut self,
        id: Option<Uuid>,
        now: Instant,
    ) -> Option<(Uuid, Uuid, SocketAddr)> {
        let session = self.active.as_ref()?;
        if id.is_some_and(|id| id != session.id || session.saved) {
            return None;
        }
        let session = self.close(now, None)?;
        Some((session.id, session.binding.peer.id, session.address))
    }

    pub(super) fn ready_to_save(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|s| s.confirmed && s.peer_confirmed && !s.saved)
    }

    pub(super) fn binding_to_save(&self) -> Option<&PeerBinding> {
        self.ready_to_save()
            .then(|| &self.active.as_ref().unwrap().binding)
    }

    pub(super) fn saved(&mut self, now: Instant) {
        if let Some(session) = &mut self.active {
            session.saved = true;
            if session.peer_saved {
                session.finish_at = Some(now + RETRY_GRACE);
            }
        }
    }

    pub(super) fn save_failed(&mut self) {
        self.issue = Some(Issue::Save);
    }

    pub(super) fn outgoing(&self, local: &LanDevice) -> Vec<(Message, SocketAddr)> {
        let Some(session) = &self.active else {
            return vec![];
        };
        session
            .frames()
            .into_iter()
            .map(|step| {
                (
                    Message::new(session.id, local.clone(), session.binding.peer.id, step),
                    session.address,
                )
            })
            .collect()
    }

    pub(super) fn interested(&self, message: &Message, accepting: bool) -> bool {
        (accepting
            && matches!(message.step, Step::Offer { .. })
            && !self.recent.iter().any(|(id, _)| *id == message.session))
            || self.active.as_ref().is_some_and(|s| {
                s.id == message.session && s.binding.peer.same_identity(&message.from)
            })
    }

    // The listener verifies the signature before calling this method. It never
    // accepts a second identity while a request is in progress.
    pub(super) fn receive(
        &mut self,
        local: &LanDevice,
        message: Message,
        address: SocketAddr,
        config: &Config,
        accepting: bool,
        bound: bool,
        now: Instant,
    ) -> Option<Step> {
        self.expire(now);
        if !self.interested(&message, accepting) {
            return None;
        }
        if let Step::Offer { commitment, ports } = &message.step {
            if let Some(s) = &self.active {
                // If both users click at once, both sides converge on the lower
                // session ID, but never replace a request that already has a PIN.
                if s.id == message.session
                    || s.commitment.is_some()
                    || s.code.is_some()
                    || !s.binding.peer.same_identity(&message.from)
                    || s.id < message.session
                {
                    return None;
                }
            }
            if !accepting {
                return None;
            }
            if bound {
                return Some(Step::Reject {
                    reason: Issue::Bound,
                });
            }
            let Some(binding) = PeerBinding::new(message.from, config)
                .filter(|b| config.validate().is_ok() && b.ports.reciprocal(ports))
            else {
                return Some(Step::Reject {
                    reason: Issue::Ports,
                });
            };
            self.close(now, None);
            let mut session = Session::new(message.session, binding, address, now);
            session.commitment = Some(*commitment);
            session.peer_ports = Some(ports.clone());
            self.active = Some(session);
            self.issue = None;
            return None;
        }
        let session = self.active.as_mut()?;
        // Keep using the address of this handshake even if UDP packets from an
        // old session are replayed from another address.
        if session.address != address {
            return None;
        }
        match message.step {
            Step::Answer { salt, ports }
                if session.commitment.is_none() && session.code.is_none() =>
            {
                if session.binding.ports.reciprocal(&ports) {
                    session.install_code(local, salt, ports);
                } else {
                    self.close(now, Some(Issue::Ports));
                }
            }
            Step::Reveal { salt }
                if session.code.is_none()
                    && session.commitment == Some(commit(session.id, salt)) =>
            {
                session.install_code(local, salt, session.peer_ports.clone().unwrap());
            }
            Step::Confirm { saved } if session.code.is_some() => {
                session.peer_confirmed = true;
                session.peer_saved |= saved;
                if session.saved && saved && session.finish_at.is_none() {
                    session.finish_at = Some(now + RETRY_GRACE);
                }
            }
            Step::Reject { reason } if !session.saved => {
                self.close(now, Some(reason));
            }
            _ => {}
        }
        None
    }
}
