use std::sync::Mutex;
use std::time::{Duration, Instant};
use uuid::Uuid;

const START_DELAY: Duration = Duration::from_secs(1);
const INPUT_WINDOW: Duration = Duration::from_secs(30);
const INPUT_BEFORE_WAKE: Duration = Duration::from_secs(2);
// The peer can still be waking its display or waiting for DDC. A lost
// Cancel/Applied must not prevent switching indefinitely.
const PEER_HANDOFF: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SwitchKind {
    Wake,
    Manual,
}

struct LocalClaim {
    id: Uuid,
    kind: SwitchKind,
    writing: bool,
}

#[derive(Default)]
struct Pending {
    window: Option<(Instant, Instant)>,
    changed_at: Option<Instant>,
    peer: Option<(Uuid, Instant)>,
    local: Option<LocalClaim>,
    warned: bool,
}

impl Pending {
    fn ready(&self, now: Instant, input: Option<Instant>) -> bool {
        self.window.is_some_and(|(armed, floor)| {
            now >= armed + START_DELAY
                && now < armed + INPUT_WINDOW
                && input.is_some_and(|at| at >= floor)
        }) && self.peer_at(now).is_none()
    }

    fn peer_at(&self, now: Instant) -> Option<Uuid> {
        self.peer
            .filter(|(_, until)| now < *until)
            .map(|(id, _)| id)
    }
}

/// Arbitrate the next DDC writer, allowing a one-shot wake sync only in a
/// bounded window with fresh local HID activity.
#[derive(Default)]
pub(crate) struct WakeSync(Mutex<Pending>);

impl WakeSync {
    pub(super) fn start(&self, now: Instant) {
        let mut state = self.0.lock().unwrap();
        state.window = Some((now, now));
        state.changed_at = Some(now);
        state.warned = false;
    }

    pub(crate) fn resume(&self, now: Instant, slept_at: Instant) {
        let mut state = self.0.lock().unwrap();
        if state.changed_at.is_some_and(|at| at >= now) {
            return;
        }
        // The input that woke the machine may precede the OS resume message.
        let floor = now.checked_sub(INPUT_BEFORE_WAKE).unwrap_or(now);
        state.window = Some((now, floor.max(slept_at)));
        state.changed_at = Some(now);
        state.warned = false;
    }

    pub(crate) fn invalidate(&self, now: Instant) {
        let mut state = self.0.lock().unwrap();
        state.window = None;
        state.changed_at = Some(now);
        state.warned = false;
        if state
            .local
            .as_ref()
            .is_some_and(|local| local.kind == SwitchKind::Wake && !local.writing)
        {
            state.local = None;
        }
    }

    pub(super) fn should_warn(&self) -> bool {
        let mut state = self.0.lock().unwrap();
        let was_warned = state.warned;
        state.warned = true;
        !was_warned
    }

    pub(crate) fn has_peer(&self, transition: Uuid, now: Instant) -> bool {
        self.0.lock().unwrap().peer_at(now) == Some(transition)
    }

    pub(crate) fn has_active_peer(&self, now: Instant) -> bool {
        self.0.lock().unwrap().peer_at(now).is_some()
    }

    pub(crate) fn reserve_peer(
        &self,
        transition: Uuid,
        now: Instant,
        kind: SwitchKind,
        peer_wins_tie: bool,
    ) -> bool {
        let mut state = self.0.lock().unwrap();
        if let Some(active) = state.peer_at(now) {
            return active == transition;
        }
        if let Some(local) = &state.local {
            if local.writing
                || (local.kind == kind && !peer_wins_tie)
                || (local.kind == SwitchKind::Manual && kind == SwitchKind::Wake)
            {
                return false;
            }
        }
        state.peer = Some((transition, now + PEER_HANDOFF));
        true
    }

    pub(crate) fn cancel_peer(&self, transition: Uuid) {
        let mut state = self.0.lock().unwrap();
        if state.peer.is_some_and(|(id, _)| id == transition) {
            state.peer = None;
        }
    }

    pub(super) fn ready(&self, now: Instant, input: Option<Instant>) -> bool {
        self.0.lock().unwrap().ready(now, input)
    }

    pub(super) fn begin(
        &self,
        id: Uuid,
        now: Instant,
        kind: SwitchKind,
        input: Option<Instant>,
    ) -> bool {
        let mut state = self.0.lock().unwrap();
        if kind == SwitchKind::Manual {
            state.window = None;
            state.changed_at = Some(now);
        }
        if state.local.is_some()
            || state.peer_at(now).is_some()
            || (kind == SwitchKind::Wake && !state.ready(now, input))
        {
            return false;
        }
        state.local = Some(LocalClaim {
            id,
            kind,
            writing: false,
        });
        true
    }

