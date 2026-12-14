//! Local APFS placeholder backend with `NSFilePresenter` coordination and a
//! session `CGEventTap` for non-coordinated applications on macOS.
//!
//! Offers materialize initially as empty APFS files and directories under
//! `$TMPDIR` (`MNT_LOCAL == 1`), avoiding Network Volumes TCC restrictions.
//! Clipboard viewers (`Maccy`) and Right-Click probes read paths without
//! fetching payload bytes. `Finder` copies trigger `relinquishPresentedItemToReader:`;
//! non-Finder apps (`WeChat`, `Chrome`, etc.) have `⌘V` and Paste menu clicks
//! intercepted to hydrate files in-place, refresh `NSPasteboard` (bumping
//! `changeCount` so cached `0`-byte metadata is invalidated), and replay `⌘V`.
use super::{
    log_paste_completed, resolve_offer_blocking, staged_node_path, SharedOffer, TransferMode,
    MAX_ACTIVE_OFFERS,
};
use crate::peer_services::payload::{Manifest, Node, PayloadKind, TopKind};
use anyhow::{ensure, Context, Result};
use core_foundation::{
    base::{CFRelease, CFType, CFTypeRef, TCFType},
    mach_port::{CFMachPort, CFMachPortInvalidate, CFMachPortRef},
    runloop::{kCFRunLoopCommonModes, CFRunLoop, CFRunLoopSource},
    string::{CFString, CFStringRef},
};
use core_graphics::{
    event::{CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, EventField, KeyCode},
    event_source::{CGEventSource, CGEventSourceStateID},
    geometry::CGPoint,
};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, AnyThread, DefinedClass};
use objc2_app_kit::{
    NSBitmapImageRep, NSPasteboard, NSPasteboardItem, NSPasteboardTypeFileURL, NSPasteboardTypePNG,
    NSPasteboardTypeTIFF, NSPasteboardWriting, NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSData, NSFileCoordinator, NSFilePresenter, NSObject, NSObjectProtocol,
    NSOperationQueue, NSString, NSURL,
};
use std::collections::VecDeque;
use std::ffi::{c_void, CString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tauri::AppHandle;
use uuid::Uuid;

const STAGE_DIR_NAME: &str = "screenswitch-clipboard-stage";
const FINDER_BUNDLE_ID: &str = "com.apple.finder";
const REPLAY_USER_DATA: i64 = 0x5353_5053;
const K_CG_SESSION_EVENT_TAP: u32 = 1;
const K_CG_HEAD_INSERT_EVENT_TAP: u32 = 0;
const K_CG_EVENT_TAP_OPTION_DEFAULT: u32 = 0;
const COMMAND_FLAG: CGEventFlags = CGEventFlags::CGEventFlagCommand;
const DISALLOWED_MODIFIERS: CGEventFlags = CGEventFlags::CGEventFlagShift
    .union(CGEventFlags::CGEventFlagControl)
    .union(CGEventFlags::CGEventFlagAlternate)
    .union(CGEventFlags::CGEventFlagSecondaryFn);
const MENU_DISMISS_SETTLE: Duration = Duration::from_millis(30);

type AXUIElementRef = *mut c_void;
type CGEventRef = *mut c_void;
type CGEventTapProxy = *mut c_void;
type CGEventTapCallBack =
    unsafe extern "C" fn(CGEventTapProxy, u32, CGEventRef, *mut c_void) -> CGEventRef;

extern "C" {
    fn clonefile(
        src: *const libc::c_char,
        dst: *const libc::c_char,
        flags: libc::c_uint,
    ) -> libc::c_int;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: CGEventTapCallBack,
        user_info: *mut c_void,
    ) -> CFMachPortRef;
    fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    fn CGEventGetLocation(event: CGEventRef) -> CGPoint;
    fn CGEventGetFlags(event: CGEventRef) -> u64;
    fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    fn AXUIElementSetMessagingTimeout(element: AXUIElementRef, timeout_in_seconds: f32) -> i32;
    fn AXUIElementCopyElementAtPosition(
        application: AXUIElementRef,
        x: f32,
        y: f32,
        element: *mut AXUIElementRef,
    ) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> i32;
}

static ACTIVE_STAMP: AtomicU64 = AtomicU64::new(0);
static ACTIVE_VALID: AtomicBool = AtomicBool::new(false);
static ACTIVE_OFFER_ID: Mutex<Option<Uuid>> = Mutex::new(None);
static STAGE_ROOT: Mutex<Option<PathBuf>> = Mutex::new(None);
static MAC_OFFERS: Mutex<VecDeque<MacOfferEntry>> = Mutex::new(VecDeque::new());
static LAST_TAP_READY: AtomicI32 = AtomicI32::new(-1);
static SWALLOW_LEFT_UP: AtomicBool = AtomicBool::new(false);
static PASTE_TAP_PORT: AtomicU64 = AtomicU64::new(0);
static TAP_APP: OnceLock<Mutex<Option<AppHandle>>> = OnceLock::new();

struct InstalledTap {
    port: CFMachPort,
    source: CFRunLoopSource,
}

impl Drop for InstalledTap {
    fn drop(&mut self) {
        PASTE_TAP_PORT.store(0, Ordering::Release);
        SWALLOW_LEFT_UP.store(false, Ordering::Release);
        unsafe {
            CGEventTapEnable(self.port.as_concrete_TypeRef(), false);
        }
        CFRunLoop::get_main().remove_source(&self.source, unsafe { kCFRunLoopCommonModes });
        unsafe {
            CFMachPortInvalidate(self.port.as_concrete_TypeRef());
        }
    }
}

static INSTALLED_TAP: OnceLock<Mutex<Option<SendSyncTap>>> = OnceLock::new();

