//! Signed presence and durable unpairing for one specific pairing session.
use super::{Lan, PeerBinding, Port, SERVICE};
use crate::{
    device::DeviceIdentity,
    store::{SharingRevisions, SharingSettings},
};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, net::SocketAddr, time::Duration};
use tokio::time::Instant;
use uuid::Uuid;

const ONLINE_FOR: Duration = Duration::from_secs(15);
const REPLY_FOR: Duration = Duration::from_secs(6);
const MAX_PENDING_PROBES: usize = 6;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RevokedBinding {
    pub binding: PeerBinding,
    pub awaiting_ack: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Action {
    Ping,
    Pong,
    Revoke,
    Revoked,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct LinkMessage {
    pub from: Uuid,
    pub to: Uuid,
    pub pairing_id: Option<Uuid>,
    pub action: Action,
    pub nonce: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<SharingSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revisions: Option<SharingRevisions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<PeerInput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake: Option<crate::wake_manager::PeerWakeState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice_token: Option<Uuid>,
}

impl LinkMessage {
    pub fn new(lan: &Lan, binding: &PeerBinding, action: Action, nonce: Uuid) -> Self {
        Self {
            from: lan.local().id,
            to: binding.peer.id,
            pairing_id: binding.pairing_id,
            action,
            nonce,
            settings: None,
            revisions: None,
            input: None,
            wake: None,
            notice_token: None,
        }
    }

    fn bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&(SERVICE, "link-v2", self)).expect("serializable link message")
    }

    pub fn sign(&self, lan: &Lan) -> String {
        lan.sign(&self.bytes())
    }

    pub fn addresses(&self, binding: &PeerBinding) -> bool {
        self.from == binding.peer.id && self.pairing_id == binding.pairing_id
    }

    pub fn verify(&self, local: Uuid, binding: &PeerBinding, signature: &str) -> Result<()> {
        ensure!(self.to == local && self.addresses(binding));
        ensure!(match self.action {
            Action::Ping | Action::Pong => !self.nonce.is_nil(),
            Action::Revoke | Action::Revoked => self.nonce.is_nil(),
        });
        ensure!(
            match (&self.action, &self.input) {
                (Action::Pong, Some(input)) => input.port.as_ref().map_or(true, Port::valid_label),
                (Action::Pong, None) | (_, Some(_)) => false,
                (_, None) => true,
            },
            "invalid input snapshot"
        );
        ensure!(
            match (&self.action, &self.wake) {
                (Action::Pong, Some(wake)) => wake.valid(),
                (_, None) => true,
                (_, Some(_)) => false,
            },
            "invalid wake state"
        );
        ensure!(
            match (&self.action, self.notice_token) {
                (Action::Pong, Some(token)) => !token.is_nil(),
                (Action::Pong, None) | (_, Some(_)) => false,
                (_, None) => true,
            },
            "invalid notice token"
        );
        DeviceIdentity::verify(
            &self.from.to_string(),
            &binding.peer.public_key,
            &self.bytes(),
            signature,
        )
    }
}

/// Configuration from a bound peer, not an authorization to switch inputs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PeerInput {
    pub(crate) port: Option<Port>,
}

#[derive(Default)]
pub(super) struct Presence {
    binding: Option<PeerBinding>,
    pending: VecDeque<(Uuid, Instant)>,
    last: Option<(SocketAddr, Instant, Option<SharingSettings>)>,
    input: Option<PeerInput>,
}

impl Presence {
    pub fn probe(&mut self, binding: &PeerBinding, now: Instant) -> Uuid {
        if !self.matches(binding) {
            self.binding = Some(binding.clone());
            self.pending.clear();
            self.last = None;
            self.input = None;
        }
        self.pending
            .retain(|&(_, sent_at)| now.duration_since(sent_at) < REPLY_FOR);
        while self.pending.len() >= MAX_PENDING_PROBES {
            self.pending.pop_front();
        }
        let nonce = Uuid::new_v4();
        self.pending.push_back((nonce, now));
        nonce
    }

    pub fn pong(
        &mut self,
        binding: &PeerBinding,
        nonce: Uuid,
        address: SocketAddr,
        now: Instant,
        settings: Option<SharingSettings>,
        input: PeerInput,
    ) -> Option<bool> {
        if !self.matches(binding) {
            return None;
        }
        self.pending
            .retain(|&(_, sent_at)| now.duration_since(sent_at) < REPLY_FOR);
        let pos = self.pending.iter().position(|&(sent, sent_at)| {
            sent == nonce && now.duration_since(sent_at) < REPLY_FOR
        })?;
        self.pending.remove(pos);
        let changed = !self.online(binding, now) || self.input.as_ref() != Some(&input);
        self.last = Some((address, now, settings));
        self.input = Some(input);
        Some(changed)
    }

    #[cfg(any(target_os = "macos", test))]
    pub(super) fn input(&self, binding: &PeerBinding) -> Option<PeerInput> {
        // Keep the last verified mapping while a paired machine is offline.
        // Switching always uses a fresh readiness reply instead of this cache.
        self.matches(binding).then(|| self.input.clone()).flatten()
    }

