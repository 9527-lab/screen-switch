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
  inputHint: "只填写本机连接的端口。可以先绑定，之后在两台电脑上分别保存各自的输入源。",
  notSet: "未设置",
  custom: "自定义…",

  shareUnsupportedPair: "当前设备组合缺少支持键鼠路由的引擎。请更新两端的 ScreenSwitch。",
  shareNotReady: "未切换：无法确认键鼠已路由到目标设备。请检查两端诊断日志、macOS 权限以及专用网络防火墙。",
  shareCommitLost: "显示器命令已提交，但键鼠会话未能确认，已尝试让键鼠回到 Mac。请检查当前画面与双端日志。",
  switchUnbound: "尚未绑定设备。请先在两端运行 ScreenSwitch 并完成局域网绑定。",
  switchMissingLocal: "未切换：本机尚未设置信号源。请在本机选择显示器和输入端口后保存。",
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
  lanHint: "在同一局域网的两台电脑上打开最新版 ScreenSwitch，选择设备并在两端确认相同的配对码。无需先设置信号源。",
  lanMe: "本机",
  lanSearching: "正在查找附近设备…",
  lanNetworkHint: "如果没有发现设备，请检查 macOS 的本地网络权限和 Windows 私有网络防火墙设置。",
  lanBound: "已绑定",
  lanNotPaired: "未绑定",
  lanSwitchHint: "点击设备图标切换显示器输入源。",
  lanSavedOnly: "有未保存的输入源更改，切换会使用已保存的设置。",
  sharingTitle: "设备间共享",
  sharingInput: "键鼠共享",
  sharingClipboard: "剪切板共享（纯文本）",
  sharingDiagnostics: "诊断模式",
  sharingHint: "双方都开启才会共享。开关只修改本机设置，对方的状态会自动更新。",
  sharingDiagHint: "开启后记录本机诊断事件。双方都开启时，已绑定设备可通过局域网加密读取最近的日志。",
  peerOn: "对端已开启",
  peerOff: "对端已关闭",
  peerUnknown: "对端状态未知（离线或版本较旧）",
  peerLogs: "获取对端日志",
  peerLogsUnavailable: "无法获取对端日志。请确认两端在线、已升级且均开启诊断模式。",
  peerLogsEmpty: "对端暂无诊断日志。",
  lanUnbind: "解除绑定",
  lanUnbindTitle: "解除设备绑定？",
  lanUnbindHint: "将结束两端的键鼠共享。对端离线时，解除操作会在它重新上线后同步。",
  lanUnbindPending: "本机已解除绑定，正在等待对端确认。",
  lanOnline: "在线",
  lanOffline: "离线",
  lanKeepPairing: "保留绑定",
  lanWaitingCode: "正在与对端建立连接…",
  lanCompare: "请核对另一台电脑上显示的 4 位数字。数字一致时，在两台电脑上都点确认。",
  lanConfirm: "数字一致，确认",
  lanWaitingPeer: "本机已确认，正在等待对端确认或保存…",
  lanCancel: "取消配对",
  lanIssueBound: "对端已有绑定。请先在对端解除绑定。",
  lanIssueCancelled: "对端取消了配对。",
  lanIssueExpired: "配对已超时，请再次点击设备图标。",
  lanIssueSave: "无法保存绑定，请检查配置目录是否可写。",
  lanWorking: "处理中…",
  lanRecent: "最近切换目标",
  lanUnconfirmed: "未验证物理输入",
  overlayArriving: "切入本机",

  overlaySwitching: "切换中…",
  overlayLocal: "本机",
  overlayPeer: "另一输入",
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
  inputHint: "Set only the port this computer is connected to. You can pair first and save each computer's input later.",
  notSet: "Not set",
  custom: "Custom…",

  shareUnsupportedPair: "Neither device can supply the input-routing engine. Update ScreenSwitch on both devices.",
  shareNotReady: "Switch blocked: input routing was not confirmed. Check both diagnostic logs, macOS permissions, and the private network firewall.",
  shareCommitLost: "The monitor command was submitted, but input sharing was not confirmed. Check the current input and both diagnostic logs.",
  switchUnbound: "No device is paired. Run ScreenSwitch on both computers and pair them first.",
  switchMissingLocal: "Switch cancelled: this computer has no input configured. Choose and save its display and input port.",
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
  lanHint: "Open the current ScreenSwitch on both computers on the same LAN, select a device, and confirm the matching code on both. No input setup is required to pair.",
  lanMe: "This computer",
  lanSearching: "Looking for nearby devices…",
  lanNetworkHint: "If no devices appear, check macOS Local Network permission and the Windows private-network firewall settings.",
  lanBound: "Paired device",
  lanNotPaired: "Not paired",
  lanSwitchHint: "Click a device icon to switch the monitor input.",
  lanSavedOnly: "You have unsaved input changes. Switching uses the saved settings.",
  sharingTitle: "Device sharing",
  sharingInput: "Keyboard and mouse sharing",
  sharingClipboard: "Clipboard sharing (plain text)",
  sharingDiagnostics: "Diagnostics",
  sharingHint: "Sharing requires both devices to opt in. Switches change this device only; the peer's status refreshes automatically.",
  sharingDiagHint: "Records local diagnostic events. With diagnostics enabled on both devices, paired devices can securely read recent logs over the LAN.",
  peerOn: "Enabled on peer",
  peerOff: "Disabled on peer",
  peerUnknown: "Peer status unknown (offline or on an older version)",
  peerLogs: "Get peer logs",
  peerLogsUnavailable: "Could not retrieve peer logs. Check that both devices are online, upgraded, and have diagnostics enabled.",
  peerLogsEmpty: "No diagnostic logs on the peer yet.",
  lanUnbind: "Unpair",
  lanUnbindTitle: "Unpair this device?",
  lanUnbindHint: "Keyboard and mouse sharing will stop. If the other device is offline, it will unpair when it reconnects.",
  lanUnbindPending: "Unpaired here. Waiting for the other device to confirm.",
  lanOnline: "Online",
  lanOffline: "Offline",
  lanKeepPairing: "Keep pairing",
  lanWaitingCode: "Connecting to the other computer…",
  lanCompare: "Compare the four digits on both computers. If the numbers match, confirm on both computers.",
  lanConfirm: "Numbers match",
  lanWaitingPeer: "Confirmed here. Waiting for the other computer to confirm or save…",
  lanCancel: "Cancel pairing",
  lanIssueBound: "The other computer is already paired. Unpair it there first.",
  lanIssueCancelled: "The other computer cancelled pairing.",
  lanIssueExpired: "Pairing timed out. Select the device icon to try again.",
  lanIssueSave: "Couldn't save the pairing. Check that the settings folder is writable.",
  lanWorking: "Working…",
  lanRecent: "Last switch target",
  lanUnconfirmed: "Physical input not verified",
  overlayArriving: "Switching in",

  overlaySwitching: "Switching…",
  overlayLocal: "This computer",
  overlayPeer: "Other input",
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
