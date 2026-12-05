import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";

export type Locale = "zh-CN" | "en-US";

const STORAGE_KEY = "ddc-locale";

const zhCN: Record<string, string> = {
  brand: "ScreenSwitch",
  windowMinimize: "最小化",
  windowMaximize: "最大化",
  windowRestore: "还原",
  windowClose: "关闭窗口",
  tagline: "同一显示器 · 两台电脑 · 一键切换输入源",

  navSwitch: "切换",
  navSettings: "设置",

  switchTitle: "输入切换",
  switchSubtitle: "绑定同一局域网内的 ScreenSwitch 设备，再切换显示器输入源。",
  settingsTitle: "偏好设置",
  settingsSubtitle: "快捷键、启动、语言与高级选项。",

  ready: "已就绪",
  pending: "待配置",
  bridgeUnavailable: "未检测到可用的 DDC/CI 桥，请确认原生依赖已随应用打包。",

  displaySetupTitle: "显示器与本机输入源",
  rescan: "重新扫描",
  scanning: "扫描中…",
  selectDisplay: "选择要控制的显示器",
  noDisplay: "未发现可控制的显示器",
  scanDisplays: "扫描显示器",
  detecting: "检测中…",
  autoDetected: "已自动识别最佳 DDC/CI 协议，通常无需手动调整。",

  localInput: "本机输入源",
  inputLabel: "显示名称（可选）",
  inputCode: "输入源代码",
  errInputCode: "输入源代码须为 0–65535 的十进制整数，或 0x0–0xFFFF 的十六进制整数。",
  notSet: "未设置",
  custom: "自定义…",

  shareUnsupportedPair: "当前设备组合缺少支持键鼠路由的引擎。请更新两端的 ScreenSwitch。",
  switchUnbound: "尚未绑定设备。请先在两端运行 ScreenSwitch 并完成局域网绑定。",
  switchMissingLocal: "未切换：本机尚未设置信号源。请在本机选择显示器和输入端口后保存。",
  switchDeskflowFirewallRequired: "未切换：请先在本机 ScreenSwitch 的「权限 → Deskflow 防火墙」授权键鼠共享。",
  switchDeskflowFirewallCheck: "未切换：本机 Deskflow 防火墙未就绪。请打开「权限」重新检查，再切屏。",
  switchPeerDeskflowFirewallRequired: "未切换：请先在对端 Windows 的 ScreenSwitch「权限 → Deskflow 防火墙」中授权。",
  switchPeerDeskflowFirewallCheck: "未切换：对端 Windows 的 Deskflow 防火墙未就绪。请在对端的「权限」页重新检查。",
  switchMissingPeer: "未切换：绑定设备尚未设置信号源。请在对端的 ScreenSwitch 中选择显示器和输入端口后保存。",
  switchMissingBoth: "未切换：两台电脑都尚未设置信号源。请在两端分别保存本机的显示器和输入端口，无需重新绑定。",
  switchOffline: "未切换：绑定设备未响应。请确认两端都在同一局域网，并运行支持此功能的新版 ScreenSwitch。",
  switchOfflineMissingLocal: "未切换：本机尚未设置信号源，且绑定设备未响应，无法检查对端配置。",
  switchProtocolMismatch: "未切换：两端的输入协议不同，无法识别对端自定义端口。请核对两端的输入协议和端口。",
  switchSourceConflict: "未切换：两端配置指向同一个输入端口。请检查各自的接线和输入源设置。",
  switchLocal: "切换到本机",
  switchPeer: "切换到另一台电脑",

  shortcutTitle: "快捷键",
  shortcutLabel: "切换快捷键",
  shortcutRegistered: "快捷键已注册",
  shortcutNotRegistered: "快捷键未注册（可能被占用）",
  generalTitle: "通用",
  autostartLabel: "登录时静默自启动",
  languageLabel: "语言",
  advancedTitle: "高级",
  protocolLabel: "DDC/CI 协议",
  protocolAuto: "自动检测",
  protocolStandard: "标准 input",
  protocolInputAlt: "input-alt（兼容 LG 等）",
  protocolHint: "保持“自动检测”即可；切换失败时再尝试其它协议。",

  save: "保存",
  saving: "保存中…",

  toastSaved: "已保存",
  toastAutostartOn: "已开启登录自启动",
  toastAutostartOff: "已关闭登录自启动",
  errSelectDisplay: "请先选择一台显示器",
  errShortcut: "快捷键格式无效",

  themeLight: "浅",
  themeLightTitle: "浅色",
  themeSystem: "自动",
  themeSystemTitle: "跟随系统",
  themeDark: "深",
  themeDarkTitle: "深色",

  toastSwitchSent: "已发送切换指令",
  lanTitle: "局域网设备",
  lanHint: "在同一局域网的两台电脑上打开最新版 ScreenSwitch，选择要绑定的设备，再由对方接受请求。无需先设置信号源。",
  lanMe: "本机",
  lanSearching: "正在查找附近设备…",
  lanNetworkHint: "如果没有发现设备，请检查 macOS 的本地网络权限和 Windows 私有网络防火墙设置。",
  lanBound: "已绑定",
  lanNotPaired: "未绑定",
  lanSwitchHint: "点击设备图标切换显示器输入源。",
  lanSavedOnly: "有未保存的输入源更改，切换会使用已保存的设置。",
  sharingTitle: "设备间共享",
  sharingInput: "键鼠共享",
  sharingClipboard: "剪切板共享",
  sharingLoading: "正在读取共享设置…",
  sharingClipboardHint: "在 Finder 或资源管理器复制文件后，在对端按 ⌘V / Ctrl+V。只在粘贴时下载；大文件下载完成后可能需要再按一次。",
  permissionTitle: "权限与安全",
  permissionSubtitle: "查看和管理本机所需的系统权限。",
  permissionView: "查看权限",
  permissionSettingsHint: "查看局域网发现、键鼠共享和剪切板所需的系统权限。",
  permissionGranted: "已就绪",
  permissionMissing: "未开启",
  permissionIneffective: "尚未生效",
  permissionUnknown: "待确认",
  permissionGrantedTitle: "已就绪的权限",
  permissionNeedsAttention: "部分权限需要处理",
  permissionReady: "所需权限已就绪",
  permissionNone: "此平台没有可检查的权限",
  permissionRecheck: "重新检查",
  permissionChecking: "正在检查…",
  permissionCheckFailed: "暂时无法检查权限，请重试。",
  permissionAutoRecheck: "从系统设置返回后会自动复查，已就绪的项目不再显示在侧栏。",
  permissionLocalNetwork: "本地网络",
  permissionLocalNetworkPurpose: "允许 ScreenSwitch 在同一个局域网发现和连接其他设备。",
  permissionDeskflowAccessibility: "Deskflow 辅助功能",
  permissionDeskflowAccessibilityPurpose: "允许内置 Deskflow 转发键鼠。",
  permissionClipboardAccessibility: "ScreenSwitch 辅助功能",
  permissionClipboardAccessibilityPurpose: "让 ScreenSwitch 在文件下载就绪后，把粘贴操作交还给 Finder。",
  permissionInputMonitoring: "ScreenSwitch 输入监控",
  permissionInputMonitoringPurpose: "让 ScreenSwitch 在 Finder 中识别粘贴快捷键，只在粘贴时接收文件。",
  permissionOpenGuide: "打开授权引导",
  permissionGuideError: "无法打开授权引导，请重试。",
  permissionFirewallCancelled: "授权请求已取消。",
  permissionFirewallError: "无法完成 Windows 防火墙授权请求。",
  permissionFirewallAddFailed: "Windows 未能添加防火墙规则。请查看诊断日志中的添加错误。",
  permissionFirewallVerificationFailed: "无法读回并验证防火墙规则，尚不能确认授权是否成功。请查看诊断日志中的验证错误。",
  permissionFirewallRecheck: "防火墙规则已就绪。",
  permissionFirewallAuthorize: "授权",
  permissionFirewallWaiting: "正在等待 Windows 防火墙提示。如果出现「允许访问」，请勾选当前使用的网络类型（公用或专用）。只在信任当前局域网时授权。",
  permissionFirewallOpenSettings: "打开 Windows 防火墙设置",
  permissionFirewallPromptNotConfirmed: "尚未检测到授权。如果关闭了「允许访问」或没有看到弹窗，Windows 可能不会再次提示。请打开防火墙设置，允许 Deskflow 用于当前网络类型，无需更改网络类型。",
  permissionFirewallNotEffective: "规则已添加，但 Windows 未确认入站访问已生效。请检查是否有阻止规则或组织策略。",
  permissionFirewallRuntimeUnavailable: "无法准备内置 Deskflow，未修改防火墙。请退出并重新打开 ScreenSwitch 后重试。",
  permissionAppFirewall: "ScreenSwitch 防火墙",
  permissionAppFirewallPurpose: "允许可信局域网中的其他设备发现 ScreenSwitch，并连接已启用的共享服务。",
  permissionDeskflowFirewall: "Deskflow 防火墙",
  permissionDeskflowFirewallPurpose: "允许配对的设备连接内置 Deskflow 的键鼠共享服务。",
  clipboardPasteFailed: "无法粘贴文件。请确认对端在线、文件未更改、两端已更新，然后重新复制并粘贴。",
  clipboardPasteReady: "文件已下载，再按一次粘贴快捷键即可。",
  sharingDiagnostics: "诊断模式",
  sharingHint: "配对后，在任一端修改键鼠或剪切板开关都会同步到另一端；如果对方离线，会在重新连接后同步。",
  shareVideoOnlyMacPermission: "画面已切换，但 Mac 未授权 Deskflow。请在 Mac 的「系统设置 → 隐私与安全性 → 辅助功能」中允许内置 Deskflow.app，然后重试切换。",
  shareVideoOnlyHandshake: "画面已切换，但未收到对端有效的键鼠共享应答。请确认两端运行的是同一构建版本，再重试。",
  shareVideoOnly: "画面已切换，但键鼠共享未连接。请先用当前画面电脑的键鼠，并检查两端日志、macOS 权限和防火墙。",
  sharingDiagHint: "诊断须在两端分别开启，之后才可通过局域网加密读取对端最近的日志。",
  peerLogs: "获取对端日志",
  peerLogsUnavailable: "无法获取对端日志。请确认两端在线、已升级且均开启诊断模式。",
  peerLogsEmpty: "对端暂无诊断日志。",
  lanUnbind: "解除绑定",
  lanUnbindTitle: "解除设备绑定？",
  lanUnbindHint: "将结束两端的键鼠共享。对端离线时，解除操作会在它重新上线后同步。",
  lanOnline: "在线",
  lanOffline: "离线",
  lanKeepPairing: "保留绑定",
  lanPairIncoming: "对方请求绑定。确认是你认识的设备后再接受。",
  lanPairSaving: "正在保存绑定…",
  lanConfirm: "接受绑定",
  lanWaitingPeer: "等待对方接受绑定…",
  lanCancel: "取消配对",
  lanIssueBound: "对端已有绑定。请先在对端解除绑定。",
  lanIssueCancelled: "对端取消了配对。",
  lanIssueExpired: "配对已超时，请再次点击设备图标。",
  lanIssueSave: "无法保存绑定，请检查配置目录是否可写。",
  lanWorking: "处理中…",
  overlayArriving: "已切入",
  overlaySwitching: "切换中…",
};

