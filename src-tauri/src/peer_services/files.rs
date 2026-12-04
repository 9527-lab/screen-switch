//! Clipboard file contents are never polled or pushed. A paste opens one
//! authenticated stream to the paired computer's *current* clipboard.
use super::{authorized, destination, Channel, CLIPBOARD, DEADLINE, PORT};
use crate::{commands::AppState, lan::PeerBinding};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs, net::SocketAddr, path::Path, time::Duration};
use tauri::WebviewWindow;
use tauri_plugin_dialog::DialogExt;
use tempfile::{NamedTempFile, TempPath};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    task::spawn_blocking,
    time::timeout,
};

pub(super) const SERVICE: u8 = 3;
const CHUNK: usize = 32 * 1024;
const MAX_FILES: usize = 32;
const MAX_BYTES: u64 = 20 * 1024 * 1024 * 1024;
const IDLE: Duration = Duration::from_secs(30);
const OK: u8 = 1;
const DENIED: u8 = 2;
const NO_FILES: u8 = 3;

#[derive(Debug, Serialize, Deserialize)]
struct Entry {
    name: String,
    size: u64,
}

fn safe_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            (suffix.len() == 1 && suffix.as_bytes()[0].is_ascii_digit())
                || matches!(suffix, "¹" | "²" | "³")
        })
    });
    !name.is_empty()
        && name.len() <= 255
        && !name.ends_with(['.', ' '])
        && !reserved
        && !name
            .chars()
            .any(|c| c.is_control() || "/\\:<>\"|?*".contains(c))
}

fn validate(entries: &[Entry]) -> Result<()> {
    ensure!(
        (1..=MAX_FILES).contains(&entries.len()),
        "一次最多粘贴 32 个文件 / Up to 32 files per paste"
    );
    let mut names = HashSet::new();
    let mut total = 0_u64;
    for entry in entries {
        ensure!(
            safe_name(&entry.name) && names.insert(entry.name.to_lowercase()),
            "文件名不兼容或重复 / Incompatible or duplicate filename"
        );
        total = total
            .checked_add(entry.size)
            .filter(|size| *size <= MAX_BYTES)
            .context("文件总大小超过 20 GiB / Files exceed the 20 GiB limit")?;
    }
    Ok(())
}

fn open_clipboard_files() -> Result<Vec<(Entry, fs::File)>> {
    let paths = match arboard::Clipboard::new()?.get().file_list() {
        Ok(paths) => paths,
        Err(arboard::Error::ContentNotAvailable) => return Ok(vec![]),
        Err(error) => return Err(error.into()),
    };
    ensure!(paths.len() <= MAX_FILES, "too many files");
    paths
        .into_iter()
        .map(|path| {
            ensure!(
                path.is_absolute() && path.symlink_metadata()?.is_file(),
                "not a regular file"
            );
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .context("invalid filename")?;
            let mut options = fs::OpenOptions::new();
            options.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
                options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
            }
            let file = options.open(&path)?;
            let meta = file.metadata()?;
            ensure!(meta.is_file(), "not a regular file");
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                ensure!(
                    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
                    "not a regular file"
                );
            }
            Ok((
                Entry {
                    name: name.into(),
                    size: meta.len(),
                },
                file,
            ))
        })
        .collect()
}

async fn authorized_for_files(state: &AppState, binding: &PeerBinding, sending: bool) -> bool {
    let store = state.store.lock().await;
    (!sending || store.value.clipboard_files)
        && authorized(&state.lan, &store.value, binding, CLIPBOARD)
}

pub(super) async fn serve(
    state: &AppState,
    binding: &PeerBinding,
    channel: &mut Channel,
) -> Result<()> {
    let _slot = state
        .clipboard
        .sending_files
        .try_lock()
        .context("another file paste is active")?;
    if !authorized_for_files(state, binding, true).await {
        return timeout(IDLE, channel.write(&[DENIED])).await?;
    }
    let files = match timeout(IDLE, spawn_blocking(open_clipboard_files)).await?? {
        Ok(files) if !files.is_empty() => files,
        _ => return timeout(IDLE, channel.write(&[NO_FILES])).await?,
    };
    transmit(channel, files, || {
        authorized_for_files(state, binding, true)
    })
    .await
}