struct SendSyncTap(InstalledTap);
// SAFETY: `InstalledTap` is always created, enabled/disabled, and dropped on the
// main thread (associated with `CFRunLoopGetMain`).
unsafe impl Send for SendSyncTap {}

struct MacOfferCore {
    offer: Arc<SharedOffer>,
    offer_dir: PathBuf,
    hydrate_lock: Mutex<bool>,
    pasteboard_upgraded: AtomicBool,
    paste_in_flight: AtomicBool,
}

struct PresenterIvars {
    url: Retained<NSURL>,
    queue: Retained<NSOperationQueue>,
    core: Arc<MacOfferCore>,
}

define_class!(
    // SAFETY: `NSObject` has no subclassing requirements and `LeafFilePresenter`
    // does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[ivars = PresenterIvars]
    struct LeafFilePresenter;

    unsafe impl NSObjectProtocol for LeafFilePresenter {}

    unsafe impl NSFilePresenter for LeafFilePresenter {
        #[unsafe(method_id(presentedItemURL))]
        fn presented_item_url(&self) -> Option<Retained<NSURL>> {
            Some(self.ivars().url.clone())
        }

        #[unsafe(method_id(presentedItemOperationQueue))]
        fn presented_item_operation_queue(&self) -> Retained<NSOperationQueue> {
            self.ivars().queue.clone()
        }

        #[unsafe(method(relinquishPresentedItemToReader:))]
        unsafe fn relinquish_presented_item_to_reader(
            &self,
            reader: &block2::DynBlock<dyn Fn(*mut block2::DynBlock<dyn Fn()>)>,
        ) {
            let _ = hydrate_offer_in_place(&self.ivars().core);
            // Always invoke the continuation block so NSFileCoordinator never stalls the caller.
            reader.call((std::ptr::null_mut(),));
        }
    }
);

impl LeafFilePresenter {
    fn new(
        url: Retained<NSURL>,
        queue: Retained<NSOperationQueue>,
        core: Arc<MacOfferCore>,
    ) -> Retained<Self> {
        let this = Self::alloc().set_ivars(PresenterIvars { url, queue, core });
        unsafe { msg_send![super(this), init] }
    }
}

struct MacOfferEntry {
    offer_id: Uuid,
    core: Arc<MacOfferCore>,
    presenters: Vec<Retained<LeafFilePresenter>>,
}

impl MacOfferEntry {
    fn cleanup(self) {
        for presenter in &self.presenters {
            NSFileCoordinator::removeFilePresenter(ProtocolObject::from_ref(&**presenter));
        }
        let _ = fs::remove_dir_all(&self.core.offer_dir);
    }
}

struct CFReleaseGuard(AXUIElementRef);
impl Drop for CFReleaseGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CFRelease(self.0.cast());
            }
        }
    }
}

struct PasteInFlightGuard<'a>(&'a AtomicBool);
impl Drop for PasteInFlightGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn rel_to_path(base: &Path, rel_path: &str) -> PathBuf {
    rel_path
        .split('/')
        .fold(base.to_path_buf(), |acc, seg| acc.join(seg))
}

fn all_nodes_hydrated(offer_dir: &Path, manifest: &Manifest) -> bool {
    manifest.nodes.iter().all(|node| match node {
        Node::Dir { rel_path } => rel_to_path(offer_dir, rel_path).is_dir(),
        Node::File { rel_path, size } => fs::symlink_metadata(rel_to_path(offer_dir, rel_path))
            .is_ok_and(|meta| meta.is_file() && meta.len() == *size),
    })
}

fn copy_apfs_or_regular(src: &Path, dst: &Path) -> Result<()> {
    if let (Ok(c_src), Ok(c_dst)) = (
        CString::new(src.as_os_str().as_bytes()),
        CString::new(dst.as_os_str().as_bytes()),
    ) {
        if unsafe { clonefile(c_src.as_ptr(), c_dst.as_ptr(), 0) } == 0 {
            return Ok(());
        }
    }
    fs::copy(src, dst)?;
    Ok(())
}

fn hydrate_offer_in_place(core: &MacOfferCore) -> Result<(), String> {
    {
        let guard = core.hydrate_lock.lock().unwrap();
        if *guard && all_nodes_hydrated(&core.offer_dir, &core.offer.manifest) {
            return Ok(());
        }
    }

    let batch = resolve_offer_blocking(&core.offer, None, || {})?;
    let mut guard = core.hydrate_lock.lock().unwrap();
    if *guard && all_nodes_hydrated(&core.offer_dir, &core.offer.manifest) {
        return Ok(());
    }

    let pid = std::process::id();
    for (idx, node) in core.offer.manifest.nodes.iter().enumerate() {
        match node {
            Node::Dir { rel_path } => {
                fs::create_dir_all(rel_to_path(&core.offer_dir, rel_path))
                    .map_err(|err| err.to_string())?;
            }
            Node::File { rel_path, size } => {
                let src = staged_node_path(&batch, rel_path);
                let dst = rel_to_path(&core.offer_dir, rel_path);
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent).map_err(|err| err.to_string())?;
                }
                let part = core.offer_dir.join(format!(".part-{idx}-{pid}"));
                let _ = fs::remove_file(&part);
                if *size == 0 {
                    fs::File::create(&part).map_err(|err| err.to_string())?;
                } else {
                    copy_apfs_or_regular(&src, &part).map_err(|err| err.to_string())?;
                }
                let actual = fs::symlink_metadata(&part)
                    .map(|meta| meta.len())
                    .map_err(|err| err.to_string())?;
                if actual != *size {
                    let _ = fs::remove_file(&part);
                    return Err(format!(
                        "hydrated file size mismatch: expected {size}, got {actual}"
                    ));
                }
                fs::rename(&part, &dst).map_err(|err| {
                    let _ = fs::remove_file(&part);
                    err.to_string()
                })?;
            }
        }
    }

    *guard = true;
    log_paste_completed(&core.offer);
    Ok(())
}

