//! Native OS virtual-placeholder clipboard coordinator so copied/cut remote
//! files, folders, and synthesized images stay visible in clipboard viewers and
//! support Right-Click -> Paste and keyboard shortcuts while transferring
//! payload bytes only when the target application reads file data on Paste.
use super::payload::{Manifest, PayloadKind, ResolvedBatch};
use super::PairId;
use anyhow::Result;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

pub(super) use super::payload::TransferMode;

#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
const FAILED_COOLDOWN: Duration = Duration::from_secs(1);

#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
pub(super) const MAX_ACTIVE_OFFERS: usize = 8;

type OfferResult = Result<Arc<ResolvedBatch>, String>;

#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
struct RenderGuard<'a>(&'a AtomicBool);
impl Drop for RenderGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[cfg(any(target_os = "macos", windows))]
enum Waiter {
    Blocking(std::sync::mpsc::Sender<OfferResult>),
}

#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
enum OfferStatus {
    Pending,
    #[cfg(any(target_os = "macos", windows))]
    InFlight(Vec<Waiter>),
    Ready(Arc<ResolvedBatch>),
    Failed {
        at: Instant,
        error: String,
    },
}

#[cfg(test)]
pub(super) type TestResolver = Arc<dyn Fn() -> OfferResult + Send + Sync>;

#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
enum OfferBackend {
    Live {
        app: AppHandle,
        pair: PairId,
    },
    #[cfg(test)]
    Test(TestResolver),
}

pub(super) struct SharedOffer {
    backend: OfferBackend,
    pub(super) manifest: Manifest,
    status: Mutex<OfferStatus>,
    logged_completed: AtomicBool,
}

impl SharedOffer {
    fn new(app: AppHandle, pair: PairId, manifest: Manifest) -> Arc<Self> {
        Arc::new(Self {
            backend: OfferBackend::Live { app, pair },
            manifest,
            status: Mutex::new(OfferStatus::Pending),
            logged_completed: AtomicBool::new(false),
        })
    }

    #[cfg(test)]
    pub(super) fn for_test(manifest: Manifest, resolver: TestResolver) -> Arc<Self> {
        Arc::new(Self {
            backend: OfferBackend::Test(resolver),
            manifest,
            status: Mutex::new(OfferStatus::Pending),
            logged_completed: AtomicBool::new(false),
        })
    }

    #[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
    fn mark_paste_logged(&self) -> bool {
        !self.logged_completed.swap(true, Ordering::AcqRel)
    }

    #[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
    pub(super) fn is_in_flight(&self) -> bool {
        #[cfg(any(target_os = "macos", windows))]
        {
            matches!(*self.status.lock().unwrap(), OfferStatus::InFlight(_))
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            false
        }
    }
}

#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
pub(super) fn staged_node_path(batch: &ResolvedBatch, rel_path: &str) -> PathBuf {
    rel_path
        .split('/')
        .fold(batch.stage_root.clone(), |acc, seg| acc.join(seg))
}

#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
fn offer_kind_str(offer: &SharedOffer) -> &'static str {
    match offer.manifest.payload_kind {
        PayloadKind::Image => "image",
        PayloadKind::Files => "file_url",
    }
}

#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
pub(super) fn log_paste_completed(offer: &SharedOffer) {
    if offer.mark_paste_logged() {
        let kind = offer_kind_str(offer);
        let bytes = offer.manifest.bytes();
        tracing::info!(
            target: "screenswitch",
            event = "clipboard_file_paste_completed",
            kind,
            bytes
        );
    }
}

#[cfg(any(target_os = "macos", windows))]
fn finish_offer(offer: &Arc<SharedOffer>, res: OfferResult) {
    if res.is_err() {
        let kind = offer_kind_str(offer);
        let bytes = offer.manifest.bytes();
        tracing::warn!(
            target: "screenswitch",
            event = "clipboard_file_paste_failed",
            kind,
            bytes
        );
    }
    let waiters = {
        let mut guard = offer.status.lock().unwrap();
        let next_state = match &res {
            Ok(batch) => OfferStatus::Ready(Arc::clone(batch)),
            Err(err) => OfferStatus::Failed {
                at: Instant::now(),
                error: err.clone(),
            },
        };
        let prev = std::mem::replace(&mut *guard, next_state);
        match prev {
            OfferStatus::InFlight(waiters) => waiters,
            _ => Vec::new(),
        }
    };
    for waiter in waiters {
        match waiter {
            Waiter::Blocking(tx) => {
                let _ = tx.send(res.clone());
            }
        }
    }
}