const enUS: Record<string, string> = {
  brand: "ScreenSwitch",
  windowMinimize: "Minimize",
  windowMaximize: "Maximize",
  windowRestore: "Restore",
  windowClose: "Close window",
  tagline: "One display · two computers · one-click input switching.",

  navSwitch: "Switch",
  navSettings: "Settings",

  switchTitle: "Input Switching",
  switchSubtitle: "Pair ScreenSwitch devices on the same LAN to switch the display input.",
  settingsTitle: "Preferences",
  settingsSubtitle: "Shortcut, startup, language and advanced options.",

  ready: "Ready",
  pending: "Setup needed",
  bridgeUnavailable: "No DDC/CI bridge detected. Make sure native dependencies are bundled with the app.",

  displaySetupTitle: "Display and local input",
  rescan: "Rescan",
  scanning: "Scanning…",
  selectDisplay: "Select a display to control",
  noDisplay: "No controllable display found",
  scanDisplays: "Scan displays",
  detecting: "Detecting…",
  autoDetected: "Best DDC/CI protocol detected automatically; usually no manual adjustment needed.",

  localInput: "This computer input",
  inputLabel: "Display label (optional)",
  inputCode: "Input source code",
  errInputCode: "Enter an input code from 0 to 65535 in decimal or 0x0 to 0xFFFF in hex.",
  notSet: "Not set",
  custom: "Custom…",

  shareUnsupportedPair: "Neither device can supply the input-routing engine. Update ScreenSwitch on both devices.",
  switchUnbound: "No device is paired. Run ScreenSwitch on both computers and pair them first.",
  switchMissingLocal: "Switch cancelled: this computer has no input configured. Choose and save its display and input port.",
  switchDeskflowFirewallRequired: "Switch cancelled: authorize Deskflow under Permissions → Deskflow firewall on this computer first.",
  switchDeskflowFirewallCheck: "Switch cancelled: the local Deskflow firewall is not ready. Recheck it in Permissions before switching.",
  switchPeerDeskflowFirewallRequired: "Switch cancelled: authorize Deskflow under Permissions → Deskflow firewall on the paired Windows computer first.",
  switchPeerDeskflowFirewallCheck: "Switch cancelled: the Deskflow firewall on the paired Windows computer is not ready. Recheck it in Permissions there.",
  switchMissingPeer: "Switch cancelled: the paired computer has no input configured. Save its display and input port in ScreenSwitch on that computer.",
  switchMissingBoth: "Switch cancelled: neither computer has an input configured. Save each computer’s own display and input port; no need to pair again.",
  switchOffline: "Switch cancelled: the paired computer did not respond. Make sure both are on the same LAN and running a compatible ScreenSwitch version.",
  switchOfflineMissingLocal: "Switch cancelled: this computer has no input configured and the paired computer did not respond, so its input could not be checked.",
  switchProtocolMismatch: "Switch cancelled: the peer’s custom input cannot be translated between protocols. Check both computers’ input protocols and ports.",
  switchSourceConflict: "Switch cancelled: both computers are configured for the same input. Check the cables and input settings.",
  switchLocal: "Switch to this computer",
  switchPeer: "Switch to other computer",

  shortcutTitle: "Shortcut",
  shortcutLabel: "Switch shortcut",
  shortcutRegistered: "Shortcut registered",
  shortcutNotRegistered: "Shortcut not registered (may be in use)",
  generalTitle: "General",
  autostartLabel: "Launch silently at login",
  languageLabel: "Language",
  advancedTitle: "Advanced",
  protocolLabel: "DDC/CI protocol",
  protocolAuto: "Auto detect",
  protocolStandard: "Standard input",
  protocolInputAlt: "input-alt (LG etc.)",
  protocolHint: "Keep “Auto detect”; try another protocol only if switching fails.",

  save: "Save",
  saving: "Saving…",

  toastSaved: "Saved",
  toastAutostartOn: "Login autostart enabled",
  toastAutostartOff: "Login autostart disabled",
  errSelectDisplay: "Please select a display first",
  errShortcut: "Invalid shortcut",

  themeLight: "Light",
  themeLightTitle: "Light",
  themeSystem: "Auto",
  themeSystemTitle: "Follow system",
  themeDark: "Dark",
  themeDarkTitle: "Dark",

  toastSwitchSent: "Switch command sent",
  lanTitle: "LAN devices",
  lanHint: "Open the current ScreenSwitch on both computers on the same LAN, select a device, and have the other device accept the request. No input setup is required to pair.",
  lanMe: "This computer",
  lanSearching: "Looking for nearby devices…",
  lanNetworkHint: "If no devices appear, check macOS Local Network permission and Windows Firewall authorization.",
  lanBound: "Paired device",
  lanNotPaired: "Not paired",
  lanSwitchHint: "Click a device icon to switch the monitor input.",
  lanSavedOnly: "You have unsaved input changes. Switching uses the saved settings.",
  sharingTitle: "Device sharing",
  sharingInput: "Keyboard and mouse sharing",
  sharingClipboard: "Clipboard sharing",
  sharingLoading: "Loading sharing settings…",
  sharingClipboardHint: "Copy files in Finder or Explorer and press ⌘V / Ctrl+V on the other computer. Files download only when pasted; for a long download, press Paste again when ready.",
  permissionTitle: "Permissions & Security",
  permissionSubtitle: "Review and manage required system permissions on this computer.",
  permissionView: "View permissions",
  permissionSettingsHint: "Check system access for LAN discovery, input sharing, and clipboard sharing.",
  permissionGranted: "Ready",
  permissionMissing: "Not enabled",
  permissionIneffective: "Not active",
  permissionUnknown: "Unverified",
  permissionGrantedTitle: "Ready permissions",
  permissionNeedsAttention: "Some permissions need attention",
  permissionReady: "Required permissions are ready",
  permissionNone: "No permission checks for this platform",
  permissionRecheck: "Recheck",
  permissionChecking: "Checking…",
  permissionCheckFailed: "Could not check permissions. Try again.",
  permissionAutoRecheck: "Checks refresh when you return from system settings. Ready items disappear from the sidebar.",
  permissionLocalNetwork: "Local Network",
  permissionLocalNetworkPurpose: "Lets ScreenSwitch discover and connect to computers on the same LAN.",
  permissionDeskflowAccessibility: "Deskflow Accessibility",
  permissionDeskflowAccessibilityPurpose: "Lets the bundled Deskflow forward keyboard and mouse input.",
  permissionClipboardAccessibility: "ScreenSwitch Accessibility",
  permissionClipboardAccessibilityPurpose: "Lets ScreenSwitch pass the paste shortcut back to Finder when files are ready.",
  permissionInputMonitoring: "ScreenSwitch Input Monitoring",
  permissionInputMonitoringPurpose: "Lets ScreenSwitch recognize the paste shortcut in Finder and receive files only when you paste.",
  permissionOpenGuide: "Open authorization guide",
  permissionGuideError: "Could not open the authorization guide. Try again.",
  permissionFirewallCancelled: "The authorization request was cancelled.",
  permissionFirewallError: "Could not complete the Windows Firewall authorization request.",
  permissionFirewallAddFailed: "Windows could not add the firewall rule. See the diagnostic log for the add error.",
  permissionFirewallVerificationFailed: "Could not read back and verify the firewall rule. See the diagnostic log for the verification error.",
  permissionFirewallRecheck: "The firewall rules are in place.",
  permissionFirewallAuthorize: "Authorize",
  permissionFirewallWaiting: "Waiting for Windows Firewall. If Allow access appears, select your current network type (Public or Private). Only authorize on a trusted LAN.",
  permissionFirewallOpenSettings: "Open Windows Firewall settings",
  permissionFirewallPromptNotConfirmed: "Access hasn't been confirmed. If you closed Allow access or never saw it, Windows may not prompt again. Open Firewall settings and allow Deskflow for your current network type. You don't need to change the network type.",
  permissionFirewallNotEffective: "The rule is installed, but Windows did not confirm inbound access. Check for blocking rules or organization policies.",
  permissionFirewallRuntimeUnavailable: "Could not prepare bundled Deskflow. No firewall changes were made. Quit and reopen ScreenSwitch, then try again.",
  permissionAppFirewall: "ScreenSwitch firewall",
  permissionAppFirewallPurpose: "Lets computers on your trusted LAN discover ScreenSwitch and connect to enabled sharing services.",
  permissionDeskflowFirewall: "Deskflow firewall",
  permissionDeskflowFirewallPurpose: "Lets the paired computer connect to the bundled Deskflow input-sharing service.",
  clipboardPasteFailed: "Could not paste the files. Check that the peer is online, the files are unchanged and both apps are up to date, then copy and paste again.",
  clipboardPasteReady: "Files are ready. Press Paste again to place them here.",
  sharingDiagnostics: "Diagnostics",
  sharingHint: "Keyboard/mouse and clipboard settings sync across paired devices, including when an offline device reconnects.",
  shareVideoOnlyMacPermission: "Video switched, but macOS denied Deskflow access. On the Mac, allow the bundled Deskflow.app under System Settings → Privacy & Security → Accessibility, then retry the switch.",
  shareVideoOnlyHandshake: "Video switched, but the other computer did not return a valid input-sharing response. Make sure both computers are running the same build, then retry.",
  shareVideoOnly: "Video switched, but keyboard and mouse sharing did not connect. Use the displayed computer’s input and check both logs, macOS permissions, and the firewall.",
  sharingDiagHint: "Enable diagnostics separately on both devices to securely read the other device’s recent logs.",
  peerLogs: "Get peer logs",
  peerLogsUnavailable: "Could not retrieve peer logs. Check that both devices are online, upgraded, and have diagnostics enabled.",
  peerLogsEmpty: "No diagnostic logs on the peer yet.",
  lanUnbind: "Unpair",
  lanUnbindTitle: "Unpair this device?",
  lanUnbindHint: "Keyboard and mouse sharing will stop. If the other device is offline, it will unpair when it reconnects.",
  lanOnline: "Online",
  lanOffline: "Offline",
  lanKeepPairing: "Keep pairing",
  lanPairIncoming: "This device requested pairing. Accept only if you recognize it.",
  lanPairSaving: "Saving pairing…",
  lanConfirm: "Accept pairing",
  lanWaitingPeer: "Waiting for the other device to accept…",
  lanCancel: "Cancel pairing",
  lanIssueBound: "The other computer is already paired. Unpair it there first.",
  lanIssueCancelled: "The other computer cancelled pairing.",
  lanIssueExpired: "Pairing timed out. Select the device icon to try again.",
  lanIssueSave: "Couldn't save the pairing. Check that the settings folder is writable.",
  lanWorking: "Working…",
  overlayArriving: "Switched",
  overlaySwitching: "Switching…",
};