fn unmount_dir(mount_dir: &Path) {
    let Ok(c_path) = CString::new(mount_dir.as_os_str().as_bytes()) else {
        return;
    };
    let rc = unsafe { libc::unmount(c_path.as_ptr(), 0) };
    if rc != 0 {
        unsafe {
            let _ = libc::unmount(c_path.as_ptr(), libc::MNT_FORCE);
        }
    }
}

fn cleanup_stale_mounts_under(prefix: &Path) {
    let canon_prefix = prefix
        .parent()
        .and_then(|parent| {
            let file = prefix.file_name()?;
            fs::canonicalize(parent).ok().map(|p| p.join(file))
        })
        .unwrap_or_else(|| prefix.to_path_buf());
    let Ok(out) = Command::new("/sbin/mount").output() else {
        return;
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    for line in stdout.lines() {
        let Some((_, rest)) = line.split_once(" on ") else {
            continue;
        };
        let Some((mount_target, _)) = rest.rsplit_once(" (") else {
            continue;
        };
        let target_path = Path::new(mount_target);
        if target_path.starts_with(&canon_prefix) {
            unmount_dir(target_path);
        }
    }
}

fn ensure_stage_root() -> Result<PathBuf> {
    let mut guard = STAGE_ROOT.lock().unwrap();
    if let Some(root) = guard.as_ref() {
        if !root.exists() {
            fs::create_dir_all(root)?;
            let _ = fs::set_permissions(root, fs::Permissions::from_mode(0o700));
        }
        return Ok(root.clone());
    }

    let raw_tmp = std::env::temp_dir();
    fs::create_dir_all(&raw_tmp)?;
    let canonical_tmp = fs::canonicalize(&raw_tmp).unwrap_or(raw_tmp);
    let root = canonical_tmp.join(STAGE_DIR_NAME);
    cleanup_stale_mounts_under(&root);
    if root.exists() {
        let _ = fs::remove_dir_all(&root);
    }
    fs::create_dir_all(&root)?;
    let _ = fs::set_permissions(&root, fs::Permissions::from_mode(0o700));
    *guard = Some(root.clone());
    Ok(root)
}

fn prepare_offer_entry(stage_root: &Path, offer: Arc<SharedOffer>) -> Result<MacOfferEntry> {
    let offer_id = offer.manifest.offer_id;
    let offer_dir = stage_root.join(offer_id.simple().to_string());
    if offer_dir.exists() {
        let _ = fs::remove_dir_all(&offer_dir);
    }
    fs::create_dir_all(&offer_dir)?;
    let _ = fs::set_permissions(&offer_dir, fs::Permissions::from_mode(0o700));

    let core = Arc::new(MacOfferCore {
        offer: Arc::clone(&offer),
        offer_dir: offer_dir.clone(),
        hydrate_lock: Mutex::new(false),
        pasteboard_upgraded: AtomicBool::new(false),
        paste_in_flight: AtomicBool::new(false),
    });

    let queue = NSOperationQueue::new();
    queue.setMaxConcurrentOperationCount(2);
    let mut presenters = Vec::new();

    let create_res = (|| -> Result<()> {
        for node in &offer.manifest.nodes {
            let (node_path, is_dir) = match node {
                Node::Dir { rel_path } => {
                    let dir_path = rel_to_path(&offer_dir, rel_path);
                    fs::create_dir_all(&dir_path)?;
                    (dir_path, true)
                }
                Node::File { rel_path, .. } => {
                    let file_path = rel_to_path(&offer_dir, rel_path);
                    if let Some(parent) = file_path.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    fs::File::create(&file_path)?;
                    (file_path, false)
                }
            };
            let canonical_node = fs::canonicalize(&node_path).unwrap_or(node_path);
            let path_str = canonical_node
                .to_str()
                .context("non-UTF8 placeholder path")?;
            let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(path_str), is_dir);
            let presenter = LeafFilePresenter::new(url, queue.clone(), Arc::clone(&core));
            NSFileCoordinator::addFilePresenter(ProtocolObject::from_ref(&*presenter));
            presenters.push(presenter);
        }
        Ok(())
    })();

    if let Err(err) = create_res {
        for presenter in &presenters {
            NSFileCoordinator::removeFilePresenter(ProtocolObject::from_ref(&**presenter));
        }
        let _ = fs::remove_dir_all(&offer_dir);
        return Err(err);
    }

    Ok(MacOfferEntry {
        offer_id,
        core,
        presenters,
    })
}

fn register_mac_offer(entry: MacOfferEntry) -> Vec<MacOfferEntry> {
    let mut evicted = Vec::new();
    let mut offers = MAC_OFFERS.lock().unwrap();
    if let Some(pos) = offers
        .iter()
        .position(|item| item.offer_id == entry.offer_id)
    {
        if let Some(existing) = offers.remove(pos) {
            evicted.push(existing);
        }
    }
    offers.push_back(entry);
    while offers.len() > MAX_ACTIVE_OFFERS {
        if let Some(pos) = offers.iter().position(|item| {
            !item.core.offer.is_in_flight() && !item.core.paste_in_flight.load(Ordering::Acquire)
        }) {
            if let Some(item) = offers.remove(pos) {
                evicted.push(item);
                continue;
            }
        }
        if offers.len() > MAX_ACTIVE_OFFERS * 2 {
            if let Some(item) = offers.pop_front() {
                evicted.push(item);
                continue;
            }
        }
        break;
    }
    evicted
}

fn remove_registered_offer(offer_id: Uuid) -> Option<MacOfferEntry> {
    let mut offers = MAC_OFFERS.lock().unwrap();
    let pos = offers.iter().position(|item| item.offer_id == offer_id)?;
    offers.remove(pos)
}

