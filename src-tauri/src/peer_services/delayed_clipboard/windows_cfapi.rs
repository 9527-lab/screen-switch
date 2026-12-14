//! Windows Cloud Files API (`cldapi.dll`) dehydrated placeholder backend and
//! `CF_HDROP` clipboard publisher. Explorer Right-Click and clipboard viewers
//! inspect placeholder metadata (`0` bytes transferred); `CF_CALLBACK_TYPE_FETCH_DATA`
//! triggers remote payload streaming only when a target app reads file data on Paste.
use super::{
    log_paste_completed, resolve_offer_blocking, staged_node_path, SharedOffer, TransferMode,
    MAX_ACTIVE_OFFERS,
};
use crate::peer_services::payload::Node;
use anyhow::{Context, Result};
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::fs;
use std::mem::{offset_of, size_of};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::FileExt;
use std::path::{Path, PathBuf};
use std::ptr::{copy_nonoverlapping, null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};
use uuid::Uuid;
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{GlobalFree, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Storage::CloudFilters::{
    CfConnectSyncRoot, CfCreatePlaceholders, CfDisconnectSyncRoot, CfExecute, CfRegisterSyncRoot,
    CfReportProviderProgress, CfUnregisterSyncRoot, CF_CALLBACK_INFO, CF_CALLBACK_PARAMETERS,
    CF_CALLBACK_REGISTRATION, CF_CALLBACK_TYPE_CANCEL_FETCH_DATA, CF_CALLBACK_TYPE_FETCH_DATA,
    CF_CALLBACK_TYPE_NONE, CF_CONNECTION_KEY, CF_CONNECT_FLAG_BLOCK_SELF_IMPLICIT_HYDRATION,
    CF_CREATE_FLAG_STOP_ON_ERROR, CF_FS_METADATA, CF_HARDLINK_POLICY_NONE, CF_HYDRATION_POLICY,
    CF_HYDRATION_POLICY_FULL, CF_HYDRATION_POLICY_MODIFIER_NONE, CF_INSYNC_POLICY_NONE,
    CF_OPERATION_INFO, CF_OPERATION_PARAMETERS, CF_OPERATION_PARAMETERS_0,
    CF_OPERATION_PARAMETERS_0_0, CF_OPERATION_TRANSFER_DATA_FLAG_NONE,
    CF_OPERATION_TYPE_TRANSFER_DATA, CF_PLACEHOLDER_CREATE_FLAG_MARK_IN_SYNC,
    CF_PLACEHOLDER_CREATE_INFO, CF_PLACEHOLDER_MANAGEMENT_POLICY_DEFAULT, CF_POPULATION_POLICY,
    CF_POPULATION_POLICY_FULL, CF_POPULATION_POLICY_MODIFIER_NONE,
    CF_REGISTER_FLAG_DISABLE_ON_DEMAND_POPULATION_ON_ROOT, CF_REGISTER_FLAG_MARK_IN_SYNC_ON_ROOT,
    CF_REGISTER_FLAG_UPDATE, CF_SYNC_POLICIES, CF_SYNC_REGISTRATION,
};
use windows_sys::Win32::Storage::FileSystem::{
    GetFinalPathNameByHandleW, FILE_ATTRIBUTE_NORMAL, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    VOLUME_NAME_DOS,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardOwner,
    GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows_sys::Win32::System::Ole::{CF_HDROP, DROPEFFECT_COPY, DROPEFFECT_MOVE};
use windows_sys::Win32::UI::Shell::DROPFILES;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, PostMessageW, RegisterClassW,
    TranslateMessage, HWND_MESSAGE, MSG, WM_DESTROYCLIPBOARD, WM_USER, WNDCLASSW,
};

const STAGE_DIR_NAME: &str = "screenswitch-clipboard-stage";
const WM_APP_CMD: u32 = WM_USER + 43;
const TRANSFER_CHUNK: usize = 64 * 1024;
const STATUS_CLOUD_FILE_NETWORK_UNAVAILABLE: i32 = 0xC000_CF05_u32 as i32;
const PROVIDER_ID: GUID = GUID {
    data1: 0x6c42_7d91,
    data2: 0x8f3a,
    data3: 0x4b12,
    data4: [0x9c, 0x05, 0xa1, 0x3b, 0x44, 0x7e, 0x20, 0x8f],
};

static ACTIVE_VALID: AtomicBool = AtomicBool::new(false);
static OWNER_HWND: AtomicIsize = AtomicIsize::new(0);
static SYNC_ROOT: Mutex<Option<SyncRoot>> = Mutex::new(None);
static CLIPBOARD_WORKER: OnceLock<Result<ClipboardWorker, String>> = OnceLock::new();
static WIN_OFFERS: Mutex<VecDeque<ActiveWinOffer>> = Mutex::new(VecDeque::new());
static ACTIVE_FETCHES: OnceLock<Mutex<HashMap<(i64, i64), Arc<AtomicBool>>>> = OnceLock::new();

struct ActiveWinOffer {
    offer_id: Uuid,
    dir: PathBuf,
    offer: Arc<SharedOffer>,
}

struct SyncRoot {
    root_dir: PathBuf,
    canonical_root: PathBuf,
    connection_key: CF_CONNECTION_KEY,
}

enum Command {
    Publish {
        top_paths: Vec<PathBuf>,
        reply: mpsc::Sender<Result<u64>>,
    },
    Clear {
        expected_stamp: Option<u64>,
        reply: mpsc::Sender<()>,
    },
}

struct ClipboardWorker {
    hwnd: HWND,
    tx: mpsc::Sender<Command>,
}

unsafe impl Send for ClipboardWorker {}
unsafe impl Sync for ClipboardWorker {}

std::thread_local! {
    static WORKER_RX: std::cell::RefCell<Option<mpsc::Receiver<Command>>> =
        const { std::cell::RefCell::new(None) };
}

fn wide_null(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn canonical_dos_path(path: &Path) -> PathBuf {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    if let Ok(file) = fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
    {
        let mut buf = vec![0u16; 1024];
        let len = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle() as _,
                buf.as_mut_ptr(),
                buf.len() as u32,
                VOLUME_NAME_DOS,
            )
        } as usize;
        if len > 0 && len < buf.len() {
            let s = String::from_utf16_lossy(&buf[..len]);
            let stripped = s.strip_prefix("\\\\?\\").unwrap_or(&s);
            return PathBuf::from(stripped);
        }
    }
    path.to_path_buf()
}

