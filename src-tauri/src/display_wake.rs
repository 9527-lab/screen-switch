//! Wake an idle display without sending synthetic keyboard or mouse events.
use std::sync::{
    atomic::{AtomicU64, Ordering},
    OnceLock,
};
use std::time::{Duration, Instant};

/// Allow the target's graphics output to resume before changing monitor input.
pub(crate) const SETTLE: Duration = Duration::from_millis(900);
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
#[cfg(any(target_os = "macos", windows))]
const HOLD: Duration = Duration::from_secs(15);

static EPOCH: OnceLock<Instant> = OnceLock::new();
static LAST_SELF_WAKE_MS: AtomicU64 = AtomicU64::new(0);

fn mark_self_wake() {
    let epoch = *EPOCH.get_or_init(Instant::now);
    let now_ms = epoch.elapsed().as_millis() as u64;
    LAST_SELF_WAKE_MS.store(now_ms.max(1), Ordering::Release);
}

pub(crate) fn is_recent_self_wake(within: Duration) -> bool {
    let Some(epoch) = EPOCH.get() else {
        return false;
    };
    let last_ms = LAST_SELF_WAKE_MS.load(Ordering::Acquire);
    if last_ms == 0 {
        return false;
    }
    let now_ms = epoch.elapsed().as_millis() as u64;
    now_ms.saturating_sub(last_ms) <= within.as_millis() as u64
}

pub(crate) async fn prepare(remote: bool) -> anyhow::Result<()> {
    mark_self_wake();
    tokio::time::timeout(REQUEST_TIMEOUT, request(remote)).await??;
    mark_self_wake();
    crate::system_wake::mark_display_awake();
    Ok(())
}

#[cfg(target_os = "macos")]
async fn request(remote: bool) -> anyhow::Result<()> {
    use core_foundation::base::TCFType;
    use core_foundation::string::{CFString, CFStringRef};

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOPMAssertionDeclareUserActivity(name: CFStringRef, kind: u32, id: *mut u32) -> i32;
        fn IOPMAssertionCreateWithName(
            kind: CFStringRef,
            level: u32,
            name: CFStringRef,
            id: *mut u32,
        ) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }

    struct Assertion(u32);
    impl Drop for Assertion {
        fn drop(&mut self) {
            unsafe { IOPMAssertionRelease(self.0) };
        }
    }

    let hold = tokio::task::spawn_blocking(move || {
        let name = CFString::new("ScreenSwitch display handoff");
        let kind = CFString::new("PreventUserIdleDisplaySleep");
        let mut hold = 0;
        let status = unsafe {
            IOPMAssertionCreateWithName(
                kind.as_concrete_TypeRef(),
                255,
                name.as_concrete_TypeRef(),
                &mut hold,
            )
        };
        anyhow::ensure!(status == 0, "display power assertion failed: {status:#x}");
        let hold = Assertion(hold);
        let mut active = 0;
        // IOPMUserActiveType: 0 = local, 1 = remote.
        let status = unsafe {
            IOPMAssertionDeclareUserActivity(
                name.as_concrete_TypeRef(),
                u32::from(remote),
                &mut active,
            )
        };
        anyhow::ensure!(status == 0, "display wake failed: {status:#x}");
        Ok::<_, anyhow::Error>((hold, Assertion(active)))
    })
    .await??;
    tokio::spawn(async move {
        tokio::time::sleep(HOLD).await;
        drop(hold);
    });
    Ok(())
}

#[cfg(windows)]
async fn request(_remote: bool) -> anyhow::Result<()> {
    use windows_sys::Win32::System::Power::{
        SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
    };

    // Windows ties this state to the calling thread. Do not pin a Tokio worker
    // or leave a reusable worker preventing normal idle sleep.
    let (ready, confirmation) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("display-wake".into())
        .spawn(move || {
            let awake = unsafe {
                SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED)
            } != 0;
            if ready.send(awake).is_ok() && awake {
                std::thread::sleep(HOLD);
            }
            if awake {
                unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
            }
        })?;
    anyhow::ensure!(
        confirmation.await?,
        "Windows rejected the display wake request"
    );
    Ok(())
}

#[cfg(not(any(target_os = "macos", windows)))]
async fn request(_remote: bool) -> anyhow::Result<()> {
    anyhow::bail!("display wake is not supported on this platform")
}