fn active_core() -> Option<Arc<MacOfferCore>> {
    let active_id = (*ACTIVE_OFFER_ID.lock().unwrap())?;
    let offers = MAC_OFFERS.lock().unwrap();
    offers
        .iter()
        .rev()
        .find(|entry| entry.offer_id == active_id)
        .map(|entry| Arc::clone(&entry.core))
}

fn top_urls_for_offer(core: &MacOfferCore) -> Result<Vec<Retained<NSURL>>> {
    let mut urls = Vec::with_capacity(core.offer.manifest.top.len());
    for top_item in &core.offer.manifest.top {
        let path = core.offer_dir.join(&top_item.name);
        let path_str = path.to_str().context("non-UTF8 placeholder path")?;
        let is_dir = top_item.kind == TopKind::Dir;
        urls.push(NSURL::fileURLWithPath_isDirectory(
            &NSString::from_str(path_str),
            is_dir,
        ));
    }
    Ok(urls)
}

fn write_file_urls_to_pasteboard(pb: &NSPasteboard, core: &MacOfferCore) -> Result<u64> {
    let writers: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = top_urls_for_offer(core)?
        .into_iter()
        .map(ProtocolObject::from_retained)
        .collect();
    let array = NSArray::from_retained_slice(&writers);
    pb.clearContents();
    ensure!(pb.writeObjects(&array), "NSPasteboard writeObjects failed");
    Ok(pb.changeCount() as u64)
}

fn write_initial_offer_to_pasteboard(pb: &NSPasteboard, core: &MacOfferCore) -> Result<u64> {
    write_file_urls_to_pasteboard(pb, core)
}

fn write_upgraded_offer_to_pasteboard(pb: &NSPasteboard, core: &MacOfferCore) -> Result<u64> {
    if core.offer.manifest.payload_kind == PayloadKind::Image && core.offer.manifest.top.len() == 1
    {
        let top_name = &core
            .offer
            .manifest
            .top
            .first()
            .context("missing top image item")?
            .name;
        let path = core.offer_dir.join(top_name);
        let bytes = fs::read(&path).context("failed to read hydrated image")?;
        let png_data = NSData::with_bytes(&bytes);
        let item = NSPasteboardItem::new();
        ensure!(
            item.setData_forType(&png_data, unsafe { NSPasteboardTypePNG }),
            "NSPasteboardItem setData(PNG) failed"
        );
        if let Some(tiff_data) =
            NSBitmapImageRep::imageRepWithData(&png_data).and_then(|rep| rep.TIFFRepresentation())
        {
            let _ = item.setData_forType(&tiff_data, unsafe { NSPasteboardTypeTIFF });
        }
        let path_str = path.to_str().context("non-UTF8 image path")?;
        let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(path_str), false);
        let url_str = url.absoluteString().context("missing image file URL")?;
        ensure!(
            item.setString_forType(&url_str, unsafe { NSPasteboardTypeFileURL }),
            "NSPasteboardItem setString(file-url) failed"
        );
        let obj: Retained<ProtocolObject<dyn NSPasteboardWriting>> =
            ProtocolObject::from_retained(item);
        let array = NSArray::from_retained_slice(&[obj]);
        pb.clearContents();
        ensure!(pb.writeObjects(&array), "NSPasteboard writeObjects failed");
        return Ok(pb.changeCount() as u64);
    }

    write_file_urls_to_pasteboard(pb, core)
}

fn frontmost_non_finder_pid() -> Option<libc::pid_t> {
    let active = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    let pid = active.processIdentifier();
    if pid <= 0 || pid == std::process::id() as libc::pid_t {
        return None;
    }
    if active
        .bundleIdentifier()
        .is_some_and(|id| id.to_string() == FINDER_BUNDLE_ID)
    {
        return None;
    }
    Some(pid)
}

fn is_paste_menu_action(identifier: Option<&str>, title: Option<&str>) -> bool {
    if let Some(id) = identifier {
        if matches!(id, "paste:" | "pasteAsPlainText:" | "pasteAndMatchStyle:") {
            return true;
        }
    }
    let Some(raw) = title else {
        return false;
    };
    let trimmed = raw.trim().trim_end_matches(&['.', '…'][..]).trim();
    matches!(
        trimmed,
        "粘贴" | "Paste" | "粘贴项目" | "Paste Item" | "粘贴并匹配样式" | "Paste and Match Style"
    )
}

fn copy_ax_string(element: AXUIElementRef, attr: &str) -> Option<String> {
    let attr_cf = CFString::new(attr);
    let mut raw: CFTypeRef = std::ptr::null();
    let err =
        unsafe { AXUIElementCopyAttributeValue(element, attr_cf.as_concrete_TypeRef(), &mut raw) };
    if err != 0 || raw.is_null() {
        return None;
    }
    let cf_type = unsafe { CFType::wrap_under_create_rule(raw) };
    cf_type.downcast::<CFString>().map(|s| s.to_string())
}

fn point_is_paste_menu_item(location: CGPoint) -> bool {
    let sys = unsafe { AXUIElementCreateSystemWide() };
    if sys.is_null() {
        return false;
    }
    let _sys_guard = CFReleaseGuard(sys);
    unsafe {
        let _ = AXUIElementSetMessagingTimeout(sys, 0.05);
    }
    let mut hit: AXUIElementRef = std::ptr::null_mut();
    let err = unsafe {
        AXUIElementCopyElementAtPosition(sys, location.x as f32, location.y as f32, &mut hit)
    };
    if err != 0 || hit.is_null() {
        return false;
    }
    let _hit_guard = CFReleaseGuard(hit);
    let Some(role) = copy_ax_string(hit, "AXRole") else {
        return false;
    };
    if role != "AXMenuItem" {
        return false;
    }
    let identifier = copy_ax_string(hit, "AXIdentifier");
    let title = copy_ax_string(hit, "AXTitle");
    is_paste_menu_action(identifier.as_deref(), title.as_deref())
}

