# ScreenSwitch

[简体中文](README.md) · English

**One monitor. Two computers. One keyboard and mouse. No extra KVM.**

Code on your Mac and test or play on Windows? Connect both computers to the same monitor and press **Ctrl + Shift + →** to change its input. With input sharing on, keep using the keyboard and mouse already under your hands to control the computer on screen.

[Downloads](https://github.com/9527-lab/deskflow/releases) · [Get started](#get-started) · [Build from source](#build-from-source)

<p align="center">
  <img src="docs/media/switch.gif" width="640" alt="Switching from the MacBook on the left (DP 1) to the Windows PC on the right (HDMI 1); the destination is confirmed without swapping device positions">
  <br><em>The computer that initiated pairing stays on the left in both the outgoing and incoming animations.</em>
</p>

## Why ScreenSwitch?

| What you want | How ScreenSwitch does it |
| --- | --- |
| **Stop reaching for the monitor buttons** | Switch the monitor's actual input via DDC/CI using a shortcut, the menu bar / tray, or a device icon. No remote desktop streaming. |
| **Skip IP addresses and pairing codes** | Find devices on the same LAN, select one, and let the other person accept. |
| **Keep using the same keyboard and mouse** | The computer on screen uses its own input normally. Built-in Deskflow forwards input from the other computer. |
| **Copy without starting a big file transfer** | Paste text across computers. For files, copying shares the list; pasting downloads the contents. |

## Install

Check [GitHub Releases](https://github.com/9527-lab/deskflow/releases) for a universal macOS app archive or a Windows x64 installer. If a build for your platform or with the features below isn't available, [build from source](#build-from-source). Run the same version on both computers.

## Requirements

- Two computers on the same trusted local network, both running the same version of ScreenSwitch. The app requires a paired peer to switch; a single installation does not track the active computer or show switch animations.
- macOS 14 or later (Apple Silicon or Intel) or Windows x64.
- A monitor that accepts DDC/CI input switching over the connected ports. Enable DDC/CI in the monitor menu if available. Monitor, adapter, and dock support varies.

## Get started

1. Launch ScreenSwitch on both computers and open it from the macOS menu bar or Windows system tray. On each, open **Switch → LAN devices** and leave the panel open for automatic discovery.
2. Select a device and have the other person accept the request. No pairing code is required. Accept requests only from devices you recognize. The paired device remains visible after discovery ends; the status line shows whether it has responded recently.
3. On each computer, scan for the shared monitor and save **only the port that computer is physically connected to** (for example, DP 1 on the Mac and HDMI 1 on Windows). Choose **Custom…** to enter a decimal (`17`) or hexadecimal (`0x11`) input code and an optional display label. Use automatic DDC/CI protocol detection unless the monitor requires a different protocol.
4. Click either device in the LAN panel, use the tray menu, or press **⌃⇧→** on macOS / **Ctrl+Shift+→** on Windows to toggle. Change the shortcut in **Settings → Shortcut**.

The departure animation plays on the outgoing computer and the arrival animation on the incoming one. Neither can be seen while the monitor is blank between inputs. **Last switch target** is the last requested target written successfully through DDC/CI, not a verified reading of the monitor. ScreenSwitch does not detect input changes made with the monitor's own controls.

<img src="docs/media/lan-discovery.webp" width="552" alt="LAN discovery: radar rings around the local MacBook on the left and the discovered Windows PC on the right">

<details>
<summary>See the full switching screen after pairing</summary>

<img src="docs/media/lan-overview.webp" width="760" alt="ScreenSwitch after pairing: DP 1 selected as the local input, with a green link and online indicator for the bound Windows PC">

</details>

## Device sharing

<img src="docs/media/sharing.webp" width="552" alt="Device sharing settings: keyboard and mouse sharing on, clipboard sharing on, diagnostics off">

*Screenshots and animation show the ScreenSwitch UI using sample devices and the Chinese interface.*

- **Keyboard and mouse:** After a video switch, the off-screen computer forwards its input through the bundled Deskflow engine. The on-screen computer's own keyboard and mouse continue to work locally. If forwarding fails, the video switch is kept; use the on-screen computer's own input. To request input back from the physical keyboard, press **Ctrl+Alt/Option+Shift+F12**.
- **macOS scroll utilities:** Scroll events sent to another computer through Deskflow are not guaranteed to follow settings in Mac utilities such as Mos or Scroll Reverser. Scroll events received from a remote computer are synthetic and may also be handled differently. If a utility interferes with scrolling, turn off keyboard and mouse sharing; clipboard sharing can stay on.
- **Clipboard:** Shares text and regular files. Copy files in Finder or Explorer, then press **⌘V** or **Ctrl+V** in the destination folder on the other computer. Copying shares only file names, sizes, and transfer IDs; file data is downloaded over the encrypted paired connection only on paste. Finder or Explorer handles the actual paste. If prompted after download, press Paste again. Menu-based paste does not start a transfer; folders are not supported. The limit is **32 regular files and 20 GiB per paste**.

Keyboard/mouse and clipboard sharing are independent, enabled by default, and synchronized between paired computers. Change them under **Settings → Device sharing**. Diagnostics are off by default and must be enabled independently on both computers before fetching peer logs.

## Permissions and troubleshooting

- Open **Permissions & Security** in the sidebar, or **Settings → Permissions & Security → View permissions**. The sidebar only lists items that still need attention.
- **macOS:** Allow Local Network access when prompted (macOS 15+). Use the per-permission guide to grant the bundled **Deskflow.app** Accessibility access for input sharing. To receive file pastes, grant **ScreenSwitch.app** Accessibility and Input Monitoring. Once the dragged app actually has permission, the floating guide closes and ScreenSwitch comes back into focus if System Settings is still in front and the permissions window is open. If macOS asks you to quit and reopen, follow its prompt; ScreenSwitch resumes on the permissions page.
- **Windows:** Click **Allow Private network access** and approve the administrator prompt. ScreenSwitch adds rules only for the relevant executables and ports, limited to the local subnet on Private networks. The app's discovery and sharing entries may need separate confirmation.
- **If the peer isn't found:** Keep both LAN panels open, confirm both computers are on the same IPv4 LAN, and check permissions. ScreenSwitch uses UDP/TCP `48219` for discovery and switch coordination, TCP `48220` for Deskflow, and TCP `48221` for encrypted clipboard and diagnostics. Do not expose these ports on the Internet or disable your firewall.
- **If the picture changes but input does not:** Confirm the two apps are the same version, close any other running Deskflow instance, and check permissions on both computers. Under **Settings → Device sharing**, enable diagnostics on both computers to fetch peer logs. Match entries by `transition` ID; `ddc_write_returned_ok` means the write returned successfully, not that the monitor confirmed the input. Diagnostics logs don't record keystrokes or clipboard contents.
- **Upgrading from an older executable name:** If login autostart was enabled, re-enable it so it points to the new executable. Windows may also need private-network permission for the new path. Saved settings and the pairing identity are unchanged.

## Build from source

Install [Rust](https://rustup.rs/) stable, [Node.js](https://nodejs.org/) 22.13 or later, and [pnpm](https://pnpm.io/) 11.8 or later (the repository pins the package manager). Run `pnpm install --frozen-lockfile` in the project root.

### macOS

Install Xcode with Swift 6.2 or later, CMake, Ninja, and Qt **6.8.3** for macOS. Put the Qt SDK's `bin` directory on `PATH` so `qmake -query QT_VERSION` returns `6.8.3`.

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
pnpm prepare:engine:universal  # Deskflow and DDC helpers for both architectures
pnpm pack:mac:universal
```

Output: `src-tauri/target/universal-apple-darwin/release/bundle/macos/ScreenSwitch.app`. Re-run the preparation step if engine sources, patches, dependencies, or architectures change. For an Apple Silicon-only build, use `pnpm prepare:engine -- --arch arm64` followed by `pnpm pack:mac --target aarch64-apple-darwin`. Use `x64` and `x86_64-apple-darwin` respectively for Intel-only builds.

For repeat local builds, set `APPLE_SIGNING_IDENTITY` outside the repository or configure `git config --local screenswitch.macos-signing-identity <certificate-fingerprint>`. Reuse the same signing identity for stable upgrades; ad-hoc signatures may require reauthorizing permissions after each rebuild. Replace the app at the same installed path rather than alternating between copies. For public macOS builds use a Developer ID Application certificate, set `APPLE_SIGNING_IDENTITY`, `APPLE_TEAM_ID`, `APPLE_ID`, and `APPLE_PASSWORD` outside the repository, and run `pnpm pack:mac:release` to sign and notarize.

### Windows x64

Open an x64 Visual Studio Developer PowerShell with MSVC, CMake, Ninja, and Strawberry Perl. Install the Qt **6.8.3 MSVC 2022 x64** SDK and set `SCREENSWITCH_QT_WIN` to the SDK directory.

```powershell
rustup target add x86_64-pc-windows-msvc
pnpm pack:win
```

Output: `src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/*-setup.exe`. The installer includes the native engine and frontend; no development server is needed.

### Development and release

- `pnpm tauri dev` runs the desktop app for local development after the native resources are prepared. `pnpm typecheck`, `pnpm test:input`, and `cargo test --manifest-path src-tauri/Cargo.toml --locked` run the checks.
- Keep installers, build output, signing keys, and local configuration out of Git. Distribute the macOS app archive or Windows NSIS installer with checksums, licenses, and the matching `*-deskflow-sources.tar.gz`. See [bundled source notices](src-tauri/resources/SOURCES.txt). If using GitHub Actions, configure signing and notarization before publishing a macOS release.
- `src/` contains the React/TypeScript interface, `src-tauri/` the Rust backend and engine patches, and `native/` and `scripts/` the platform helpers and build tooling.

## Acknowledgments

- [deskflow-ddc](https://github.com/Fantasy1316/deskflow-ddc) — reference for DDC/CI input switching.
- [Deskflow](https://github.com/deskflow/deskflow) — the bundled keyboard and mouse engine, built from a pinned upstream revision with ScreenSwitch patches.
- [m1ddc](https://github.com/waydabber/m1ddc) — Apple Silicon DDC/CI helper.
- [MonitorControl](https://github.com/MonitorControl/MonitorControl) — reference for the [Intel macOS DDC bridge](src-tauri/resources/vendor/intel-ddc/README.md).
- [PermissionFlow](https://github.com/jaywcjlove/PermissionFlow) — native macOS authorization guide.
- [Mos](https://github.com/Caldis/Mos) and [Scroll Reverser](https://github.com/pilotmoon/Scroll-Reverser) — references for macOS scroll compatibility.
- [Tauri](https://github.com/tauri-apps/tauri), [React](https://github.com/facebook/react), and [Vite](https://github.com/vitejs/vite) — application shell, UI, and frontend tooling.

ScreenSwitch is [MIT-licensed](LICENSE). Bundled components retain their own licenses; see the license notices and corresponding sources distributed with each build.