fn current_filetime_i64() -> i64 {
    const EPOCH_DIFF_HUNDREDS_NS: i64 = 116_444_736_000_000_000;
    let since_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let ticks =
        (since_unix.as_secs() as i64) * 10_000_000 + (since_unix.subsec_nanos() as i64) / 100;
    EPOCH_DIFF_HUNDREDS_NS + ticks
}

fn active_fetches() -> &'static Mutex<HashMap<(i64, i64), Arc<AtomicBool>>> {
    ACTIVE_FETCHES.get_or_init(|| Mutex::new(HashMap::new()))
}

struct FetchRegistration {
    key: (i64, i64),
    cancel: Arc<AtomicBool>,
}

impl FetchRegistration {
    fn register(key: (i64, i64)) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        active_fetches()
            .lock()
            .unwrap()
            .insert(key, Arc::clone(&cancel));
        Self { key, cancel }
    }
}

impl Drop for FetchRegistration {
    fn drop(&mut self) {
        active_fetches().lock().unwrap().remove(&self.key);
    }
}

fn execute_transfer(
    connection_key: CF_CONNECTION_KEY,
    transfer_key: i64,
    buffer: *const c_void,
    offset: i64,
    length: i64,
    status: i32,
) -> i32 {
    let op_info = CF_OPERATION_INFO {
        StructSize: size_of::<CF_OPERATION_INFO>() as u32,
        Type: CF_OPERATION_TYPE_TRANSFER_DATA,
        ConnectionKey: connection_key,
        TransferKey: transfer_key,
        CorrelationVector: null(),
        SyncStatus: null(),
        RequestKey: 0,
    };
    let mut op_params = CF_OPERATION_PARAMETERS {
        ParamSize: (offset_of!(CF_OPERATION_PARAMETERS, Anonymous)
            + size_of::<CF_OPERATION_PARAMETERS_0_0>()) as u32,
        Anonymous: CF_OPERATION_PARAMETERS_0 {
            TransferData: CF_OPERATION_PARAMETERS_0_0 {
                Flags: CF_OPERATION_TRANSFER_DATA_FLAG_NONE,
                CompletionStatus: status,
                Buffer: buffer,
                Offset: offset,
                Length: length,
            },
        },
    };
    unsafe { CfExecute(&op_info, &mut op_params) }
}

fn lookup_offer_file(offer_id: Uuid, node_index: usize) -> Option<(Arc<SharedOffer>, String)> {
    let offers = WIN_OFFERS.lock().unwrap();
    let entry = offers.iter().rev().find(|item| item.offer_id == offer_id)?;
    let rel_path = match entry.offer.manifest.nodes.get(node_index)? {
        Node::File { rel_path, .. } => rel_path.clone(),
        Node::Dir { .. } => return None,
    };
    Some((Arc::clone(&entry.offer), rel_path))
}