fn post_key_chord(key: u16, flags: Option<CGEventFlags>) -> bool {
    let Ok(source) = CGEventSource::new(CGEventSourceStateID::Private) else {
        return false;
    };
    let (Ok(down), Ok(up)) = (
        CGEvent::new_keyboard_event(source.clone(), key, true),
        CGEvent::new_keyboard_event(source, key, false),
    ) else {
        return false;
    };
    for event in [down, up] {
        if let Some(flags) = flags {
            event.set_flags(flags);
        }
        event.set_integer_value_field(EventField::EVENT_SOURCE_USER_DATA, REPLAY_USER_DATA);
        event.post(CGEventTapLocation::Session);
    }
    true
}

fn trigger_non_finder_paste(target_pid: libc::pid_t, via_menu_click: bool) {
    let Some(app) = TAP_APP
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap()
        .clone()
    else {
        return;
    };
    let Some(core) = active_core() else {
        return;
    };
    if !is_active_offer_stamp(NSPasteboard::generalPasteboard().changeCount() as u64)
        || core.pasteboard_upgraded.load(Ordering::Acquire)
    {
        return;
    }
    if core.paste_in_flight.swap(true, Ordering::AcqRel) {
        return;
    }

    std::thread::spawn(move || {
        let _flight_guard = PasteInFlightGuard(&core.paste_in_flight);
        if via_menu_click {
            let _ = post_key_chord(KeyCode::ESCAPE, None);
        }
        if hydrate_offer_in_place(&core).is_err() {
            return;
        }

        let (tx, rx) = std::sync::mpsc::channel();
        let core_main = Arc::clone(&core);
        let scheduled = app.run_on_main_thread(move || {
            let pb = NSPasteboard::generalPasteboard();
            let current_stamp = pb.changeCount() as u64;
            if !is_active_offer_stamp(current_stamp) {
                let _ = tx.send(false);
                return;
            }
            if active_core()
                .is_none_or(|c| c.offer.manifest.offer_id != core_main.offer.manifest.offer_id)
            {
                let _ = tx.send(false);
                return;
            }
            if !core_main.pasteboard_upgraded.load(Ordering::Acquire) {
                let Ok(new_stamp) = write_upgraded_offer_to_pasteboard(&pb, &core_main) else {
                    let _ = tx.send(false);
                    return;
                };
                ACTIVE_STAMP.store(new_stamp, Ordering::Release);
                core_main.pasteboard_upgraded.store(true, Ordering::Release);
            }
            let same_target = NSWorkspace::sharedWorkspace()
                .frontmostApplication()
                .is_some_and(|active| active.processIdentifier() == target_pid);
            let _ = tx.send(same_target);
        });
        if scheduled.is_err() || !rx.recv().unwrap_or(false) {
            return;
        }

        if via_menu_click {
            std::thread::sleep(MENU_DISMISS_SETTLE);
            let (pid_tx, pid_rx) = std::sync::mpsc::channel();
            if app
                .run_on_main_thread(move || {
                    let same_target = NSWorkspace::sharedWorkspace()
                        .frontmostApplication()
                        .is_some_and(|active| active.processIdentifier() == target_pid);
                    let _ = pid_tx.send(same_target);
                })
                .is_err()
                || !pid_rx.recv().unwrap_or(false)
            {
                return;
            }
        }

        let _ = post_key_chord(KeyCode::ANSI_V, Some(COMMAND_FLAG));
    });
}

unsafe extern "C" fn paste_tap_callback(
    _proxy: CGEventTapProxy,
    event_type: u32,
    event: CGEventRef,
    _user_info: *mut c_void,
) -> CGEventRef {
    if event_type == CGEventType::TapDisabledByTimeout as u32
        || event_type == CGEventType::TapDisabledByUserInput as u32
    {
        if ACTIVE_VALID.load(Ordering::Acquire) {
            let port = PASTE_TAP_PORT.load(Ordering::Acquire) as CFMachPortRef;
            if !port.is_null() {
                unsafe {
                    CGEventTapEnable(port, true);
                }
            }
        }
        return event;
    }

    if event.is_null() {
        return event;
    }

    if event_type == CGEventType::LeftMouseUp as u32
        && SWALLOW_LEFT_UP.swap(false, Ordering::AcqRel)
    {
        return std::ptr::null_mut();
    }

    if !ACTIVE_VALID.load(Ordering::Acquire) {
        return event;
    }

    let Some(core) = active_core() else {
        return event;
    };
    if core.pasteboard_upgraded.load(Ordering::Acquire)
        || core.paste_in_flight.load(Ordering::Acquire)
    {
        return event;
    }
    if NSPasteboard::generalPasteboard().changeCount() as u64
        != ACTIVE_STAMP.load(Ordering::Acquire)
    {
        return event;
    }

    if event_type == CGEventType::KeyDown as u32 {
        let keycode =
            unsafe { CGEventGetIntegerValueField(event, EventField::KEYBOARD_EVENT_KEYCODE) };
        if keycode != KeyCode::ANSI_V as i64 {
            return event;
        }
        let user_data =
            unsafe { CGEventGetIntegerValueField(event, EventField::EVENT_SOURCE_USER_DATA) };
        if user_data == REPLAY_USER_DATA {
            return event;
        }
        let flags = CGEventFlags::from_bits_truncate(unsafe { CGEventGetFlags(event) });
        if !flags.contains(COMMAND_FLAG) || flags.intersects(DISALLOWED_MODIFIERS) {
            return event;
        }
        let Some(target_pid) = frontmost_non_finder_pid() else {
            return event;
        };
        trigger_non_finder_paste(target_pid, false);
        return std::ptr::null_mut();
    }

    if event_type == CGEventType::LeftMouseDown as u32 {
        let Some(target_pid) = frontmost_non_finder_pid() else {
            return event;
        };
        let loc = unsafe { CGEventGetLocation(event) };
        if point_is_paste_menu_item(loc) {
            SWALLOW_LEFT_UP.store(true, Ordering::Release);
            trigger_non_finder_paste(target_pid, true);
            return std::ptr::null_mut();
        }
    }

    event
}

