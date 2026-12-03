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
  tagline: "同一显示器 · 两台电脑 · 一键切换输入源",

  navSwitch: "切换",
  navSettings: "设置",

  switchTitle: "输入切换",
  switchSubtitle: "选择显示器并配置两个输入源，点击即可切换。",
  settingsTitle: "偏好设置",
  settingsSubtitle: "快捷键、启动、语言与高级选项。",

  ready: "已就绪",
  pending: "待配置",
  bridgeUnavailable: "未检测到可用的 DDC/CI 桥，请确认原生依赖已随应用打包。",

  displayTitle: "显示器",
  rescan: "重新扫描",
  scanning: "扫描中…",
  selectDisplay: "选择要控制的显示器",
  noDisplay: "未发现可控制的显示器",
  scanDisplays: "扫描显示器",
  detecting: "检测中…",
  autoDetected: "已自动识别最佳 DDC/CI 协议，通常无需手动调整。",

  inputTitle: "输入源",
  localInput: "本机输入源",
  peerInput: "另一台电脑输入源",
  inputLabel: "显示名称（可选）",
  inputCode: "输入源代码",
  errInputCode: "输入源代码须为 0–65535 的十进制整数，或 0x0–0xFFFF 的十六进制整数。",
  inputHint: "选择显示器对应的输入端口。",
  notSet: "未设置",
  custom: "自定义…",

  quickTitle: "快速切换",
  quickHint: "点击切换，或使用顶部状态栏图标 / 全局快捷键。",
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
  errSetLocalInput: "请设置本机输入源",
  errSetPeerInput: "请设置对端输入源",
  errSameInput: "两端输入源不能相同",
  errShortcut: "快捷键格式无效",

  themeLight: "浅",
  themeLightTitle: "浅色",
  themeSystem: "自动",
  themeSystemTitle: "跟随系统",
  themeDark: "深",
  themeDarkTitle: "深色",

  toastSwitchSent: "已发送切换指令",
  lanTitle: "局域网设备",
  lanHint: "在同一局域网的两台电脑上打开此页。发现设备后，点击它的图标开始配对。",
  lanMe: "本机",
  lanSearching: "正在查找附近设备…",
  lanNetworkHint: "如果没有发现设备，请检查 macOS 的本地网络权限和 Windows 私有网络防火墙设置。",
  lanBound: "已绑定",
  lanUnbind: "解除绑定",
  lanSaveInputs: "请先保存显示器与本机、对端输入源。",
  lanWaitingCode: "正在与对端建立连接…",
  lanCompare: "请核对另一台电脑上显示的 4 位数字。数字一致时，在两台电脑上都点确认。",
  lanConfirm: "数字一致，确认",
  lanWaitingPeer: "本机已确认，正在等待对端确认或保存…",
  lanCancel: "取消配对",
  lanIssuePorts: "对端未保存输入口，或两端的本机／对端输入口未互换对应。",
  lanIssueBound: "对端已有绑定。请先在对端解除绑定。",
  lanIssueCancelled: "对端取消了配对。",
  lanIssueExpired: "配对已超时，请再次点击设备图标。",
  lanIssueSave: "无法保存绑定，请检查配置目录是否可写。",
  lanWorking: "处理中…",
  lanRecent: "最近切换目标",
  lanUnconfirmed: "未验证物理输入",
  lanLastBadge: "上次目标",
  overlayArriving: "切入本机",

  overlaySwitching: "切换中…",
  overlayLocal: "本机",
  overlayPeer: "另一输入",
};

const enUS: Record<string, string> = {
  brand: "ScreenSwitch",
  tagline: "One display · two computers · one-click input switching.",

  navSwitch: "Switch",
  navSettings: "Settings",

  switchTitle: "Input Switching",
  switchSubtitle: "Choose a display, configure two inputs, then switch with a click.",
  settingsTitle: "Preferences",
  settingsSubtitle: "Shortcut, startup, language and advanced options.",

  ready: "Ready",
  pending: "Setup needed",
  bridgeUnavailable: "No DDC/CI bridge detected. Make sure native dependencies are bundled with the app.",

  displayTitle: "Display",
  rescan: "Rescan",
  scanning: "Scanning…",
  selectDisplay: "Select a display to control",
  noDisplay: "No controllable display found",
  scanDisplays: "Scan displays",
  detecting: "Detecting…",
  autoDetected: "Best DDC/CI protocol detected automatically; usually no manual adjustment needed.",

  inputTitle: "Input sources",
  localInput: "This computer input",
  peerInput: "Other computer input",
  inputLabel: "Display label (optional)",
  inputCode: "Input source code",
  errInputCode: "Enter an input code from 0 to 65535 in decimal or 0x0 to 0xFFFF in hex.",
  inputHint: "Select the monitor's matching input port.",
  notSet: "Not set",
  custom: "Custom…",

  quickTitle: "Quick Switch",
  quickHint: "Click to switch, or use the menu bar icon / global shortcut.",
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
  errSetLocalInput: "Please set this computer's input",
  errSetPeerInput: "Please set the other computer's input",
  errSameInput: "The two inputs cannot be the same",
  errShortcut: "Invalid shortcut",

  themeLight: "Light",
  themeLightTitle: "Light",
  themeSystem: "Auto",
  themeSystemTitle: "Follow system",
  themeDark: "Dark",
  themeDarkTitle: "Dark",

  toastSwitchSent: "Switch command sent",
  lanTitle: "LAN devices",
  lanHint: "Open this page on both computers on the same LAN. Select a device icon to start pairing.",
  lanMe: "This computer",
  lanSearching: "Looking for nearby devices…",
  lanNetworkHint: "If no devices appear, check macOS Local Network permission and the Windows private-network firewall settings.",
  lanBound: "Paired device",
  lanUnbind: "Unpair",
  lanSaveInputs: "Save the display and both input ports before pairing.",
  lanWaitingCode: "Connecting to the other computer…",
  lanCompare: "Compare the four digits on both computers. If the numbers match, confirm on both computers.",
  lanConfirm: "Numbers match",
  lanWaitingPeer: "Confirmed here. Waiting for the other computer to confirm or save…",
  lanCancel: "Cancel pairing",
  lanIssuePorts: "The other computer hasn't saved its ports, or the local and remote ports aren't reversed on the two computers.",
  lanIssueBound: "The other computer is already paired. Unpair it there first.",
  lanIssueCancelled: "The other computer cancelled pairing.",
  lanIssueExpired: "Pairing timed out. Select the device icon to try again.",
  lanIssueSave: "Couldn't save the pairing. Check that the settings folder is writable.",
  lanWorking: "Working…",
  lanRecent: "Last switch target",
  lanUnconfirmed: "Physical input not verified",
  lanLastBadge: "Last target",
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