unsafe extern "system" fn on_cancel_fetch_data(
    callback_info: *const CF_CALLBACK_INFO,
    _callback_params: *const CF_CALLBACK_PARAMETERS,
) {
    if callback_info.is_null() {
        return;
    }
    let info = unsafe { *callback_info };
    if let Some(flag) = active_fetches()
        .lock()
        .unwrap()
        .get(&(info.ConnectionKey, info.TransferKey))
        .cloned()
    {
        flag.store(true, Ordering::Release);
    }
}

unsafe extern "system" fn on_fetch_data(
    callback_info: *const CF_CALLBACK_INFO,
    callback_params: *const CF_CALLBACK_PARAMETERS,
) {
    if callback_info.is_null() || callback_params.is_null() {
        return;
    }
    let info = unsafe { *callback_info };
    let fetch = unsafe { (*callback_params).Anonymous.FetchData };
    let id_slice = if !info.FileIdentity.is_null() && info.FileIdentityLength >= 24 {
        unsafe {
            std::slice::from_raw_parts(
                info.FileIdentity as *const u8,
                info.FileIdentityLength as usize,
            )
        }
    } else {
        &[]
    };

    let connection_key = info.ConnectionKey;
    let transfer_key = info.TransferKey;
    let file_size = info.FileSize;
    let req_offset = fetch.RequiredFileOffset;
    let req_length = fetch.RequiredLength;

    let Ok(id_bytes): Result<[u8; 24], _> = id_slice.get(..24).unwrap_or_default().try_into()
    else {
        let _ = execute_transfer(
            connection_key,
            transfer_key,
            null(),
            req_offset,
            0,
            STATUS_CLOUD_FILE_NETWORK_UNAVAILABLE,
        );
        return;
    };

    let offer_id = Uuid::from_bytes(id_bytes[..16].try_into().unwrap());
    let node_index = u64::from_le_bytes(id_bytes[16..24].try_into().unwrap()) as usize;

    thread::spawn(move || {
        hydrate_request(
            connection_key,
            transfer_key,
            file_size,
            req_offset,
            req_length,
            offer_id,
            node_index,
        );
    });
}

fn hydrate_request(
    connection_key: CF_CONNECTION_KEY,
    transfer_key: i64,
    file_size: i64,
    req_offset: i64,
    req_length: i64,
    offer_id: Uuid,
    node_index: usize,
) {
    let registration = FetchRegistration::register((connection_key, transfer_key));

    let Some((offer, rel_path)) = lookup_offer_file(offer_id, node_index) else {
        let _ = execute_transfer(
            connection_key,
            transfer_key,
            null(),
            req_offset,
            0,
            STATUS_CLOUD_FILE_NETWORK_UNAVAILABLE,
        );
        return;
    };

    let Ok(batch) = resolve_offer_blocking(&offer, None, || unsafe {
        let _ = CfReportProviderProgress(connection_key, transfer_key, file_size, 0);
    }) else {
        let _ = execute_transfer(
            connection_key,
            transfer_key,
            null(),
            req_offset,
            0,
            STATUS_CLOUD_FILE_NETWORK_UNAVAILABLE,
        );
        return;
    };

    log_paste_completed(&offer);

    if req_length <= 0 {
        let _ = execute_transfer(connection_key, transfer_key, null(), req_offset, 0, 0);
        return;
    }

    let path = staged_node_path(&batch, &rel_path);
    let Ok(file) = fs::File::open(&path) else {
        let _ = execute_transfer(
            connection_key,
            transfer_key,
            null(),
            req_offset,
            0,
            STATUS_CLOUD_FILE_NETWORK_UNAVAILABLE,
        );
        return;
    };

    let actual_size = file_size.max(0) as u64;
    let mut cur_offset = req_offset.max(0) as u64;
    let mut remaining = (req_length.max(0) as u64).min(actual_size.saturating_sub(cur_offset));
    if remaining == 0 {
        let _ = execute_transfer(connection_key, transfer_key, null(), req_offset, 0, 0);
        return;
    }
    let mut buf = vec![0u8; TRANSFER_CHUNK];

    while remaining > 0 {
        if registration.cancel.load(Ordering::Acquire) {
            return;
        }
        let chunk_len = remaining.min(TRANSFER_CHUNK as u64) as usize;
        buf[..chunk_len].fill(0);

        if cur_offset < actual_size {
            let file_want = ((actual_size - cur_offset) as usize).min(chunk_len);
            let mut filled = 0;
            while filled < file_want {
                match file.seek_read(&mut buf[filled..file_want], cur_offset + filled as u64) {
                    Ok(0) => break,
                    Ok(n) => filled += n,
                    Err(_) => {
                        let _ = execute_transfer(
                            connection_key,
                            transfer_key,
                            null(),
                            cur_offset as i64,
                            0,
                            STATUS_CLOUD_FILE_NETWORK_UNAVAILABLE,
                        );
                        return;
                    }
                }
            }
        }

        let hr = execute_transfer(
            connection_key,
            transfer_key,
            buf.as_ptr() as *const c_void,
            cur_offset as i64,
            chunk_len as i64,
            0,
        );
        if hr < 0 {
            return;
        }
        cur_offset += chunk_len as u64;
        remaining -= chunk_len as u64;
        unsafe {
            let completed = cur_offset.min(actual_size) as i64;
            let _ = CfReportProviderProgress(connection_key, transfer_key, file_size, completed);
        }
    }
}