fn sync_paste_tap_on_main(app: &AppHandle, enable: bool) {
    *TAP_APP.get_or_init(|| Mutex::new(None)).lock().unwrap() = Some(app.clone());
    let mut slot = INSTALLED_TAP
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap();

    if !enable {
        slot.take();
        return;
    }

    let ready = crate::permissions::clipboard_ready();
    let prev = LAST_TAP_READY.swap(i32::from(ready), Ordering::AcqRel);
    if prev != i32::from(ready) {
        tracing::info!(
            target: "screenswitch",
            event = "clipboard_paste_tap_status",
            ready
        );
    }
    if !ready {
        slot.take();
        return;
    }

    if let Some(installed) = slot.as_ref() {
        unsafe {
            CGEventTapEnable(installed.0.port.as_concrete_TypeRef(), true);
        }
        return;
    }

    let mask = (1u64 << (CGEventType::KeyDown as u32))
        | (1u64 << (CGEventType::LeftMouseDown as u32))
        | (1u64 << (CGEventType::LeftMouseUp as u32));
    let raw_port = unsafe {
        CGEventTapCreate(
            K_CG_SESSION_EVENT_TAP,
            K_CG_HEAD_INSERT_EVENT_TAP,
            K_CG_EVENT_TAP_OPTION_DEFAULT,
            mask,
            paste_tap_callback,
            std::ptr::null_mut(),
        )
    };
    if raw_port.is_null() {
        return;
    }
    let port = unsafe { CFMachPort::wrap_under_create_rule(raw_port) };
    let Ok(source) = port.create_runloop_source(0) else {
        unsafe {
            CFMachPortInvalidate(port.as_concrete_TypeRef());
        }
        return;
    };
    PASTE_TAP_PORT.store(port.as_concrete_TypeRef() as u64, Ordering::Release);
    CFRunLoop::get_main().add_source(&source, unsafe { kCFRunLoopCommonModes });
    unsafe {
        CGEventTapEnable(port.as_concrete_TypeRef(), true);
    }
    *slot = Some(SendSyncTap(InstalledTap { port, source }));
}

pub(super) fn stamp() -> Option<u64> {
    Some(NSPasteboard::generalPasteboard().changeCount() as u64)
}

pub(super) fn is_active_offer_stamp(stamp: u64) -> bool {
    ACTIVE_VALID.load(Ordering::Acquire) && ACTIVE_STAMP.load(Ordering::Acquire) == stamp
}

pub(super) fn read_transfer_mode() -> TransferMode {
    let pb = NSPasteboard::generalPasteboard();
    for name in [
        "Preferred DropEffect",
        "application/x-qt-windows-mime;value=\"Preferred DropEffect\"",
    ] {
        let ptype = NSString::from_str(name);
        if let Some(data) = pb.dataForType(&ptype) {
            let bytes = unsafe { data.as_bytes_unchecked() };
            if bytes.len() >= 4 {
                let effect = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                if (effect & 2) != 0 && (effect & 1) == 0 {
                    return TransferMode::Cut;
                }
            }
        }
    }
    let finder_cut = NSString::from_str("com.apple.finder.cut");
    if pb
        .dataForType(&finder_cut)
        .is_some_and(|d| unsafe { d.as_bytes_unchecked() } == [1])
        || pb
            .stringForType(&finder_cut)
            .is_some_and(|s| s.to_string() == "1")
    {
        return TransferMode::Cut;
    }
    TransferMode::Copy
}

pub(super) fn publish_offer(app: &AppHandle, offer: Arc<SharedOffer>) -> Result<u64> {
    let stage_root = ensure_stage_root()?;
    let entry = prepare_offer_entry(&stage_root, offer)?;
    let offer_id = entry.offer_id;
    let core = Arc::clone(&entry.core);
    let evicted = register_mac_offer(entry);
    for old in evicted {
        old.cleanup();
    }

    let app_main = app.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let run_res = app.run_on_main_thread(move || {
        let pb = NSPasteboard::generalPasteboard();
        let res = write_initial_offer_to_pasteboard(&pb, &core);
        if let Ok(change) = res {
            *ACTIVE_OFFER_ID.lock().unwrap() = Some(offer_id);
            ACTIVE_STAMP.store(change, Ordering::Release);
            ACTIVE_VALID.store(true, Ordering::Release);
            sync_paste_tap_on_main(&app_main, true);
        }
        let _ = tx.send(res);
    });
    if let Err(err) = run_res {
        if let Some(failed) = remove_registered_offer(offer_id) {
            failed.cleanup();
        }
        return Err(err.into());
    }
    match rx
        .recv()
        .context("main thread dropped pasteboard publish")?
    {
        Ok(change) => Ok(change),
        Err(err) => {
            if let Some(failed) = remove_registered_offer(offer_id) {
                failed.cleanup();
            }
            Err(err)
        }
    }
}

pub(super) fn clear_offer(app: &AppHandle, expected_stamp: Option<u64>) {
    let was_valid = ACTIVE_VALID.swap(false, Ordering::AcqRel);
    let last_active_stamp = ACTIVE_STAMP.load(Ordering::Acquire);
    *ACTIVE_OFFER_ID.lock().unwrap() = None;

    let app_main = app.clone();
    let _ = app.run_on_main_thread(move || {
        sync_paste_tap_on_main(&app_main, false);
        if let Some(expected) = expected_stamp {
            let pb = NSPasteboard::generalPasteboard();
            let current = pb.changeCount() as u64;
            if current == expected || (was_valid && current == last_active_stamp) {
                pb.clearContents();
            }
        }
    });
}