#[cfg(any(target_os = "macos", windows))]
fn spawn_resolution(offer: &Arc<SharedOffer>) {
    let offer_bg = Arc::clone(offer);
    match &offer.backend {
        OfferBackend::Live { app, pair } => {
            let app = app.clone();
            let pair = *pair;
            let state = app.state::<crate::commands::AppState>();
            state.clipboard.rendering.store(true, Ordering::Release);
            tauri::async_runtime::spawn(async move {
                let state = app.state::<crate::commands::AppState>();
                let _render_guard = RenderGuard(&state.clipboard.rendering);
                let res =
                    super::payload::fetch_to_staging(app.clone(), pair, offer_bg.manifest.clone())
                        .await
                        .map(Arc::new)
                        .map_err(|err| err.to_string());
                finish_offer(&offer_bg, res);
            });
        }
        #[cfg(test)]
        OfferBackend::Test(resolver) => {
            let resolver = Arc::clone(resolver);
            std::thread::spawn(move || {
                let res = resolver();
                finish_offer(&offer_bg, res);
            });
        }
    }
}

#[cfg(any(target_os = "macos", windows))]
fn begin_or_join_wait(
    offer: &Arc<SharedOffer>,
    waiter: Waiter,
) -> Result<Option<Arc<ResolvedBatch>>, String> {
    let mut guard = offer.status.lock().unwrap();
    match &mut *guard {
        OfferStatus::Ready(batch) if batch.stage_root.exists() => Ok(Some(Arc::clone(batch))),
        OfferStatus::Ready(_) | OfferStatus::Failed { .. } | OfferStatus::Pending => {
            if let OfferStatus::Failed { at, error } = &*guard {
                if at.elapsed() < FAILED_COOLDOWN {
                    return Err(error.clone());
                }
            }
            *guard = OfferStatus::InFlight(vec![waiter]);
            drop(guard);
            spawn_resolution(offer);
            Ok(None)
        }
        OfferStatus::InFlight(waiters) => {
            waiters.push(waiter);
            Ok(None)
        }
    }
}

#[cfg(any(target_os = "macos", windows))]
pub(super) fn resolve_offer_blocking(
    offer: &Arc<SharedOffer>,
    max_wait: Option<Duration>,
    mut on_wait_tick: impl FnMut(),
) -> OfferResult {
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(batch) = begin_or_join_wait(offer, Waiter::Blocking(tx))? {
        return Ok(batch);
    }
    let started = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(res) => return res,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                on_wait_tick();
                if max_wait.is_some_and(|limit| started.elapsed() >= limit) {
                    return Err("clipboard transfer timed out".into());
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err("clipboard transfer channel closed".into());
            }
        }
    }
}

pub(super) fn stamp() -> Option<u64> {
    os::stamp()
}

pub(super) fn read_transfer_mode() -> TransferMode {
    os::read_transfer_mode()
}

pub(super) fn is_active_offer_stamp(stamp: u64) -> bool {
    os::is_active_offer_stamp(stamp)
}

pub(super) fn publish_offer(app: &AppHandle, pair: PairId, manifest: Manifest) -> Result<u64> {
    let offer = SharedOffer::new(app.clone(), pair, manifest);
    os::publish_offer(app, offer)
}

pub(super) fn clear_offer(app: &AppHandle, active_stamp: Option<u64>) {
    os::clear_offer(app, active_stamp);
}

pub(super) fn shutdown() {
    os::shutdown();
}

#[cfg(target_os = "macos")]
#[path = "delayed_clipboard/macos_apfs.rs"]
mod os;

#[cfg(windows)]
#[path = "delayed_clipboard/windows_cfapi.rs"]
mod os;

#[cfg(not(any(target_os = "macos", windows)))]
mod os {
    use super::*;

    pub(super) fn stamp() -> Option<u64> {
        None
    }

    pub(super) fn is_active_offer_stamp(_stamp: u64) -> bool {
        false
    }

    pub(super) fn read_transfer_mode() -> TransferMode {
        TransferMode::Copy
    }

    pub(super) fn publish_offer(_app: &AppHandle, _offer: Arc<SharedOffer>) -> Result<u64> {
        anyhow::bail!("delayed clipboard unsupported on this platform")
    }

    pub(super) fn clear_offer(_app: &AppHandle, _expected_stamp: Option<u64>) {}

    pub(super) fn shutdown() {}
}