fn init_sync_root_at(root_dir: PathBuf) -> Result<SyncRoot> {
    if let Some(parent) = root_dir.parent() {
        fs::create_dir_all(parent)?;
    }
    if root_dir.exists() {
        let raw_wide = wide_null(root_dir.as_os_str());
        unsafe {
            let _ = CfUnregisterSyncRoot(raw_wide.as_ptr());
        }
        let _ = fs::remove_dir_all(&root_dir);
    }
    fs::create_dir_all(&root_dir)?;
    let canonical_root = canonical_dos_path(&root_dir);
    let root_wide = wide_null(canonical_root.as_os_str());
    unsafe {
        let _ = CfUnregisterSyncRoot(root_wide.as_ptr());
    }

    let provider_name: Vec<u16> = "ScreenSwitch\0".encode_utf16().collect();
    let provider_version: Vec<u16> = "1.0\0".encode_utf16().collect();
    let reg = CF_SYNC_REGISTRATION {
        StructSize: size_of::<CF_SYNC_REGISTRATION>() as u32,
        ProviderName: provider_name.as_ptr(),
        ProviderVersion: provider_version.as_ptr(),
        SyncRootIdentity: null(),
        SyncRootIdentityLength: 0,
        FileIdentity: null(),
        FileIdentityLength: 0,
        ProviderId: PROVIDER_ID,
    };
    let policies = CF_SYNC_POLICIES {
        StructSize: size_of::<CF_SYNC_POLICIES>() as u32,
        Hydration: CF_HYDRATION_POLICY {
            Primary: CF_HYDRATION_POLICY_FULL,
            Modifier: CF_HYDRATION_POLICY_MODIFIER_NONE,
        },
        Population: CF_POPULATION_POLICY {
            Primary: CF_POPULATION_POLICY_FULL,
            Modifier: CF_POPULATION_POLICY_MODIFIER_NONE,
        },
        InSync: CF_INSYNC_POLICY_NONE,
        HardLink: CF_HARDLINK_POLICY_NONE,
        PlaceholderManagement: CF_PLACEHOLDER_MANAGEMENT_POLICY_DEFAULT,
    };
    let base_flags = CF_REGISTER_FLAG_DISABLE_ON_DEMAND_POPULATION_ON_ROOT
        | CF_REGISTER_FLAG_MARK_IN_SYNC_ON_ROOT;
    let mut hr = unsafe { CfRegisterSyncRoot(root_wide.as_ptr(), &reg, &policies, base_flags) };
    if hr < 0 {
        hr = unsafe {
            CfRegisterSyncRoot(
                root_wide.as_ptr(),
                &reg,
                &policies,
                base_flags | CF_REGISTER_FLAG_UPDATE,
            )
        };
    }
    anyhow::ensure!(hr >= 0, "CfRegisterSyncRoot failed: 0x{:08x}", hr as u32);

    let callbacks = [
        CF_CALLBACK_REGISTRATION {
            Type: CF_CALLBACK_TYPE_FETCH_DATA,
            Callback: Some(on_fetch_data),
        },
        CF_CALLBACK_REGISTRATION {
            Type: CF_CALLBACK_TYPE_CANCEL_FETCH_DATA,
            Callback: Some(on_cancel_fetch_data),
        },
        CF_CALLBACK_REGISTRATION {
            Type: CF_CALLBACK_TYPE_NONE,
            Callback: None,
        },
    ];
    let mut connection_key: CF_CONNECTION_KEY = 0;
    let hr = unsafe {
        CfConnectSyncRoot(
            root_wide.as_ptr(),
            callbacks.as_ptr(),
            null(),
            CF_CONNECT_FLAG_BLOCK_SELF_IMPLICIT_HYDRATION,
            &mut connection_key,
        )
    };
    anyhow::ensure!(hr >= 0, "CfConnectSyncRoot failed: 0x{:08x}", hr as u32);

    Ok(SyncRoot {
        root_dir,
        canonical_root,
        connection_key,
    })
}