async fn transmit<F: std::future::Future<Output = bool>>(
    channel: &mut Channel,
    files: Vec<(Entry, fs::File)>,
    allowed: impl Fn() -> F,
) -> Result<()> {
    let (entries, files): (Vec<_>, Vec<_>) = files.into_iter().unzip();
    validate(&entries)?;
    let mut header = vec![OK];
    serde_json::to_writer(&mut header, &entries)?;
    ensure!(allowed().await, "clipboard sharing was disabled");
    timeout(IDLE, channel.write(&header)).await??;
    let mut buffer = vec![0; CHUNK];
    for (entry, file) in entries.into_iter().zip(files) {
        let mut file = tokio::fs::File::from_std(file);
        let mut remaining = entry.size;
        while remaining > 0 {
            let count = remaining.min(CHUNK as u64) as usize;
            timeout(IDLE, file.read_exact(&mut buffer[..count])).await??;
            ensure!(allowed().await, "clipboard sharing was disabled");
            timeout(IDLE, channel.write(&buffer[..count])).await??;
            remaining -= count as u64;
        }
        ensure!(
            file.metadata().await?.len() == entry.size,
            "file changed during paste"
        );
    }
    ensure!(allowed().await, "clipboard sharing was disabled");
    timeout(IDLE, channel.write(&[OK])).await?
}

pub(crate) async fn paste(state: &AppState, window: WebviewWindow) -> Result<Option<usize>> {
    let _slot = state
        .clipboard
        .pasting_files
        .try_lock()
        .context("已有文件正在粘贴 / A file paste is in progress")?;
    let (binding, address) = destination(state, CLIPBOARD)
        .await
        .context("对端离线或剪贴板共享已关闭 / Peer offline or clipboard sharing disabled")?;
    let (selected, folder) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .file()
        .set_parent(&window)
        .pick_folder(move |path| {
            let _ = selected.send(path);
        });
    let Some(folder) = folder.await? else {
        return Ok(None);
    };
    let folder = folder.into_path()?;
    let mut channel = timeout(DEADLINE, async {
        let stream = TcpStream::connect(SocketAddr::new(address.ip(), PORT)).await?;
        let mut channel = Channel::open(stream, &state.lan, &binding, true).await?;
        ensure!(
            authorized_for_files(state, &binding, false).await,
            "clipboard sharing was disabled"
        );
        channel.write(&[SERVICE]).await?;
        Ok::<_, anyhow::Error>(channel)
    })
    .await??;
    receive(&mut channel, &folder, || {
        authorized_for_files(state, &binding, false)
    })
    .await
    .map(Some)
}