const STRINGS: Record<Locale, Record<string, string>> = {
  "zh-CN": zhCN,
  "en-US": enUS,
};

interface I18nValue {
  locale: Locale;
  setLocale: (locale: Locale) => void;
  t: (key: string) => string;
}

const I18nContext = createContext<I18nValue>({
  locale: "zh-CN",
  setLocale: () => undefined,
  t: (key: string) => key,
});

function detectLocale(): Locale {
  // `?lang=` is a dev/testing fallback; the backend state is the source of
  // truth in the packaged app (see App.init()).
  const param = new URLSearchParams(window.location.search).get("lang");
  if (param === "zh-CN" || param === "en-US") return param;
  const saved = localStorage.getItem(STORAGE_KEY);
  if (saved === "zh-CN" || saved === "en-US") return saved;
  if (typeof navigator !== "undefined" && navigator.language?.toLowerCase().startsWith("en")) {
    return "en-US";
  }
  return "zh-CN";
}

export function I18nProvider({ children }: { children: ReactNode }) {
  const [locale, setLocaleState] = useState<Locale>(detectLocale);

  useEffect(() => {
    localStorage.setItem(STORAGE_KEY, locale);
  }, [locale]);

  const setLocale = useCallback((next: Locale) => setLocaleState(next), []);

  const value = useMemo<I18nValue>(() => {
    const t = (key: string) => STRINGS[locale][key] ?? zhCN[key] ?? key;
    return { locale, setLocale, t };
  }, [locale, setLocale]);

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n() {
  return useContext(I18nContext);
}