fn with_sync_root_path(app: &AppHandle) -> Result<PathBuf> {
    let mut guard = SYNC_ROOT.lock().unwrap();
    if let Some(existing) = guard.as_ref() {
        if existing.canonical_root.exists() {
            return Ok(existing.canonical_root.clone());
        }
    }
    if let Some(stale) = guard.take() {
        let root_wide = wide_null(stale.canonical_root.as_os_str());
        unsafe {
            let _ = CfDisconnectSyncRoot(stale.connection_key);
            let _ = CfUnregisterSyncRoot(root_wide.as_ptr());
        }
    }
    let base_dir = app
        .path()
        .app_local_data_dir()
        .unwrap_or_else(|_| std::env::temp_dir());
    let fresh = init_sync_root_at(base_dir.join(STAGE_DIR_NAME))?;
    let canonical = fresh.canonical_root.clone();
    *guard = Some(fresh);
    Ok(canonical)
}

fn rel_to_path(base: &Path, rel_path: &str) -> PathBuf {
    rel_path
        .split('/')
        .fold(base.to_path_buf(), |acc, seg| acc.join(seg))
}

fn create_offer_placeholders(canonical_root: &Path, offer: &Arc<SharedOffer>) -> Result<PathBuf> {
    let offer_id = offer.manifest.offer_id;
    let offer_dir = canonical_root.join(offer_id.simple().to_string());
    if offer_dir.exists() {
        let _ = fs::remove_dir_all(&offer_dir);
    }
    fs::create_dir_all(&offer_dir)?;
    let now = current_filetime_i64();

    for (node_index, node) in offer.manifest.nodes.iter().enumerate() {
        match node {
            Node::Dir { rel_path } => {
                fs::create_dir_all(rel_to_path(&offer_dir, rel_path))?;
            }
            Node::File { rel_path, size } => {
                let (parent_dir, leaf) = match rel_path.rsplit_once('/') {
                    Some((parent_rel, leaf)) => (rel_to_path(&offer_dir, parent_rel), leaf),
                    None => (offer_dir.clone(), rel_path.as_str()),
                };
                fs::create_dir_all(&parent_dir)?;

                let parent_wide = wide_null(parent_dir.as_os_str());
                let leaf_wide = wide_null(std::ffi::OsStr::new(leaf));
                let mut identity = [0u8; 24];
                identity[..16].copy_from_slice(offer_id.as_bytes());
                identity[16..24].copy_from_slice(&(node_index as u64).to_le_bytes());

                let mut info = CF_PLACEHOLDER_CREATE_INFO {
                    RelativeFileName: leaf_wide.as_ptr(),
                    FsMetadata: CF_FS_METADATA {
                        BasicInfo: FILE_BASIC_INFO {
                            CreationTime: now,
                            LastAccessTime: now,
                            LastWriteTime: now,
                            ChangeTime: now,
                            FileAttributes: FILE_ATTRIBUTE_NORMAL,
                        },
                        FileSize: *size as i64,
                    },
                    FileIdentity: identity.as_ptr() as *const c_void,
                    FileIdentityLength: identity.len() as u32,
                    Flags: CF_PLACEHOLDER_CREATE_FLAG_MARK_IN_SYNC,
                    Result: 0,
                    CreateUsn: 0,
                };
                let mut processed = 0u32;
                let hr = unsafe {
                    CfCreatePlaceholders(
                        parent_wide.as_ptr(),
                        &mut info,
                        1,
                        CF_CREATE_FLAG_STOP_ON_ERROR,
                        &mut processed,
                    )
                };
                anyhow::ensure!(
                    hr >= 0 && info.Result >= 0 && processed == 1,
                    "CfCreatePlaceholders({leaf}) failed: hr=0x{:08x}, item=0x{:08x}",
                    hr as u32,
                    info.Result as u32
                );
            }
        }
    }

    Ok(offer_dir)
}

fn register_win_offer(offer: Arc<SharedOffer>, dir: PathBuf) {
    let mut stale_dirs = Vec::new();
    {
        let mut offers = WIN_OFFERS.lock().unwrap();
        let offer_id = offer.manifest.offer_id;
        if let Some(pos) = offers.iter().position(|entry| entry.offer_id == offer_id) {
            if let Some(existing) = offers.remove(pos) {
                if existing.dir != dir {
                    stale_dirs.push(existing.dir);
                }
            }
        }
        offers.push_back(ActiveWinOffer {
            offer_id,
            dir,
            offer,
        });
        while offers.len() > MAX_ACTIVE_OFFERS {
            if let Some(pos) = offers.iter().position(|entry| !entry.offer.is_in_flight()) {
                if let Some(evicted) = offers.remove(pos) {
                    stale_dirs.push(evicted.dir);
                    continue;
                }
            }
            if offers.len() > MAX_ACTIVE_OFFERS * 2 {
                if let Some(evicted) = offers.pop_front() {
                    stale_dirs.push(evicted.dir);
                    continue;
                }
            }
            break;
        }
    }
    for dir in stale_dirs {
        let _ = fs::remove_dir_all(dir);
    }
}