    fn matches(&self, binding: &PeerBinding) -> bool {
        self.binding
            .as_ref()
            .is_some_and(|current| current.same_pairing(binding))
    }

    pub fn address(&self, binding: &PeerBinding) -> Option<SocketAddr> {
        if self.matches(binding) {
            self.last.map(|(address, _, _)| address)
        } else {
            None
        }
    }

    pub fn services(
        &self,
        binding: &PeerBinding,
        now: Instant,
    ) -> Option<(SocketAddr, SharingSettings)> {
        if !self.online(binding, now) {
            return None;
        }
        let (address, _, settings) = self.last?;
        Some((address, settings?))
    }

    pub fn online(&self, binding: &PeerBinding, now: Instant) -> bool {
        self.matches(binding)
            && self
                .last
                .is_some_and(|(_, at, _)| now.duration_since(at) < ONLINE_FOR)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lan::tests::pair, store::Store};

    #[test]
    fn presence_requires_a_matching_fresh_pong_and_expires_without_discovery() {
        let (a, b, mut a_binding, mut b_binding) = pair();
        let pairing = Uuid::new_v4();
        a_binding.pairing_id = Some(pairing);
        b_binding.pairing_id = Some(pairing);
        let mut presence = Presence::default();
        let now = Instant::now();
        let addr = SocketAddr::from(([127, 0, 0, 1], 48219));
        let nonce = presence.probe(&a_binding, now);
        let empty = PeerInput { port: None };
        let mut pong = LinkMessage::new(&b, &b_binding, Action::Pong, nonce);
        assert!(pong
            .verify(a.local().id, &a_binding, &pong.sign(&b))
            .is_err());
        pong.input = Some(empty.clone());
        assert!(pong
            .verify(a.local().id, &a_binding, &pong.sign(&b))
            .is_err());
        pong.notice_token = Some(Uuid::new_v4());
        let signature = pong.sign(&b);
        assert!(pong.verify(a.local().id, &a_binding, &signature).is_ok());
        assert!(pong
            .verify(a.local().id, &a_binding, &pong.sign(&a))
            .is_err());
        presence.pong(&a_binding, Uuid::new_v4(), addr, now, None, empty.clone());
        assert!(!presence.online(&a_binding, now));
        presence.pong(
            &a_binding,
            nonce,
            addr,
            now + REPLY_FOR,
            None,
            empty.clone(),
        );
        assert!(!presence.online(&a_binding, now + REPLY_FOR));
        let now = now + REPLY_FOR;
        let nonce = presence.probe(&a_binding, now);
        presence.pong(&a_binding, nonce, addr, now, None, empty.clone());
        assert!(presence.online(&a_binding, now));
        presence.pong(&a_binding, nonce, addr, now + ONLINE_FOR, None, empty);
        assert!(!presence.online(&a_binding, now + ONLINE_FOR));
        a_binding.pairing_id = Some(Uuid::new_v4());
        assert!(!presence.online(&a_binding, now));
    }

    #[test]
    fn input_update_is_pair_scoped_and_preserves_the_last_verified_port() {
        let (a, b, mut binding, mut reverse) = pair();
        let pairing = Uuid::new_v4();
        binding.pairing_id = Some(pairing);
        reverse.pairing_id = Some(pairing);
        let mut presence = Presence::default();
        let addr = SocketAddr::from(([127, 0, 0, 1], 48219));
        let now = Instant::now();
        let nonce = presence.probe(&binding, now);
        let mut message = LinkMessage::new(&b, &reverse, Action::Pong, nonce);
        let port = Port {
            protocol: crate::ddc::InputProtocol::Standard,
            value: 17,
            label: Some("工作主机 · HDMI 1".into()),
        };
        let input = PeerInput {
            port: Some(port.clone()),
        };
        message.input = Some(input.clone());
        message.notice_token = Some(Uuid::new_v4());
        let signature = message.sign(&b);
        assert!(message.verify(a.local().id, &binding, &signature).is_ok());
        let mut tampered = message.clone();
        tampered
            .input
            .as_mut()
            .unwrap()
            .port
            .as_mut()
            .unwrap()
            .label = Some("other name".into());
        assert!(tampered.verify(a.local().id, &binding, &signature).is_err());
        tampered = message.clone();
        tampered.nonce = Uuid::new_v4();
        assert!(tampered.verify(a.local().id, &binding, &signature).is_err());
        assert_eq!(
            presence.pong(&binding, tampered.nonce, addr, now, None, input.clone()),
            None
        );
        assert_eq!(presence.input(&binding), None);
        assert_eq!(
            presence.pong(&binding, nonce, addr, now, None, input.clone()),
            Some(true)
        );
        assert_eq!(
            presence.pong(&binding, nonce, addr, now, None, PeerInput { port: None }),
            None
        );
        assert!(!presence.online(&binding, now + ONLINE_FOR));
        assert_eq!(presence.input(&binding), Some(input));

        let now = now + ONLINE_FOR;
        let renamed = Port {
            label: Some("Console".into()),
            ..port
        };
        let nonce = presence.probe(&binding, now);
        let input = PeerInput {
            port: Some(renamed.clone()),
        };
        assert_eq!(
            presence.pong(&binding, nonce, addr, now, None, input.clone()),
            Some(true)
        );
        assert_eq!(presence.input(&binding), Some(input.clone()));
        let nonce = presence.probe(&binding, now);
        assert_eq!(
            presence.pong(&binding, nonce, addr, now, None, input),
            Some(false)
        );
        let nonce = presence.probe(&binding, now);
        let empty = PeerInput { port: None };
        assert_eq!(
            presence.pong(&binding, nonce, addr, now, None, empty.clone()),
            Some(true)
        );
        assert_eq!(presence.input(&binding), Some(empty));
        binding.pairing_id = Some(Uuid::new_v4());
        assert_eq!(presence.input(&binding), None);
    }

