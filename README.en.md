<p align="center">
  <img src="src-tauri/icons/icon.png" width="112" alt="ScreenSwitch">
</p>

<h1 align="center">ScreenSwitch</h1>

<p align="center"><strong>One monitor, two computers. Switch between them with a shortcut and share your keyboard, mouse, and clipboard.</strong></p>

<p align="center"><a href="README.md">简体中文</a> · English</p>

Code on your Mac and test or play on Windows? Connect both computers to the same monitor and press **Ctrl + Shift + →** to change its input. With input sharing on, keep using the keyboard and mouse already under your hands to control the computer on screen.

[Downloads](https://github.com/9527-lab/screen-switch/releases) · [Get started](#get-started) · [Build from source](#build-from-source) · [Changelog](CHANGELOG.md)

<img src="assets/readme/en/switch.gif" width="100%" alt="Switching demo: the highlight moves from the MacBook on the left to the Windows PC on the right">

## Why ScreenSwitch?

- **Switch with a keystroke** or click a device instead of reaching for the monitor buttons.
- **Find nearby computers automatically.** Pick a device and accept on the other end. No IP address or pairing code to enter.
- **Keep your keyboard and mouse.** They follow the computer on screen.
- **Paste text and files across computers.** Large file transfers start only when you paste.

## Quick switching from the menu bar

Switch computers without opening the main window. Open ScreenSwitch from the menu bar to see each computer and its video input, then pick the one you want on screen. Use the toggle at the top to pause the switching shortcut, or the gear at the bottom to open Settings.

<img src="assets/readme/en/macos-tray.webp" width="100%" alt="ScreenSwitch macOS menu bar panel with two video inputs, a shortcut toggle, Settings, and Quit">

## Install

Check [GitHub Releases](https://github.com/9527-lab/screen-switch/releases) for a universal macOS app archive or a Windows x64 installer. If a suitable download isn’t available, [build from source](#build-from-source).

On macOS, unzip the download and move `ScreenSwitch.app` to Applications. If macOS blocks the first launch because the app is not notarized, confirm that you downloaded it from the official repository above, then go to **System Settings → Privacy & Security** and choose **Open Anyway**. You do not need to disable system security checks.

## Requirements

- Connect two computers to the same monitor and run the same ScreenSwitch version on a trusted LAN.
- Supports macOS 14 and later (Apple Silicon or Intel) and Windows x64.
- **Your monitor must support DDC/CI input switching.** ScreenSwitch changes the monitor input through DDC/CI, a VESA display-control standard supported by most mid-range and higher monitors with DP/HDMI inputs.

### Check DDC/CI support

1. **Check the on-screen menu:** open the monitor OSD and look for `DDC/CI` under Setup, System, or Others. If you see it, the monitor supports it — set it to On/Enabled.
2. **Check the manual or product page:** search for `DDC/CI` in the manual, the box, or the official specs.
3. **Look up your model online:** search [DisplaySpecifications](https://www.displayspecifications.com/) for your monitor model; the Features section usually lists DDC/CI support.

## Get started

1. Open **Switch → LAN devices** in ScreenSwitch on both computers.
2. Select the discovered computer and accept pairing on the other end.
3. Select the same monitor on both computers and save **the port each computer is plugged into**. For example, DP 1 on the Mac and HDMI 1 on Windows. Use **Custom…** to add your own input and name.
4. Press **Ctrl + Shift + →** or click a device to switch. The on-screen animation highlights the destination.

<img src="assets/readme/en/lan-discovery.gif" width="100%" alt="LAN discovery animation: radar rings pulse around the MacBook before the Windows PC appears">

After pairing, both computers are visible at a glance.

<img src="assets/readme/en/lan-overview.webp" width="100%" alt="ScreenSwitch after pairing: DP 1 selected as the local input, with a green link and online indicator for the bound Windows PC">

## Device sharing

<img src="assets/readme/en/sharing.webp" width="100%" alt="Device sharing settings: keyboard and mouse sharing, reverse mouse wheel on macOS and clipboard sharing enabled, with file transfer guidance and diagnostics off">

- **Keyboard and mouse:** Keep using the same keyboard and mouse after switching computers.
- **Clipboard:** Copy text, web/chat images, or files on one computer and press **⌘V** or **Ctrl+V** on the other to paste into chat boxes, documents, or folders. Large files transfer on demand when pasted, with progress shown on the receiving computer.
- Toggle either feature under **Settings → Device sharing**. Changes sync to the paired computer.
- **Mac mouse wheel:** Reversal is on by default and can be changed under **Settings → Device sharing** when keyboard and mouse sharing is enabled. It reverses shared wheel input in both directions between Mac and Windows, staying compatible with macOS Natural Scrolling and Scroll Reverser.

## Software updates

Open **About → Software Update** in the sidebar to see your current version, check for updates, and choose when to install them.

<img src="assets/readme/en/about.webp" width="100%" alt="ScreenSwitch About page with software update details">

## Permissions

Open **Permissions & Security** in the sidebar and follow the prompts. On macOS, the guide closes once permission takes effect and takes you back to the permissions page if the system asks you to reopen the app.

If the macOS firewall is on, open **Permissions & Security** to allow incoming connections for ScreenSwitch and bundled Deskflow. No firewall authorization is needed when it is off. If macOS is set to block all incoming connections, check that setting first.

On Windows, before switching displays, select **Authorize** under **Permissions & Security → Deskflow firewall**. The bundled Deskflow briefly listens so Windows can show **Allow access**, without switching displays or starting an input-sharing session. Windows decides whether to show the prompt and may not show it again after dismissal. If access is not confirmed, choose **Open Windows Firewall settings** and use “Allow an app through Windows Firewall” to allow the bundled Deskflow for the network type you are using. If it is not listed, browse to `%APPDATA%\com.screenswitch.desktop\input-engine\runtime-windows\runtime\deskflow-core.exe`. You do not need to change your network type, and normal upgrades keep the authorized executable path.

## Build from source

Install [Rust](https://rustup.rs/) stable, [Node.js](https://nodejs.org/) 22.13 or later, and [pnpm](https://pnpm.io/) 11.8 or later (the repository pins the package manager). Run `pnpm install --frozen-lockfile` in the project root.

On macOS and Windows, engine preparation downloads and verifies a pinned Deskflow source revision, applies [`scripts/patch-engine.mjs`](scripts/patch-engine.mjs) to a build copy, and compiles the engine bundled with ScreenSwitch. There is no need to install Deskflow, apply patches manually, or modify any other apps.

### macOS

Install Xcode with Swift 6.2 or later, CMake, Ninja, and Qt **6.8.3** for macOS. Put the Qt SDK's `bin` directory on `PATH` so `qmake -query QT_VERSION` returns `6.8.3`.

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
pnpm prepare:engine:universal  # Deskflow and DDC helpers for both architectures
pnpm pack:mac:universal
```

Output: `src-tauri/target/universal-apple-darwin/release/bundle/macos/ScreenSwitch.app`. Run `pnpm prepare:engine:universal` on a fresh checkout and after pulling changes to engine sources, patches, dependencies, or architectures. `pnpm pack:mac:universal` alone does not rebuild the engine. For an Apple Silicon-only build, use `pnpm prepare:engine -- --arch arm64` followed by `pnpm pack:mac --target aarch64-apple-darwin`. Use `x64` and `x86_64-apple-darwin` respectively for Intel-only builds.

macOS packaging requires a stable code-signing identity: set `APPLE_SIGNING_IDENTITY` outside the repository or configure `git config --local screenswitch.macos-signing-identity <certificate-fingerprint>` with an existing Keychain certificate. The script signs both ScreenSwitch and bundled Deskflow with that identity and stops if no stable identity is available. Always replace the app at the same installed path; in-app updates then keep Accessibility, Input Monitoring, and firewall grants across ordinary upgrades. The first migration from an older ad-hoc build may still require one final reauthorization. Without Apple notarization, the first download from the internet may also require manual approval; this does not affect the app's independent verification of GitHub Releases update signatures.

### Windows x64

Open an x64 Visual Studio Developer PowerShell with MSVC, CMake, Ninja, and Strawberry Perl. Install the Qt **6.8.3 MSVC 2022 x64** SDK and set `SCREENSWITCH_QT_WIN` to the SDK directory.

```powershell
rustup target add x86_64-pc-windows-msvc
pnpm pack:win
```

`pnpm pack:win` already prepares the engine, so no separate command is needed.

Output: `src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/*-setup.exe`. The installer includes the native engine and frontend; no development server is needed.

### Development

- `pnpm tauri dev` runs the desktop app for local development after the native resources are prepared. `pnpm typecheck`, `pnpm test:input`, and `cargo test --manifest-path src-tauri/Cargo.toml --locked` run the checks.
- Keep installers, build output, signing keys, and local configuration out of Git. See the [bundled source notices](src-tauri/resources/SOURCES.txt) for bundled dependencies and their corresponding sources.
- `src/` contains the React/TypeScript interface, `src-tauri/` the Rust backend and engine patches, and `native/` and `scripts/` the platform helpers and build tooling.

## Acknowledgments

- [deskflow-ddc](https://github.com/Fantasy1316/deskflow-ddc) — reference for DDC/CI input switching.
- [Deskflow](https://github.com/deskflow/deskflow) — the bundled keyboard and mouse engine, built from a pinned upstream revision with ScreenSwitch patches.
- [m1ddc](https://github.com/waydabber/m1ddc) — Apple Silicon DDC/CI helper.
- [MonitorControl](https://github.com/MonitorControl/MonitorControl) — reference for the [Intel macOS DDC bridge](src-tauri/resources/vendor/intel-ddc/README.md).
- [PermissionFlow](https://github.com/jaywcjlove/PermissionFlow) — native macOS authorization guide.
- [Mos](https://github.com/Caldis/Mos) and [Scroll Reverser](https://github.com/pilotmoon/Scroll-Reverser) — references for macOS scrolling behavior.
- [Tauri](https://github.com/tauri-apps/tauri), [React](https://github.com/facebook/react), and [Vite](https://github.com/vitejs/vite) — application shell, UI, and frontend tooling.

ScreenSwitch is [MIT-licensed](LICENSE). Bundled components retain their own licenses; see the license notices and corresponding sources distributed with each build.