fn worker() -> Result<&'static ClipboardWorker> {
    let entry = CLIPBOARD_WORKER.get_or_init(|| start_worker().map_err(|e| e.to_string()));
    match entry {
        Ok(w) => Ok(w),
        Err(msg) => anyhow::bail!("{msg}"),
    }
}

fn start_worker() -> Result<ClipboardWorker> {
    let (tx, rx) = mpsc::channel::<Command>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<isize, String>>();
    thread::Builder::new()
        .name("clipboard-placeholder".into())
        .spawn(move || {
            WORKER_RX.with(|cell| {
                *cell.borrow_mut() = Some(rx);
            });

            let class_name: Vec<u16> = "ScreenSwitchClipboardOwner\0".encode_utf16().collect();
            let hinstance: HINSTANCE = unsafe { GetModuleHandleW(null()) };
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinstance,
                lpszClassName: class_name.as_ptr(),
                ..Default::default()
            };
            unsafe { RegisterClassW(&wc) };
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    class_name.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    null_mut(),
                    hinstance,
                    null(),
                )
            };
            if hwnd.is_null() {
                let _ = ready_tx.send(Err("CreateWindowExW failed".into()));
                return;
            }
            OWNER_HWND.store(hwnd as isize, Ordering::Release);
            let _ = ready_tx.send(Ok(hwnd as isize));

            let mut msg: MSG = unsafe { std::mem::zeroed() };
            while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        })?;

    let hwnd_raw = ready_rx
        .recv()
        .map_err(|_| anyhow::anyhow!("clipboard worker thread exited"))?
        .map_err(anyhow::Error::msg)?;
    Ok(ClipboardWorker {
        hwnd: hwnd_raw as HWND,
        tx,
    })
}

fn register_format(name: &str) -> Option<u32> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let id = unsafe { RegisterClipboardFormatW(wide.as_ptr()) };
    (id != 0).then_some(id)
}

struct ClipboardGuard;
impl ClipboardGuard {
    fn open(hwnd: HWND) -> Result<Self> {
        for attempt in 0..8 {
            if unsafe { OpenClipboard(hwnd) } != 0 {
                return Ok(Self);
            }
            if attempt < 7 {
                thread::sleep(Duration::from_millis(10));
            }
        }
        anyhow::bail!("OpenClipboard failed")
    }
}
impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn build_hdrop(paths: &[PathBuf]) -> Result<*mut c_void> {
    let header_size = size_of::<DROPFILES>();
    let wide_paths: Vec<Vec<u16>> = paths.iter().map(|p| wide_null(p.as_os_str())).collect();
    let chars_total: usize = wide_paths.iter().map(|w| w.len()).sum::<usize>() + 1;
    let byte_len = header_size + chars_total * size_of::<u16>();

    let h_global = unsafe { GlobalAlloc(GMEM_MOVEABLE, byte_len) };
    anyhow::ensure!(!h_global.is_null(), "GlobalAlloc CF_HDROP failed");
    let ptr = unsafe { GlobalLock(h_global) } as *mut u8;
    if ptr.is_null() {
        unsafe {
            let _ = GlobalFree(h_global);
        }
        anyhow::bail!("GlobalLock CF_HDROP failed");
    }

    let header = DROPFILES {
        pFiles: header_size as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: 0,
        fWide: 1,
    };
    unsafe {
        (ptr as *mut DROPFILES).write_unaligned(header);
        let mut cursor = ptr.add(header_size) as *mut u16;
        for wide in &wide_paths {
            copy_nonoverlapping(wide.as_ptr(), cursor, wide.len());
            cursor = cursor.add(wide.len());
        }
        cursor.write(0);
        let _ = GlobalUnlock(h_global);
    }
    Ok(h_global)
}