async fn receive<F: std::future::Future<Output = bool>>(
    channel: &mut Channel,
    folder: &Path,
    allowed: impl Fn() -> F,
) -> Result<usize> {
    let header = timeout(IDLE, channel.read(CHUNK)).await?
        .context("无法读取对端文件，请确认两端均已更新 / Cannot read peer files; make sure both apps are up to date")?;
    let manifest = match header.split_first() {
        Some((&OK, manifest)) => manifest,
        Some((&DENIED, [])) => anyhow::bail!("请在发送端开启‘允许对端粘贴文件’ / Enable ‘Allow peer to paste files’ on the sending computer"),
        _ => anyhow::bail!("对端剪贴板没有可粘贴的普通文件 / No regular files available on the peer clipboard"),
    };
    let entries: Vec<Entry> = serde_json::from_slice(manifest)?;
    validate(&entries)?;
    let mut staged: Vec<(TempPath, std::path::PathBuf)> = Vec::new();
    for entry in entries {
        let target = folder.join(&entry.name);
        match tokio::fs::symlink_metadata(&target).await {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
            Ok(_) => anyhow::bail!("同名文件已存在，不会覆盖 / A file with that name already exists; nothing was overwritten"),
        }
        let (file, path) = NamedTempFile::with_prefix_in(".screenswitch-", folder)?.into_parts();
        let mut file = tokio::fs::File::from_std(file);
        let mut remaining = entry.size;
        while remaining > 0 {
            let count = remaining.min(CHUNK as u64) as usize;
            let buffer = timeout(IDLE, channel.read(count)).await??;
            ensure!(buffer.len() == count, "invalid file chunk length");
            ensure!(allowed().await, "clipboard sharing was disabled");
            timeout(IDLE, file.write_all(&buffer)).await??;
            remaining -= count as u64;
        }
        file.flush().await?;
        drop(file);
        staged.push((path, target));
    }
    ensure!(
        timeout(IDLE, channel.read(1)).await?? == [OK] && allowed().await,
        "file transfer did not complete"
    );
    spawn_blocking(move || {
        let count = staged.len();
        for (path, target) in staged {
            path.persist_noclobber(target)
                .context("Could not save the pasted file (existing files are never overwritten)")?;
        }
        Ok(count)
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_safe_leaf_names_and_bounded_manifests() {
        for name in [
            "",
            ".",
            "..",
            "../file",
            "a\\b",
            "a:/b",
            "a:hidden",
            "NUL.txt",
            "LPT¹.txt",
            "file.",
            "file ",
        ] {
            assert!(!safe_name(name), "{name}");
        }
        assert!(safe_name("文档 1.pdf"));
        assert!(validate(&[Entry {
            name: "large".into(),
            size: MAX_BYTES + 1
        }])
        .is_err());
        assert!(validate(&[
            Entry {
                name: "a".into(),
                size: 0
            },
            Entry {
                name: "A".into(),
                size: 0
            }
        ])
        .is_err());
    }

    #[tokio::test]
    async fn aborted_transfer_never_publishes_partial_files() {
        let dest = tempfile::tempdir().unwrap();
        let (mut sender, mut receiver) = super::super::tests::connected_channels().await;
        let mut header = vec![OK];
        serde_json::to_writer(
            &mut header,
            &[Entry {
                name: "partial".into(),
                size: CHUNK as u64 + 1,
            }],
        )
        .unwrap();
        sender.write(&header).await.unwrap();
        sender.write(&vec![0; CHUNK]).await.unwrap();
        drop(sender);
        assert!(receive(&mut receiver, dest.path(), || async { true })
            .await
            .is_err());
        assert_eq!(fs::read_dir(dest.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn streams_multiple_chunks_and_does_not_overwrite_existing_files() {
        let source = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let bytes: Vec<_> = (0..CHUNK * 3 + 21).map(|i| (i % 251) as u8).collect();
        fs::write(source.path().join("sample.dat"), &bytes).unwrap();
        fs::write(source.path().join("empty"), []).unwrap();
        for already_exists in [false, true] {
            let (mut a, mut b) = super::super::tests::connected_channels().await;
            let files = [("sample.dat", bytes.len() as u64), ("empty", 0)]
                .into_iter()
                .map(|(name, size)| {
                    (
                        Entry {
                            name: name.into(),
                            size,
                        },
                        fs::File::open(source.path().join(name)).unwrap(),
                    )
                })
                .collect();
            let (sent, received) = tokio::join!(
                async move { transmit(&mut a, files, || async { true }).await },
                async { receive(&mut b, dest.path(), || async { true }).await }
            );
            sent.unwrap();
            if already_exists {
                assert!(received.is_err());
            } else {
                assert_eq!(received.unwrap(), 2);
            }
            assert_eq!(fs::read(dest.path().join("sample.dat")).unwrap(), bytes);
            assert!(fs::read(dest.path().join("empty")).unwrap().is_empty());
            assert_eq!(fs::read_dir(dest.path()).unwrap().count(), 2);
        }
    }
}