    pub(super) fn commit(&self, id: Uuid, now: Instant) -> bool {
        let mut state = self.0.lock().unwrap();
        if state.peer_at(now).is_some() {
            return false;
        }
        let in_window = state
            .window
            .is_some_and(|(armed, _)| now < armed + INPUT_WINDOW);
        let Some(local) = &mut state.local else {
            return false;
        };
        if local.id != id || local.writing || (local.kind == SwitchKind::Wake && !in_window) {
            return false;
        }
        local.writing = true;
        if local.kind == SwitchKind::Manual {
            state.window = None;
        }
        state.changed_at = Some(now);
        true
    }

    pub(super) fn finish(&self) {
        self.0.lock().unwrap().local = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_requires_fresh_input_and_expires() {
        let sync = WakeSync::default();
        let now = Instant::now();
        let input = now + Duration::from_millis(50);
        sync.start(now);
        assert!(!sync.ready(now, Some(input)));
        assert!(!sync.ready(now + START_DELAY, None));
        assert!(!sync.ready(now + START_DELAY, Some(now - Duration::from_secs(1))));
        assert!(sync.ready(now + START_DELAY, Some(input)));
        assert!(!sync.ready(now + INPUT_WINDOW, Some(input)));
    }

    #[test]
    fn resume_accepts_the_input_that_woke_the_system_but_not_pre_sleep_input() {
        let sync = WakeSync::default();
        let now = Instant::now();
        let slept = now - Duration::from_millis(500);
        sync.resume(now, slept);
        assert!(!sync.ready(now + START_DELAY, Some(slept - Duration::from_millis(1))));
        assert!(sync.ready(now + START_DELAY, Some(now - Duration::from_millis(10))));
        sync.invalidate(now + START_DELAY);
        sync.resume(now, slept);
        assert!(!sync.ready(now + START_DELAY, Some(now)));
    }

    #[test]
    fn manual_claim_outvotes_a_competing_wake_but_cannot_interrupt_a_write() {
        let sync = WakeSync::default();
        let start = Instant::now();
        let now = start + START_DELAY;
        let local = Uuid::new_v4();
        let peer = Uuid::new_v4();
        sync.start(start);
        assert!(sync.begin(local, now, SwitchKind::Wake, Some(now)));
        assert!(sync.reserve_peer(peer, now, SwitchKind::Manual, false));
        assert!(!sync.commit(local, now));
        assert!(sync.has_peer(peer, now));
        assert!(!sync.reserve_peer(Uuid::new_v4(), now, SwitchKind::Manual, true));
        sync.finish();
        sync.cancel_peer(peer);
        assert!(sync.begin(local, now, SwitchKind::Manual, None));
        assert!(!sync.reserve_peer(peer, now, SwitchKind::Wake, true));
        assert!(sync.commit(local, now));
        assert!(!sync.reserve_peer(peer, now, SwitchKind::Manual, true));
        sync.finish();
        assert!(!sync.ready(now, Some(now)));
    }

    #[test]
    fn simultaneous_wake_claims_have_one_winner() {
        let a = WakeSync::default();
        let b = WakeSync::default();
        let start = Instant::now();
        let now = start + START_DELAY;
        let a_id = Uuid::new_v4();
        let b_id = Uuid::new_v4();
        a.start(start);
        b.start(start);
        assert!(a.begin(a_id, now, SwitchKind::Wake, Some(now)));
        assert!(b.begin(b_id, now, SwitchKind::Wake, Some(now)));
        assert!(b.reserve_peer(a_id, now, SwitchKind::Wake, true));
        assert!(!a.reserve_peer(b_id, now, SwitchKind::Wake, false));
        assert!(!b.commit(b_id, now));
        assert!(a.commit(a_id, now));
        a.finish();
        a.invalidate(now);
        assert!(!a.ready(now, Some(now)));
        assert!(b.has_peer(a_id, now));
        assert!(!b.has_peer(a_id, now + PEER_HANDOFF));
    }

    #[test]
    fn failed_wake_write_keeps_window_open_for_retry_until_invalidated() {
        let sync = WakeSync::default();
        let start = Instant::now();
        let now = start + START_DELAY;
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        sync.start(start);
        assert!(sync.begin(first, now, SwitchKind::Wake, Some(now)));
        assert!(sync.commit(first, now));
        sync.finish();
        assert!(sync.should_warn());
        assert!(!sync.should_warn());
        assert!(sync.ready(now + Duration::from_secs(2), Some(now)));
        assert!(sync.begin(
            second,
            now + Duration::from_secs(2),
            SwitchKind::Wake,
            Some(now)
        ));
        assert!(sync.commit(second, now + Duration::from_secs(2)));
        sync.finish();
        sync.invalidate(now + Duration::from_secs(2));
        assert!(!sync.ready(now + Duration::from_secs(2), Some(now)));
    }

    #[test]
    fn a_wake_claim_cannot_write_after_its_window_closes() {
        let sync = WakeSync::default();
        let start = Instant::now();
        let id = Uuid::new_v4();
        sync.start(start);
        assert!(sync.begin(id, start + START_DELAY, SwitchKind::Wake, Some(start)));
        assert!(!sync.commit(id, start + INPUT_WINDOW));
        sync.finish();
        assert!(!sync.ready(start + INPUT_WINDOW, Some(start)));
    }
}