fn handle_publish(hwnd: HWND, top_paths: &[PathBuf]) -> Result<u64> {
    let _guard = ClipboardGuard::open(hwnd)?;
    anyhow::ensure!(unsafe { EmptyClipboard() } != 0, "EmptyClipboard failed");
    let h_drop = build_hdrop(top_paths)?;
    if unsafe { SetClipboardData(CF_HDROP as u32, h_drop) }.is_null() {
        unsafe {
            let _ = GlobalFree(h_drop);
        }
        anyhow::bail!("SetClipboardData(CF_HDROP) failed");
    }
    drop(_guard);
    let seq = unsafe { GetClipboardSequenceNumber() } as u64;
    ACTIVE_VALID.store(true, Ordering::Release);
    Ok(seq)
}

fn handle_clear(hwnd: HWND, expected_stamp: Option<u64>) {
    ACTIVE_VALID.store(false, Ordering::Release);
    if expected_stamp.is_none() {
        return;
    }
    if let Ok(_guard) = ClipboardGuard::open(hwnd) {
        if unsafe { GetClipboardOwner() } == hwnd {
            unsafe {
                let _ = EmptyClipboard();
            }
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_CMD => {
            let cmds: Vec<Command> = WORKER_RX.with(|cell| {
                let guard = cell.borrow();
                let Some(rx) = guard.as_ref() else {
                    return Vec::new();
                };
                rx.try_iter().collect()
            });
            for cmd in cmds {
                match cmd {
                    Command::Publish { top_paths, reply } => {
                        let _ = reply.send(handle_publish(hwnd, &top_paths));
                    }
                    Command::Clear {
                        expected_stamp,
                        reply,
                    } => {
                        handle_clear(hwnd, expected_stamp);
                        let _ = reply.send(());
                    }
                }
            }
            0
        }
        WM_DESTROYCLIPBOARD => {
            ACTIVE_VALID.store(false, Ordering::Release);
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) },
    }
}

pub(super) fn stamp() -> Option<u64> {
    let seq = unsafe { GetClipboardSequenceNumber() };
    (seq != 0).then_some(seq as u64)
}

pub(super) fn is_active_offer_stamp(_stamp: u64) -> bool {
    if !ACTIVE_VALID.load(Ordering::Acquire) {
        return false;
    }
    let owner = OWNER_HWND.load(Ordering::Acquire) as HWND;
    !owner.is_null() && unsafe { GetClipboardOwner() } == owner
}

pub(super) fn read_transfer_mode() -> TransferMode {
    let Some(fmt) = register_format("Preferred DropEffect") else {
        return TransferMode::Copy;
    };
    let Ok(_guard) = ClipboardGuard::open(null_mut()) else {
        return TransferMode::Copy;
    };
    if unsafe { IsClipboardFormatAvailable(fmt) } == 0 {
        return TransferMode::Copy;
    }
    let handle = unsafe { GetClipboardData(fmt) };
    if handle.is_null() || unsafe { GlobalSize(handle) } < 4 {
        return TransferMode::Copy;
    }
    let ptr = unsafe { GlobalLock(handle) } as *const u8;
    if ptr.is_null() {
        return TransferMode::Copy;
    }
    let bytes = unsafe { std::slice::from_raw_parts(ptr, 4) };
    let effect = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    unsafe {
        let _ = GlobalUnlock(handle);
    }
    if (effect & DROPEFFECT_MOVE) != 0 && (effect & DROPEFFECT_COPY) == 0 {
        TransferMode::Cut
    } else {
        TransferMode::Copy
    }
}

pub(super) fn publish_offer(app: &AppHandle, offer: Arc<SharedOffer>) -> Result<u64> {
    let canonical_root = with_sync_root_path(app)?;
    let offer_dir = create_offer_placeholders(&canonical_root, &offer)?;
    let top_paths: Vec<PathBuf> = offer
        .manifest
        .top
        .iter()
        .map(|item| offer_dir.join(&item.name))
        .collect();
    register_win_offer(offer, offer_dir);

    let w = worker()?;
    let (reply, rx) = mpsc::channel();
    w.tx.send(Command::Publish { top_paths, reply })
        .map_err(|_| anyhow::anyhow!("clipboard worker stopped"))?;
    unsafe { PostMessageW(w.hwnd, WM_APP_CMD, 0, 0) };
    rx.recv().context("clipboard worker dropped reply")?
}

pub(super) fn clear_offer(_app: &AppHandle, expected_stamp: Option<u64>) {
    let Ok(w) = worker() else {
        return;
    };
    let (reply, rx) = mpsc::channel();
    if w.tx
        .send(Command::Clear {
            expected_stamp,
            reply,
        })
        .is_ok()
    {
        unsafe { PostMessageW(w.hwnd, WM_APP_CMD, 0, 0) };
        let _ = rx.recv_timeout(Duration::from_millis(500));
    }
}