pub(super) fn shutdown() {
    ACTIVE_VALID.store(false, Ordering::Release);
    *ACTIVE_OFFER_ID.lock().unwrap() = None;
    let tap_app = TAP_APP
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap()
        .take();
    if let Some(app) = tap_app {
        let _ = app.run_on_main_thread(|| {
            if let Some(lock) = INSTALLED_TAP.get() {
                lock.lock().unwrap().take();
            }
        });
    } else if let Some(lock) = INSTALLED_TAP.get() {
        lock.lock().unwrap().take();
    }
    let drained: Vec<MacOfferEntry> = MAC_OFFERS.lock().unwrap().drain(..).collect();
    for entry in drained {
        entry.cleanup();
    }
    if let Some(root) = STAGE_ROOT.lock().unwrap().take() {
        cleanup_stale_mounts_under(&root);
        let _ = fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::peer_services::image_clipboard::encode_rgba_png;
    use crate::peer_services::payload::ResolvedBatch;
    use objc2::rc::autoreleasepool;
    use objc2_app_kit::NSImage;
    use objc2_foundation::NSFileCoordinatorReadingOptions;
    use std::sync::atomic::AtomicUsize;

    fn sample_nested_manifest(
        offer_id: Uuid,
        folder: &str,
        sub: &str,
        file: &str,
        content: &[u8],
    ) -> Manifest {
        let sub_dir = format!("{folder}/{sub}");
        let rel_file = format!("{folder}/{sub}/{file}");
        let empty_dir = format!("{folder}/EmptyDir");
        let zero_file = format!("{folder}/zero.txt");
        let nodes = vec![
            Node::Dir {
                rel_path: folder.into(),
            },
            Node::Dir {
                rel_path: empty_dir,
            },
            Node::Dir { rel_path: sub_dir },
            Node::File {
                rel_path: rel_file,
                size: content.len() as u64,
            },
            Node::File {
                rel_path: zero_file,
                size: 0,
            },
        ];
        Manifest::parse(
            &serde_json::to_vec(&serde_json::json!({
                "type": "clipboard",
                "contentType": "application/x-screenswitch-payload-v2",
                "offerId": offer_id,
                "mode": "copy",
                "payloadKind": "files",
                "top": [{ "name": folder, "kind": "dir" }],
                "nodes": nodes,
            }))
            .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn uncoordinated_reads_stay_lazy_while_nsfilecoordinator_hydrates_tree_and_empty_dirs() {
        let stage_dir = tempfile::tempdir().unwrap();
        let payload_dir = tempfile::tempdir().unwrap();
        let payload_root = payload_dir.path().to_path_buf();

        let folder = "A & B";
        let sub = "Sub";
        let file = "café 测试.txt";
        let content = b"coordinated apfs hydration payload";
        fs::create_dir_all(payload_root.join(folder).join("EmptyDir")).unwrap();
        fs::create_dir_all(payload_root.join(folder).join(sub)).unwrap();
        fs::write(payload_root.join(folder).join(sub).join(file), content).unwrap();
        fs::write(payload_root.join(folder).join("zero.txt"), b"").unwrap();

        let fetches = Arc::new(AtomicUsize::new(0));
        let fetches_clone = Arc::clone(&fetches);
        let resolved_root = payload_root.clone();
        let offer = SharedOffer::for_test(
            sample_nested_manifest(Uuid::new_v4(), folder, sub, file, content),
            Arc::new(move || {
                fetches_clone.fetch_add(1, Ordering::SeqCst);
                Ok(Arc::new(ResolvedBatch {
                    stage_root: resolved_root.clone(),
                }))
            }),
        );

        let entry = prepare_offer_entry(stage_dir.path(), offer).unwrap();
        let placeholder_file = entry.core.offer_dir.join(folder).join(sub).join(file);
        let placeholder_empty = entry.core.offer_dir.join(folder).join("EmptyDir");
        let placeholder_zero = entry.core.offer_dir.join(folder).join("zero.txt");

        assert!(placeholder_empty.is_dir());
        assert_eq!(fs::metadata(&placeholder_file).unwrap().len(), 0);
        assert_eq!(fs::metadata(&placeholder_zero).unwrap().len(), 0);
        assert_eq!(fetches.load(Ordering::SeqCst), 0);

        autoreleasepool(|_| {
            let pb = NSPasteboard::pasteboardWithUniqueName();
            write_initial_offer_to_pasteboard(&pb, &entry.core).unwrap();
            if let Some(items) = pb.pasteboardItems() {
                for item in items.iter() {
                    let _ = item.stringForType(unsafe { NSPasteboardTypeFileURL });
                }
            }
            assert_eq!(fetches.load(Ordering::SeqCst), 0);

            let url = NSURL::fileURLWithPath_isDirectory(
                &NSString::from_str(placeholder_file.to_str().unwrap()),
                false,
            );
            let coordinator = NSFileCoordinator::new();
            let hydrated_bytes: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
            let cap = Arc::clone(&hydrated_bytes);
            let path_clone = placeholder_file.clone();
            let block = block2::RcBlock::new(move |_read_url: std::ptr::NonNull<NSURL>| {
                *cap.lock().unwrap() = fs::read(&path_clone).ok();
            });
            coordinator.coordinateReadingItemAtURL_options_error_byAccessor(
                &url,
                NSFileCoordinatorReadingOptions(0),
                None,
                &block,
            );
            assert_eq!(
                hydrated_bytes.lock().unwrap().as_deref(),
                Some(&content[..])
            );
            assert_eq!(fetches.load(Ordering::SeqCst), 1);

            pb.clearContents();
            let _: () = unsafe { msg_send![&pb, releaseGlobally] };
        });

        assert_eq!(fs::read(&placeholder_zero).unwrap(), b"");
        assert!(placeholder_empty.is_dir());
        entry.cleanup();
    }

    #[test]
    fn non_finder_upgrade_publishes_hydrated_files_and_inline_image_with_new_changecount() {
        let stage_dir = tempfile::tempdir().unwrap();
        let payload_dir = tempfile::tempdir().unwrap();
        let payload_root = payload_dir.path().to_path_buf();

        let file_bytes = vec![b'z'; 3581];
        fs::write(payload_root.join("workbuddy.json"), &file_bytes).unwrap();
        let file_manifest = Manifest::parse(
            &serde_json::to_vec(&serde_json::json!({
                "type": "clipboard",
                "contentType": "application/x-screenswitch-payload-v2",
                "offerId": Uuid::new_v4(),
                "mode": "copy",
                "payloadKind": "files",
                "top": [{ "name": "workbuddy.json", "kind": "file" }],
                "nodes": [{ "kind": "file", "relPath": "workbuddy.json", "size": file_bytes.len() as u64 }],
            }))
            .unwrap(),
        )
        .unwrap();
        let file_fetches = Arc::new(AtomicUsize::new(0));
        let ff = Arc::clone(&file_fetches);
        let pr1 = payload_root.clone();
        let file_offer = SharedOffer::for_test(
            file_manifest,
            Arc::new(move || {
                ff.fetch_add(1, Ordering::SeqCst);
                Ok(Arc::new(ResolvedBatch {
                    stage_root: pr1.clone(),
                }))
            }),
        );
        let file_entry = prepare_offer_entry(stage_dir.path(), file_offer).unwrap();
        let staged_json = file_entry.core.offer_dir.join("workbuddy.json");
        assert_eq!(fs::metadata(&staged_json).unwrap().len(), 0);

        let rgba = vec![
            255, 0, 0, 255, 0, 255, 0, 255, //
            0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let png_bytes = encode_rgba_png(2, 2, &rgba).unwrap();
        let image_name = "Clipboard-20261214-000000.png";
        fs::write(payload_root.join(image_name), &png_bytes).unwrap();
        let img_manifest = Manifest::parse(
            &serde_json::to_vec(&serde_json::json!({
                "type": "clipboard",
                "contentType": "application/x-screenswitch-payload-v2",
                "offerId": Uuid::new_v4(),
                "mode": "copy",
                "payloadKind": "image",
                "top": [{ "name": image_name, "kind": "file" }],
                "nodes": [{ "kind": "file", "relPath": image_name, "size": png_bytes.len() as u64 }],
            }))
            .unwrap(),
        )
        .unwrap();
        let img_fetches = Arc::new(AtomicUsize::new(0));
        let ifetch = Arc::clone(&img_fetches);
        let pr2 = payload_root.clone();
        let img_offer = SharedOffer::for_test(
            img_manifest,
            Arc::new(move || {
                ifetch.fetch_add(1, Ordering::SeqCst);
                Ok(Arc::new(ResolvedBatch {
                    stage_root: pr2.clone(),
                }))
            }),
        );
        let img_entry = prepare_offer_entry(stage_dir.path(), img_offer).unwrap();
        let staged_png = img_entry.core.offer_dir.join(image_name);
        assert_eq!(fs::metadata(&staged_png).unwrap().len(), 0);

        autoreleasepool(|_| {
            let pb = NSPasteboard::pasteboardWithUniqueName();
            let c1 = write_initial_offer_to_pasteboard(&pb, &file_entry.core).unwrap();
            assert_eq!(fs::metadata(&staged_json).unwrap().len(), 0);
            hydrate_offer_in_place(&file_entry.core).unwrap();
            let c2 = write_upgraded_offer_to_pasteboard(&pb, &file_entry.core).unwrap();
            assert_ne!(c1, c2);
            assert_eq!(fs::metadata(&staged_json).unwrap().len(), 3581);
            assert_eq!(fs::read(&staged_json).unwrap(), file_bytes);
            assert_eq!(file_fetches.load(Ordering::SeqCst), 1);

            let c3 = write_initial_offer_to_pasteboard(&pb, &img_entry.core).unwrap();
            assert_eq!(img_fetches.load(Ordering::SeqCst), 0);
            hydrate_offer_in_place(&img_entry.core).unwrap();
            let c4 = write_upgraded_offer_to_pasteboard(&pb, &img_entry.core).unwrap();
            assert_ne!(c3, c4);
            assert!(NSImage::canInitWithPasteboard(&pb));
            assert!(NSImage::initWithPasteboard(NSImage::alloc(), &pb).is_some());
            assert_eq!(fs::read(&staged_png).unwrap(), png_bytes);
            assert_eq!(img_fetches.load(Ordering::SeqCst), 1);

            pb.clearContents();
            let _: () = unsafe { msg_send![&pb, releaseGlobally] };
        });

        file_entry.cleanup();
        img_entry.cleanup();
    }

    #[test]
    fn paste_menu_action_matches_localized_identifiers_and_titles() {
        assert!(is_paste_menu_action(Some("paste:"), None));
        assert!(is_paste_menu_action(Some("pasteAsPlainText:"), None));
        assert!(is_paste_menu_action(Some("pasteAndMatchStyle:"), None));
        assert!(is_paste_menu_action(None, Some("粘贴")));
        assert!(is_paste_menu_action(None, Some("Paste")));
        assert!(is_paste_menu_action(None, Some("粘贴项目...")));
        assert!(is_paste_menu_action(None, Some("Paste Item…")));
        assert!(is_paste_menu_action(None, Some("粘贴并匹配样式")));
        assert!(is_paste_menu_action(None, Some("Paste and Match Style")));
        assert!(!is_paste_menu_action(Some("copy:"), Some("Copy")));
        assert!(!is_paste_menu_action(None, Some("粘贴格式")));
    }
}
