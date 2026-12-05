# ScreenSwitch · 使用与排障 / Usage and troubleshooting

[返回中文首页](../README.md) · [English README](../README.en.md)

## 简体中文

### 共享与快捷键

可在 **设置 → 快捷键** 更改切换快捷键。自定义输入源代码支持十进制（如 `17`）或十六进制（如 `0x11`）。

- **键鼠共享**：画面切换后，未显示画面的电脑通过内置 Deskflow 转发键鼠；当前画面电脑的本地键鼠仍由系统直接处理。若转发连接失败，已完成的画面切换不会回滚，可使用当前画面电脑自己的键鼠。需要尝试收回键鼠时，可在物理键盘上按 **Ctrl+Alt/Option+Shift+F12**。
- **macOS 滚动工具**：Deskflow 转发到另一台电脑的滚动不一定遵循 Mos 或 Scroll Reverser 等工具的设置；Mac 从对端收到的合成滚动事件也可能被这些工具区别处理。如果出现滚动冲突，可以关闭键鼠共享，保留剪切板共享。
- **剪切板共享**：支持文本和普通文件。在 Finder 或资源管理器复制文件，到另一台电脑的目标文件夹按 **⌘V** 或 **Ctrl+V**。复制只同步文件名、大小和传输 ID，粘贴时才通过配对后的加密连接下载文件内容，由 Finder 或资源管理器完成实际粘贴。如出现下载就绪提示，再按一次粘贴。暂不支持通过菜单触发下载，也不支持文件夹；单次最多 **32 个普通文件、共 20 GiB**。

键鼠共享和剪切板共享相互独立、默认开启；可在**设置 → 设备间共享**修改，改动会同步给已绑定的对端。诊断模式默认关闭，两端需各自开启后才能获取对端日志。

### 权限与排障

- 从左侧栏打开**权限与安全**，也可通过**设置 → 权限与安全 → 查看权限**进入。侧栏只显示仍需处理的权限。
- **macOS**：macOS 15 或以上如提示「本地网络」，请允许访问。使用对应权限项的引导，给内置 **Deskflow.app** 授予「辅助功能」权限以使用键鼠共享。接收文件粘贴需要给 **ScreenSwitch.app** 授予「辅助功能」和「输入监控」。将应用拖入系统设置后，权限真正生效时，引导浮窗会自动收起；如果系统设置仍在前台，会返回已打开的 ScreenSwitch 权限页。如果 macOS 要求「退出并重新打开」，请先完成系统提示；重开后会返回权限页。
- **Windows**：点击**允许专用网络访问**并确认系统管理员提示。放行规则仅针对所需的程序和端口，且只允许专用网络中的本地子网访问。发现和共享可能需要分别确认。
- **找不到对端**：确认两端的局域网面板都已打开、位于同一 IPv4 局域网，并检查上述权限。发现与切换协商使用 UDP/TCP `48219`，Deskflow 使用 TCP `48220`，加密剪切板和诊断使用 TCP `48221`。请勿将这些端口暴露到互联网，也无需关闭防火墙。
- **画面已切换但键鼠不通**：确认两端版本一致，关闭其他正在运行的 Deskflow 实例，检查两端的权限。可在两端的**设置 → 设备间共享**开启诊断并获取对端日志，用 `transition` ID 对照同一次切换。`ddc_write_returned_ok` 只表示写入成功返回，不代表显示器已确认输入；诊断不记录按键或剪切板内容。
- **从旧程序文件名的版本升级**：如果曾开启登录自启动，请重新开启一次以更新路径。Windows 可能还需要为新路径重新授权专用网络访问。应用设置与配对身份不变。

## English

### Sharing and shortcuts

Change the switch shortcut under **Settings → Shortcuts**. Custom input codes can be decimal (e.g. `17`) or hexadecimal (e.g. `0x11`).

- **Keyboard and mouse:** After a video switch, the off-screen computer forwards its input through the bundled Deskflow engine. The on-screen computer's own keyboard and mouse continue to work locally. If forwarding fails, the video switch is kept; use the on-screen computer's own input. To request input back from the physical keyboard, press **Ctrl+Alt/Option+Shift+F12**.
- **macOS scroll utilities:** Scroll events sent to another computer through Deskflow are not guaranteed to follow settings in Mac utilities such as Mos or Scroll Reverser. Scroll events received from a remote computer are synthetic and may also be handled differently. If a utility interferes with scrolling, turn off keyboard and mouse sharing; clipboard sharing can stay on.
- **Clipboard:** Shares text and regular files. Copy files in Finder or Explorer, then press **⌘V** or **Ctrl+V** in the destination folder on the other computer. Copying shares only file names, sizes, and transfer IDs; file data is downloaded over the encrypted paired connection only on paste. Finder or Explorer handles the actual paste. If prompted after download, press Paste again. Menu-based paste does not start a transfer; folders are not supported. The limit is **32 regular files and 20 GiB per paste**.

Keyboard/mouse and clipboard sharing are independent, enabled by default, and synchronized between paired computers. Change them under **Settings → Device sharing**. Diagnostics are off by default and must be enabled independently on both computers before fetching peer logs.

### Permissions and troubleshooting

- Open **Permissions & Security** in the sidebar, or **Settings → Permissions & Security → View permissions**. The sidebar only lists items that still need attention.
- **macOS:** Allow Local Network access when prompted (macOS 15+). Use the per-permission guide to grant the bundled **Deskflow.app** Accessibility access for input sharing. To receive file pastes, grant **ScreenSwitch.app** Accessibility and Input Monitoring. Once the dragged app actually has permission, the floating guide closes and ScreenSwitch comes back into focus if System Settings is still in front and the permissions window is open. If macOS asks you to quit and reopen, follow its prompt; ScreenSwitch resumes on the permissions page.
- **Windows:** Click **Allow Private network access** and approve the administrator prompt. ScreenSwitch adds rules only for the relevant executables and ports, limited to the local subnet on Private networks. The app's discovery and sharing entries may need separate confirmation.
- **If the peer isn't found:** Keep both LAN panels open, confirm both computers are on the same IPv4 LAN, and check permissions. ScreenSwitch uses UDP/TCP `48219` for discovery and switch coordination, TCP `48220` for Deskflow, and TCP `48221` for encrypted clipboard and diagnostics. Do not expose these ports on the Internet or disable your firewall.
- **If the picture changes but input does not:** Confirm the two apps are the same version, close any other running Deskflow instance, and check permissions on both computers. Under **Settings → Device sharing**, enable diagnostics on both computers to fetch peer logs. Match entries by `transition` ID; `ddc_write_returned_ok` means the write returned successfully, not that the monitor confirmed the input. Diagnostics logs don't record keystrokes or clipboard contents.
- **Upgrading from an older executable name:** If login autostart was enabled, re-enable it so it points to the new executable. Windows may also need private-network permission for the new path. Saved settings and the pairing identity are unchanged.