pub(super) fn shutdown() {
    ACTIVE_VALID.store(false, Ordering::Release);
    WIN_OFFERS.lock().unwrap().clear();
    if let Some(root) = SYNC_ROOT.lock().unwrap().take() {
        let root_wide = wide_null(root.canonical_root.as_os_str());
        unsafe {
            let _ = CfDisconnectSyncRoot(root.connection_key);
            let _ = CfUnregisterSyncRoot(root_wide.as_ptr());
        }
        let _ = fs::remove_dir_all(&root.root_dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::peer_services::payload::{Manifest, ResolvedBatch};
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn cloud_placeholder_metadata_does_not_hydrate_until_read() {
        let root_temp = tempfile::tempdir().unwrap();
        let sync_dir = root_temp.path().join("cf-sync-root");
        let sync_root = init_sync_root_at(sync_dir).unwrap();

        let stage_temp = tempfile::tempdir().unwrap();
        let stage_dir = stage_temp.path().to_path_buf();
        let bundle = stage_dir.join("Folder");
        fs::create_dir_all(bundle.join("EmptyDir")).unwrap();
        fs::write(bundle.join("empty.txt"), b"").unwrap();
        fs::write(bundle.join("sample.txt"), b"virtual cloud bytes").unwrap();
        let large_bytes: Vec<u8> = (0..150_000).map(|i| (i % 251) as u8).collect();
        fs::write(bundle.join("large.bin"), &large_bytes).unwrap();

        let offer_id = Uuid::new_v4();
        let manifest = Manifest::parse(
            &serde_json::to_vec(&serde_json::json!({
                "type": "clipboard",
                "contentType": "application/x-screenswitch-payload-v2",
                "offerId": offer_id,
                "mode": "copy",
                "payloadKind": "files",
                "top": [{ "name": "Folder", "kind": "dir" }],
                "nodes": [
                    { "kind": "dir", "relPath": "Folder" },
                    { "kind": "dir", "relPath": "Folder/EmptyDir" },
                    { "kind": "file", "relPath": "Folder/empty.txt", "size": 0 },
                    { "kind": "file", "relPath": "Folder/sample.txt", "size": 19 },
                    { "kind": "file", "relPath": "Folder/large.bin", "size": 150_000 }
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        let fetches = Arc::new(AtomicUsize::new(0));
        let fetches_clone = Arc::clone(&fetches);
        let stage_root = stage_dir.clone();
        let offer = SharedOffer::for_test(
            manifest,
            Arc::new(move || {
                fetches_clone.fetch_add(1, Ordering::SeqCst);
                Ok(Arc::new(ResolvedBatch {
                    stage_root: stage_root.clone(),
                }))
            }),
        );

        let offer_dir = create_offer_placeholders(&sync_root.canonical_root, &offer).unwrap();
        register_win_offer(offer, offer_dir.clone());

        assert!(offer_dir.join("Folder").join("EmptyDir").is_dir());
        let empty_file = offer_dir.join("Folder").join("empty.txt");
        let placeholder_file = offer_dir.join("Folder").join("sample.txt");
        let large_file = offer_dir.join("Folder").join("large.bin");
        assert_eq!(fs::metadata(&empty_file).unwrap().len(), 0);
        assert_eq!(fs::metadata(&placeholder_file).unwrap().len(), 19);
        assert_eq!(fs::metadata(&large_file).unwrap().len(), 150_000);
        assert_eq!(fetches.load(Ordering::SeqCst), 0);

        let self_err = fs::read(&placeholder_file).unwrap_err();
        assert_eq!(self_err.raw_os_error(), Some(395));
        assert_eq!(fetches.load(Ordering::SeqCst), 0);

        let dest_temp = tempfile::tempdir().unwrap();
        let copy_external = |src: &Path, name: &str| -> Vec<u8> {
            let dst = dest_temp.path().join(name);
            let output = std::process::Command::new("cmd.exe")
                .args([
                    "/C",
                    "copy",
                    "/B",
                    "/Y",
                    src.to_str().unwrap(),
                    dst.to_str().unwrap(),
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "cmd copy failed for {name}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            fs::read(&dst).unwrap()
        };

        assert_eq!(copy_external(&empty_file, "empty.txt"), b"");
        assert_eq!(
            copy_external(&placeholder_file, "sample.txt"),
            b"virtual cloud bytes"
        );
        assert_eq!(copy_external(&large_file, "large.bin"), large_bytes);
        assert_eq!(fetches.load(Ordering::SeqCst), 1);

        let root_wide = wide_null(sync_root.canonical_root.as_os_str());
        unsafe {
            let _ = CfDisconnectSyncRoot(sync_root.connection_key);
            let _ = CfUnregisterSyncRoot(root_wide.as_ptr());
        }
    }
}