    #[test]
    fn signed_heartbeat_fits_the_lan_datagram_with_a_maximum_label() {
        use super::super::{packet_bytes, read_packet, Packet, MAX_PACKET};

        let (a, b, binding, reverse) = pair();
        let nonce = Uuid::new_v4();
        let port = Port {
            protocol: crate::ddc::InputProtocol::Standard,
            value: 17,
            label: Some("🎮".repeat(64)),
        };
        let revisions = serde_json::from_value(serde_json::json!([
            [u64::MAX, b.local().id],
            [u64::MAX, b.local().id]
        ]))
        .unwrap();
        let bytes = packet_bytes(b.link_pong(
            &reverse,
            nonce,
            SharingSettings {
                input: true,
                clipboard: true,
                diagnostics: true,
            },
            Some(revisions),
            Some(port.clone()),
            crate::wake_manager::PeerWakeState::default(),
        ))
        .unwrap();
        assert!(bytes.len() <= MAX_PACKET);
        let Some(Packet::Link { message, signature }) = read_packet(&bytes) else {
            panic!("expected a signed heartbeat");
        };
        assert!(message.verify(a.local().id, &binding, &signature).is_ok());
        assert_eq!(message.revisions, Some(revisions));
        assert_eq!(message.nonce, nonce);
        assert_eq!(message.input, Some(PeerInput { port: Some(port) }));
    }

    #[test]
    fn offline_unpair_survives_restarts_and_ack_cannot_revoke_a_new_pairing() {
        let (a, b, mut a_binding, mut b_binding) = pair();
        let pairing = Uuid::new_v4();
        a_binding.pairing_id = Some(pairing);
        b_binding.pairing_id = Some(pairing);
        let dir = std::env::temp_dir().join(format!("screenswitch-unbind-{}", Uuid::new_v4()));
        let (a_dir, b_dir) = (dir.join("a"), dir.join("b"));
        let mut left = Store::load(a_dir.clone()).unwrap();
        let mut right = Store::load(b_dir.clone()).unwrap();
        left.value.peer_binding = Some(a_binding.clone());
        left.value.sharing.input = true;
        right.value.peer_binding = Some(b_binding.clone());
        right.value.sharing.input = true;
        right.save().unwrap();
        assert!(left.save_revocation(a_binding.clone(), true).unwrap());
        let mut left = Store::load(a_dir.clone()).unwrap();
        assert!(left.value.peer_binding.is_none());
        assert!(left.value.sharing.input);
        let entry = &left.value.revoked_bindings[0];
        assert!(entry.awaiting_ack);
        let revoke = LinkMessage::new(&a, &entry.binding, Action::Revoke, Uuid::nil());
        let sig = revoke.sign(&a);
        let mut right = Store::load(b_dir.clone()).unwrap();
        let old = right.value.peer_binding.clone().unwrap();
        assert!(revoke.verify(b.local().id, &old, &sig).is_ok());
        let mut new = old.clone();
        new.pairing_id = Some(Uuid::new_v4());
        assert!(revoke.verify(b.local().id, &new, &sig).is_err());
        assert!(right.save_revocation(old, false).unwrap());
        let right = Store::load(b_dir.clone()).unwrap();
        assert!(right.value.peer_binding.is_none());
        assert!(right.value.sharing.input);
        let receipt = &right.value.revoked_bindings[0].binding;
        assert!(revoke.verify(b.local().id, receipt, &sig).is_ok());
        let ack = LinkMessage::new(&b, receipt, Action::Revoked, Uuid::nil());
        let sig = ack.sign(&b);
        assert!(ack.verify(a.local().id, &a_binding, &sig).is_ok());
        assert!(left.confirm_revocation(&a_binding).unwrap());
        let left = Store::load(a_dir.clone()).unwrap();
        assert!(!left.value.revoked_bindings[0].awaiting_ack);
        for path in [a_dir, b_dir] {
            std::fs::remove_file(path.join("settings.json")).unwrap();
            std::fs::remove_dir(path).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }
}
