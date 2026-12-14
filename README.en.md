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

Switch computers without opening the main window. Open ScreenSwitch from the menu bar to see each computer and its video input, then pick the one you want on screen. The toggle at the top controls the switching shortcut on this computer only and keeps its state across restarts. Use the gear at the bottom to open Settings.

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

## Startup and wake

- **The display follows your input on wake:** After pairing and setting up both inputs, move the mouse or press a key within 30 seconds of ScreenSwitch starting or the system waking. The computer that receives local keyboard or mouse activity tries to switch the monitor to its own input once. If you move a Bluetooth device or USB switch to the other computer, what matters is which system receives the input, not its previous sharing role. On macOS, grant ScreenSwitch **Input Monitoring** under **Permissions & Security**.
- **No following during normal use:** This sync ends the existing keyboard and mouse sharing session. After that, switch using the shortcut or by selecting a device. Ordinary activity and input forwarded by Deskflow do not cause a switch. The shortcut uses the saved switch record, not the input reported by the monitor.
- **Switching to a sleeping device:** If the paired computer is online and its OS reports that display output is asleep, ScreenSwitch shows “Waking display…” before switching. When switching to a deeply sleeping or offline computer whose **Settings → Wake-on-LAN** toggle is on (enabled by default on both Windows and macOS and cached on the peer), ScreenSwitch shows “Waking computer via Wake-on-LAN…”, sends Magic Packets, and switches once signed readiness is verified; otherwise ScreenSwitch shows “Connecting to computer…” briefly and reports that the offline peer cannot be switched. Remote wake requires Wake-on-LAN support on the motherboard and network adapter, and “Wake for network access” enabled on macOS.

## Device sharing

<img src="assets/readme/en/sharing.webp" width="100%" alt="Device sharing settings: keyboard and mouse sharing, reverse mouse wheel on macOS and clipboard sharing enabled, with file transfer guidance and diagnostics off">

- **Keyboard and mouse:** Keep using the same keyboard and mouse after switching computers.
- **Clipboard:** Copy or cut text, web or screenshot images, local files, or folders on one computer and paste on the other via Right-Click → Paste or **⌘V** / **Ctrl+V**. Web and screenshot images paste into both chat boxes and folders; images, files, and folders transfer on demand only when pasted, and cut sources are deleted after the peer completes pasting. When macOS shares clipboard contents and receives peer confirmation, the menu bar icon plays a brief green-checkmark animation.
- Toggle either feature under **Settings → Device sharing**. Changes sync to the paired computer.
- **Mac mouse wheel:** Reversal is on by default and can be changed under **Settings → Device sharing** when keyboard and mouse sharing is enabled. It reverses mouse wheel direction in both directions between Mac and Windows while leaving trackpad scrolling unaffected.
- **Mac key mapping for Windows:** Key mapping is on by default on macOS and can be changed under **Settings → Device sharing** when keyboard and mouse sharing is enabled. When a Mac sends input to a Windows computer, it maps `Command (⌘)` → `Ctrl`, `Control (⌃)` → `Win`, and `Option (⌥)` → `Alt` by default, with customizable targets in the mapping table for each modifier and `Delete (⌫)` (`Backspace` / `Delete`). Local typing on the Mac is unchanged.

## Software updates

Opening the ScreenSwitch window automatically checks for updates and shows a red dot on **About** in the sidebar when a new version is available; open **About → Software Update** to view details and install it.

<img src="assets/readme/en/about.webp" width="100%" alt="ScreenSwitch About page with software update details">

## Permissions

Open **Permissions & Security** in the sidebar and follow the prompts. On macOS, the guide prompts for ScreenSwitch Accessibility, bundled Deskflow Accessibility, and ScreenSwitch **Input Monitoring**, and also checks **Wake for network access** in Battery/Energy settings when Wake-on-LAN is enabled; the guide closes automatically once permissions take effect and returns to the permissions page if the system asks you to reopen the app.

If the macOS firewall is on, open **Permissions & Security** to allow incoming connections for ScreenSwitch and bundled Deskflow. No firewall authorization is needed when it is off. If macOS is set to block all incoming connections, check that setting first.

On Windows, authorize two items under **Permissions & Security** before switching displays:

- **Deskflow firewall:** Select **Authorize** so bundled Deskflow briefly listens for the **Allow access** prompt (if Windows suppresses the prompt, open Windows Firewall settings and allow `%APPDATA%\com.screenswitch.desktop\input-engine\runtime-windows\runtime\deskflow-core.exe`).
- **Sign-in & elevated input service:** Select **Authorize** to install the protected Windows service (`ScreenSwitchInputService`), which launches bundled Deskflow with a UIAccess token so remote keyboard and mouse sharing works on the Windows lock/sign-in screen, UAC prompts, and elevated windows. After the initial one-time authorization, subsequent signed updates verify and upgrade the service automatically without prompting again.

## Build from source

You need Rust stable, Node.js 22.13+, pnpm 11.8+ (`corepack enable` is recommended), and the platform toolchain (macOS: Xcode with Swift 6.2+, CMake, Ninja, Qt 6.8.3; Windows: Visual Studio 2022 C++, CMake, Ninja, Strawberry Perl, Qt 6.8.3 MSVC 2022 x64). See the [development guide](docs/DEVELOPMENT.md) (Simplified Chinese) for full setup, code signing, and troubleshooting.

```sh
pnpm install --frozen-lockfile

# macOS (universal)
pnpm prepare:engine:universal   # first build, or after engine-related changes
pnpm pack:mac:universal         # output: src-tauri/target/universal-apple-darwin/release/bundle/macos/ScreenSwitch.app

# Windows x64 (in an x64 Visual Studio Developer PowerShell)
pnpm prepare:engine
pnpm pack:win                   # output: src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/*-setup.exe
```

Engine preparation downloads and verifies a pinned Deskflow revision, applies [`scripts/engine/patch.mjs`](scripts/engine/patch.mjs), and compiles the engine bundled with the app. There is no need to install Deskflow separately.

- Architecture: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- Releasing: [docs/RELEASING.md](docs/RELEASING.md)
- Contributor rules (for people and AI agents): [AGENTS.md](AGENTS.md)

## Acknowledgments

- [deskflow-ddc](https://github.com/Fantasy1316/deskflow-ddc) — reference for DDC/CI input switching.
- [Deskflow](https://github.com/deskflow/deskflow) — the bundled keyboard and mouse engine, built from a pinned upstream revision with ScreenSwitch patches.
- [m1ddc](https://github.com/waydabber/m1ddc) — Apple Silicon DDC/CI helper.
- [MonitorControl](https://github.com/MonitorControl/MonitorControl) — reference for the [Intel macOS DDC bridge](src-tauri/resources/vendor/intel-ddc/README.md).
- [PermissionFlow](https://github.com/jaywcjlove/PermissionFlow) — native macOS authorization guide.
- [Mos](https://github.com/Caldis/Mos) and [Scroll Reverser](https://github.com/pilotmoon/Scroll-Reverser) — references for macOS scrolling behavior.
- [Tauri](https://github.com/tauri-apps/tauri), [React](https://github.com/facebook/react), and [Vite](https://github.com/vitejs/vite) — application shell, UI, and frontend tooling.

ScreenSwitch is [MIT-licensed](LICENSE). Bundled components retain their own licenses; see the license notices and corresponding sources distributed with each build.
