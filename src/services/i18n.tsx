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
  shortcutDisabled: "已暂停快捷键监听",
  trayDisplay: "显示器",
  trayShortcut: "监听切换快捷键",
  traySources: "视频输入源",
  trayPeerInputUnknown: "暂未获取对端输入源",
  trayPeerInputUnset: "对端未设置输入源",
  trayNoSources: "请先在设置中选择显示器和输入源。",
  trayLoading: "正在读取设置…",
  trayLastTarget: "最近切换目标",
  traySwitching: "正在切换…",
  traySettings: "打开设置",
  trayQuit: "退出 ScreenSwitch",
  updatesTitle: "软件更新",
  updatesCheck: "检查更新",
  updatesCurrent: "当前版本",
  updatesPlatform: "运行平台",
  updatesLatest: "最新版本",
  updatesLastCheck: "最后检查时间",
  updatesUnsupported: "仅在 macOS 或 Windows 桌面应用中可检查更新。",
  "updatesState-idle": "还没有检查更新。",
  "updatesState-checking": "正在检查更新…",
  "updatesState-available": "发现新版本，可以下载。",
  "updatesState-not-available": "已是最新版本。",
  "updatesState-downloading": "正在下载并验证更新…",
  "updatesState-downloaded": "下载完成，签名验证通过。请保存正在进行的工作后安装。",
  "updatesState-installing": "正在安装更新…",
  "updatesState-completed": "安装完成，正在重新启动…",
  "updatesError-signature": "签名验证失败，更新未安装。请重新检查更新或联系维护者。",
  "updatesError-network":
    "无法从 GitHub 获取更新。请检查网络连接，或确认已有公开的更新版本，再重试。",
  "updatesError-platform": "这个版本没有适用于当前平台的更新包。",
  "updatesError-check": "检查更新失败，请重试。",
  "updatesError-download": "下载更新失败，请重试。",
  "updatesError-install": "无法安装更新。请查看详情并检查安装位置的写入权限。",
  "updatesError-restart": "已安装更新，但无法重新启动。请重试或手动退出后再打开。",
  updatesDetails: "查看详细错误",
  updatesNotes: "更新日志",
  updatesNoNotes: "此版本未提供更新日志。",
  updatesPublished: "发布时间",
  updatesInstall: "立即安装并重启",
  updatesRestart: "重新启动",
  updatesDownload: "下载更新",

  brand: "ScreenSwitch",
  windowMinimize: "最小化",
  windowMaximize: "最大化",
  windowRestore: "还原",
  windowClose: "关闭窗口",
  tagline: "同一显示器 · 两台电脑 · 一键切换输入源",

  navSwitch: "切换",
  navSettings: "设置",
  navAbout: "关于",
  aboutTitle: "关于 ScreenSwitch",
  aboutSubtitle: "查看应用版本、更新日志和软件更新。",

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
  switchDeskflowFirewallRequired:
    "未切换：请先在本机 ScreenSwitch 的「权限 → Deskflow 防火墙」授权键鼠共享。",
  switchDeskflowFirewallCheck:
    "未切换：本机 Deskflow 防火墙未就绪。请打开「权限」重新检查，再切屏。",
  switchPeerDeskflowFirewallRequired:
    "未切换：请先在对端 Windows 的 ScreenSwitch「权限 → Deskflow 防火墙」中授权。",
  switchPeerDeskflowFirewallCheck:
    "未切换：对端 Windows 的 Deskflow 防火墙未就绪。请在对端的「权限」页重新检查。",
  switchMissingPeer:
    "未切换：绑定设备尚未设置信号源。请在对端的 ScreenSwitch 中选择显示器和输入端口后保存。",
  switchMissingBoth:
    "未切换：两台电脑都尚未设置信号源。请在两端分别保存本机的显示器和输入端口，无需重新绑定。",
  switchOffline:
    "未切换：绑定设备未响应。如果对端已休眠，请先唤醒；否则请确认两端在同一局域网并运行相同版本的 ScreenSwitch。",
  switchWolFailed:
    "未切换：已向对端发送 Wake-on-LAN 唤醒包但对端未恢复响应，已保持当前画面与键鼠路由。",
  switchOfflineMissingLocal: "未切换：本机尚未设置信号源，且绑定设备未响应，无法检查对端配置。",
  switchLocalWakeFailed: "未切换：系统未能唤醒本机的显示输出。请先唤醒本机显示器，再重试。",
  switchBusy: "两台电脑正在同步画面，请稍后再切换。",
  switchWakeSyncFailed: "唤醒后未能自动切回本机。请用切换快捷键或点击本机设备重试。",
  switchPeerWakeFailed:
    "未切换：未能确认对端已接受显示唤醒请求。请唤醒对端电脑，并确认两端都已更新 ScreenSwitch，再重试。",
  switchProtocolMismatch:
    "未切换：两端的输入协议不同，无法识别对端自定义端口。请核对两端的输入协议和端口。",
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
  lanHint:
    "在同一局域网的两台电脑上打开最新版 ScreenSwitch，选择要绑定的设备，再由对方接受请求。无需先设置信号源。",
  lanMe: "本机",
  lanSearching: "正在查找附近设备…",
  lanNetworkHint: "如果没有发现设备，请检查两台电脑的防火墙，以及 macOS 的本地网络权限。",
  lanBound: "已绑定",
  lanNotPaired: "未绑定",
  lanSwitchHint: "点击设备图标切换显示器输入源。",
  lanSavedOnly: "有未保存的输入源更改，切换会使用已保存的设置。",
  sharingTitle: "设备间共享",
  sharingInput: "键鼠共享",
  reverseMouseScroll: "macOS 鼠标滚轮反向",
  reverseMouseScrollHint:
    "在 Mac 与 Windows 互享键鼠（双向）时反转滚轮方向，兼容 macOS 自然滚动与 Scroll Reverser 等工具，不影响本机键鼠或触控板。",
  reverseMouseScrollNeedsSharing:
    "开启键鼠共享后可修改；作用于 Mac 与 Windows 之间的双向共享滚轮。",
  macosKeyMap: "macOS 键位映射",
  macosKeyMapHint:
    "连接 Windows 设备时，将苹果键盘自动映射为 PC 对应按键（仅在 Mac 向 Windows 共享键鼠时生效，不影响本机输入）。",
  macosKeyMapNeedsSharing: "开启键鼠共享后可修改；作用于 Mac 向 Windows 共享键鼠时的按键映射。",
  macosKeyCommand: "Command(⌘)键：",
  macosKeyControl: "Control(⌃)键：",
  macosKeyOption: "Option(⌥)键：",
  macosKeyDelete: "Delete(⌫)键：",
  macosKeyTargetNone: "禁用",
  sharingClipboard: "剪切板共享",
  sharingLoading: "正在读取共享设置…",
  sharingClipboardHint:
    "支持跨设备复制粘贴文字、网页/聊天框图片与本地文件。图片复制后可直接粘贴到对端聊天框或文档；大文件在按 ⌘V / Ctrl+V 时自动拉取并粘贴到当前窗口或文件夹。",
  permissionTitle: "权限与安全",
  permissionSubtitle: "查看和管理本机所需的系统权限。",
  permissionView: "查看权限",
  permissionSettingsHint: "查看局域网发现、键鼠共享和剪切板所需的系统权限。",
  permissionGranted: "已就绪",
  permissionMissing: "未开启",
  permissionIneffective: "尚未生效",
  permissionRestricted: "受系统限制",
  permissionMacFirewallHint:
    "尚未确认这款应用可以接收传入连接。打开引导后，macOS 可能要求管理员确认。",
  permissionMacFirewallRestricted:
    "系统已开启「阻止所有传入连接」，单独放行应用不会生效。请在系统设置中检查该选项。",
  permissionMacFirewallSettings: "打开防火墙设置",
  permissionMacFirewallError:
    "无法完成 macOS 防火墙授权。请在「系统设置 → 网络 → 防火墙」中检查规则。",
  permissionMacFirewallUnverified: "macOS 尚未确认入站规则已生效。请检查防火墙设置后重新检测。",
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
  permissionClipboardAccessibilityPurpose:
    "让 ScreenSwitch 在接收跨设备文件后，将粘贴操作自动回放到当前应用窗口或 Finder。",
  permissionInputMonitoring: "ScreenSwitch 输入监控",
  permissionInputMonitoringPurpose:
    "让 ScreenSwitch 识别本机键鼠活动以同步唤醒后的画面，也能识别粘贴快捷键以按需接收文件。",
  permissionOpenGuide: "打开授权引导",
  permissionGuideError: "无法打开授权引导，请重试。",
  permissionFirewallCancelled: "授权请求已取消。",
  permissionFirewallError: "无法完成 Windows 防火墙授权请求。",
  permissionFirewallAddFailed: "Windows 未能添加防火墙规则。请查看诊断日志中的添加错误。",
  permissionFirewallVerificationFailed:
    "无法读回并验证防火墙规则，尚不能确认授权是否成功。请查看诊断日志中的验证错误。",
  permissionFirewallRecheck: "防火墙规则已就绪。",
  permissionFirewallAuthorize: "授权",
  permissionFirewallWaiting:
    "正在等待 Windows 防火墙提示。如果出现「允许访问」，请勾选当前使用的网络类型（公用或专用）。只在信任当前局域网时授权。",
  permissionFirewallOpenSettings: "打开 Windows 防火墙设置",
  permissionFirewallSettingsHint:
    "尚未检测到授权。打开设置后，点「更改设置」，在列表中找到 deskflow-core.exe，勾选当前使用的网络类型（公用或专用），再点「确定」。",
  permissionFirewallNotEffective:
    "规则已添加，但 Windows 未确认入站访问已生效。请检查是否有阻止规则或组织策略。",
  permissionFirewallRuntimeUnavailable:
    "无法准备内置 Deskflow，未修改防火墙。请退出并重新打开 ScreenSwitch 后重试。",
  permissionAppFirewall: "ScreenSwitch 防火墙",
  permissionAppFirewallPurpose:
    "允许可信局域网中的其他设备发现 ScreenSwitch，并连接已启用的共享服务。",
  permissionDeskflowFirewall: "Deskflow 防火墙",
  permissionDeskflowFirewallPurpose: "允许配对的设备连接内置 Deskflow 的键鼠共享服务。",
  permissionWindowsElevatedInput: "Windows 锁屏与高权限控制",
  permissionWindowsElevatedInputPurpose:
    "安装系统级守护服务，使共享键鼠可在 Windows 登录/锁屏页、UAC 弹窗、任务管理器及管理员窗口中正常操作。",
  permissionServiceError: "无法安装或启动系统级键鼠守护服务。请确认以管理员身份确认授权后重试。",
  clipboardPastePreparing: "正在准备接收文件…",
  clipboardPasteReceiving: "正在接收文件…",
  clipboardPasteFinalizing: "文件已接收，正在准备粘贴…",
  clipboardPasteCompleted: "文件接收完成。",
  clipboardPasteFailed:
    "无法粘贴文件。请确认对端在线、文件未更改、两端已更新，然后重新复制并粘贴。",
  clipboardPasteReady: "文件已就绪。请回到原来的文件夹或桌面，再按一次粘贴。",
  sharingDiagnostics: "诊断模式",
  sharingHint:
    "配对后，在任一端修改键鼠或剪切板开关都会同步到另一端；如果对方离线，会在重新连接后同步。",
  shareVideoOnlyMacPermission:
    "画面已切换，但 Mac 未授权 Deskflow。请在 Mac 的「系统设置 → 隐私与安全性 → 辅助功能」中允许内置 Deskflow.app，然后重试切换。",
  shareVideoOnlyHandshake:
    "画面已切换，但未收到对端有效的键鼠共享应答。请确认两端运行的是同一构建版本，再重试。",
  shareVideoOnly:
    "画面已切换，但键鼠共享暂未连接，正在后台自动重试。您也可以暂用当前画面电脑的键鼠。",
  inputShareReconnectingTitle: "键鼠共享正在自动重连…",
  inputShareReconnectingDetail: "检测到连接波动，正在后台恢复键鼠控制，无需来回切屏。",
  inputShareRecoveredTitle: "键鼠共享已恢复连接",
  inputShareRecoveredDetail: "已重新接管当前屏幕的键盘与鼠标。",
  inputShareDisconnected:
    "键鼠共享连接已中断，后台仍在尝试重连。若长时间未恢复，请检查局域网连接或暂用当前电脑键鼠。",
  inputAlertFailedTitle: "键鼠共享未连接",
  sharingDiagHint:
    "只在开启诊断模式时记录日志。导出双端日志需要已绑定的设备在线，且两端都已开启诊断模式。",
  logsExportLocal: "导出本机日志",
  logsExportBoth: "导出双端日志",
  logsClear: "清理日志",
  logsClearConfirm: "确定删除本机诊断日志？不会删除对端日志或之前导出的文件。",
  logsClearConfirmButton: "删除本机日志",
  logsClearCancel: "取消",
  logsExported: "诊断日志已导出。",
  logsCleared: "本机诊断日志已清理。",
  logsLocalUnavailable: "请先开启本机诊断模式。",
  logsPeerUnavailable: "无法导出双端日志。请确认两端均已升级、在线并开启了诊断模式。",
  logsExportFailed: "无法保存日志。请检查保存位置是否可写。",
  logsClearFailed: "无法清理本机日志。",
  lanUnbind: "解除绑定",
  lanUnbindTitle: "解除设备绑定？",
  lanUnbindHint: "将结束两端的键鼠共享。对端离线时，解除操作会在它重新上线后同步。",
  lanOnline: "在线",
  lanOffline: "离线",
  powerStateSleeping: "睡眠中",
  powerStateHibernating: "休眠中",
  powerStatePoweredOff: "已关机",
  powerStateDisconnected: "网络已断开",
  peerWolToggleLabel: "切向离线设备时自动远程唤醒 (Wake-on-LAN)",
  wolCardTitle: "远程唤醒 (Wake-on-LAN)",
  wolRefresh: "重新检测",
  wolApply: "应用",
  wolWindowsBrief:
    "支持 Wake-on-LAN 远程唤醒：切屏目标处于睡眠或离线状态时自动发送 Magic Packet，优先走有线网卡。能否成功受主板 BIOS/UEFI、网卡驱动与系统电源设置限制，不支持唤醒所有关机或深度休眠设备。",
  wolMacBrief:
    "支持 Wake-on-LAN 远程唤醒：切屏目标处于睡眠或离线状态时自动发送 Magic Packet，优先使用有线网卡。硬件、外接扩展坞与系统电源设置均可能限制唤醒能力。",
  wolLocalCapabilityLabel: "本机被唤醒能力",
  wolSupportSupported: "支持（有线就绪）",
  wolSupportConditional: "需满足条件",
  wolSupportUnsupported: "当前不可用",
  wolSupportUnknown: "状态未知",
  wolNicEthernet: "有线网卡",
  wolNicWifi: "Wi-Fi",
  wolNicOther: "其他网卡",
  wolCheckOk: "已就绪",
  wolCheckWarn: "需要注意",
  wolCheckManual: "需手动确认",
  wolCheckEthernetLabel: "有线网卡与 MAC 地址",
  wolCheckEthernetDesc: "优先通过有线网卡接收和发送 Wake-on-LAN 魔术包。",
  wolCheckWifiLabel: "Wi-Fi 无线网卡",
  wolCheckWifiDesc: "大多数无线网卡与路由器在深度休眠或关机下不支持 WoWLAN，仅作可选项。",
  wolCheckOsLabel: "macOS 系统网络唤醒 (womp)",
  wolCheckOsDesc: "系统睡眠下通常需要接入电源并启用「唤醒以供网络访问」。",
  wolCheckNicDriverLabel: "Windows 网卡驱动 WoL 设置",
  wolCheckNicDriverDesc: "请在设备管理器确认「魔术封包唤醒」与「允许此设备唤醒计算机」已开启。",
  wolCheckFastStartupLabel: "Windows 快速启动",
  wolCheckFastStartupDesc: "关闭「启用快速启动」有助于从关机状态响应 Wake-on-LAN。",
  wolCheckBiosLabel: "主板 BIOS / UEFI 固件设置",
  wolCheckBiosDesc: "固件层（如 Wake on PCI-E / PME / 关闭 ErP 节能）无法自动读取，请人工核对。",
  wolAllowWifiLabel: "将 Wi-Fi (WoWLAN) 作为可选唤醒方式",
  wolBroadcastLabel: "局域网广播地址",
  wolBroadcastHint: "留空时自动检测子网广播与 255.255.255.255；跨子网或特定网卡可填定向广播 IP。",
  wolRetryLabel: "唤醒重试次数与间隔",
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
  overlayWaking: "正在唤醒显示器…",
  overlayWaiting: "等待对端响应…",
};

const enUS: Record<string, string> = {
  shortcutDisabled: "Shortcut listening is off",
  trayDisplay: "Display",
  trayShortcut: "Listen for the global switch shortcut",
  traySources: "Video inputs",
  trayPeerInputUnknown: "Peer input unavailable",
  trayPeerInputUnset: "Peer input not configured",
  trayNoSources: "Choose a display and input in Settings first.",
  trayLoading: "Loading settings…",
  trayLastTarget: "Last switch target",
  traySwitching: "Switching…",
  traySettings: "Open Settings",
  trayQuit: "Quit ScreenSwitch",
  updatesTitle: "Software update",
  updatesCheck: "Check for updates",
  updatesCurrent: "Current version",
  updatesPlatform: "Platform",
  updatesLatest: "Latest version",
  updatesLastCheck: "Last checked",
  updatesUnsupported: "Updates are available in the macOS or Windows desktop app.",
  "updatesState-idle": "No update check yet.",
  "updatesState-checking": "Checking for updates…",
  "updatesState-available": "A new version is ready to download.",
  "updatesState-not-available": "You’re up to date.",
  "updatesState-downloading": "Downloading and verifying the update…",
  "updatesState-downloaded":
    "Download complete and signature verified. Save your work before installing.",
  "updatesState-installing": "Installing the update…",
  "updatesState-completed": "Update installed. Restarting…",
  "updatesError-signature":
    "Signature verification failed; the update was not installed. Check again or contact the maintainer.",
  "updatesError-network":
    "Could not reach the GitHub update feed. Check your connection or confirm a public update is available, then retry.",
  "updatesError-platform": "This release does not have an update for your platform.",
  "updatesError-check": "Could not check for updates. Try again.",
  "updatesError-download": "The download failed. Try again.",
  "updatesError-install":
    "Could not install the update. See details and check write permissions for the app’s location.",
  "updatesError-restart":
    "The update was installed but the app could not restart. Retry or quit and reopen it manually.",
  updatesDetails: "Show error details",
  updatesNotes: "Release notes",
  updatesNoNotes: "No release notes were provided.",
  updatesPublished: "Published",
  updatesInstall: "Install and restart now",
  updatesRestart: "Restart",
  updatesDownload: "Download update",

  brand: "ScreenSwitch",
  windowMinimize: "Minimize",
  windowMaximize: "Maximize",
  windowRestore: "Restore",
  windowClose: "Close window",
  tagline: "One display · two computers · one-click input switching.",

  navSwitch: "Switch",
  navSettings: "Settings",
  navAbout: "About",
  aboutTitle: "About ScreenSwitch",
  aboutSubtitle: "View the app version, release notes, and software updates.",

  switchTitle: "Input Switching",
  switchSubtitle: "Pair ScreenSwitch devices on the same LAN to switch the display input.",
  settingsTitle: "Preferences",
  settingsSubtitle: "Shortcut, startup, language and advanced options.",

  ready: "Ready",
  pending: "Setup needed",
  bridgeUnavailable:
    "No DDC/CI bridge detected. Make sure native dependencies are bundled with the app.",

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

  shareUnsupportedPair:
    "Neither device can supply the input-routing engine. Update ScreenSwitch on both devices.",
  switchUnbound: "No device is paired. Run ScreenSwitch on both computers and pair them first.",
  switchMissingLocal:
    "Switch cancelled: this computer has no input configured. Choose and save its display and input port.",
  switchDeskflowFirewallRequired:
    "Switch cancelled: authorize Deskflow under Permissions → Deskflow firewall on this computer first.",
  switchDeskflowFirewallCheck:
    "Switch cancelled: the local Deskflow firewall is not ready. Recheck it in Permissions before switching.",
  switchPeerDeskflowFirewallRequired:
    "Switch cancelled: authorize Deskflow under Permissions → Deskflow firewall on the paired Windows computer first.",
  switchPeerDeskflowFirewallCheck:
    "Switch cancelled: the Deskflow firewall on the paired Windows computer is not ready. Recheck it in Permissions there.",
  switchMissingPeer:
    "Switch cancelled: the paired computer has no input configured. Save its display and input port in ScreenSwitch on that computer.",
  switchMissingBoth:
    "Switch cancelled: neither computer has an input configured. Save each computer’s own display and input port; no need to pair again.",
  switchOffline:
    "Switch cancelled: the paired computer did not respond. Wake it if asleep; otherwise, make sure both computers are on the same LAN and running the same ScreenSwitch version.",
  switchWolFailed:
    "Switch cancelled: Wake-on-LAN packets were sent, but the paired computer did not come back online. Current display and input routing were kept.",
  switchOfflineMissingLocal:
    "Switch cancelled: this computer has no input configured and the paired computer did not respond, so its input could not be checked.",
  switchLocalWakeFailed:
    "Switch cancelled: the system could not wake this computer’s display output. Wake its display and try again.",
  switchBusy: "The computers are syncing the display. Try switching again in a moment.",
  switchWakeSyncFailed:
    "Could not automatically switch to this computer after wake. Try the switch shortcut or select this computer.",
  switchPeerWakeFailed:
    "Switch cancelled: the other computer did not confirm the display wake request. Wake the other computer, make sure ScreenSwitch is up to date on both, and try again.",
  switchProtocolMismatch:
    "Switch cancelled: the peer’s custom input cannot be translated between protocols. Check both computers’ input protocols and ports.",
  switchSourceConflict:
    "Switch cancelled: both computers are configured for the same input. Check the cables and input settings.",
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
  lanHint:
    "Open the current ScreenSwitch on both computers on the same LAN, select a device, and have the other device accept the request. No input setup is required to pair.",
  lanMe: "This computer",
  lanSearching: "Looking for nearby devices…",
  lanNetworkHint:
    "If no devices appear, check the firewall on both computers and Local Network permission on macOS.",
  lanBound: "Paired device",
  lanNotPaired: "Not paired",
  lanSwitchHint: "Click a device icon to switch the monitor input.",
  lanSavedOnly: "You have unsaved input changes. Switching uses the saved settings.",
  sharingTitle: "Device sharing",
  sharingInput: "Keyboard and mouse sharing",
  reverseMouseScroll: "Reverse mouse wheel on macOS",
  reverseMouseScrollHint:
    "Reverses mouse wheel direction in both directions between this Mac and Windows (compatible with macOS Natural Scrolling and Scroll Reverser). Local mice and trackpads are unchanged.",
  reverseMouseScrollNeedsSharing:
    "Enable keyboard and mouse sharing to change this option. It applies to shared wheel input between this Mac and Windows.",
  macosKeyMap: "macOS key mapping for Windows",
  macosKeyMapHint:
    "Maps Apple keyboard keys to PC equivalents when this Mac controls a Windows computer. Local typing on this Mac is unchanged.",
  macosKeyMapNeedsSharing:
    "Enable keyboard and mouse sharing to change this option. It applies when this Mac sends keyboard input to Windows.",
  macosKeyCommand: "Command (⌘):",
  macosKeyControl: "Control (⌃):",
  macosKeyOption: "Option (⌥):",
  macosKeyDelete: "Delete (⌫):",
  macosKeyTargetNone: "Disabled",
  sharingClipboard: "Clipboard sharing",
  sharingLoading: "Loading sharing settings…",
  sharingClipboardHint:
    "Copy and paste text, web/chat images, and local files across devices. Images paste directly into chat boxes or documents; large files transfer on demand when you press ⌘V / Ctrl+V in any app or folder.",
  permissionTitle: "Permissions & Security",
  permissionSubtitle: "Review and manage required system permissions on this computer.",
  permissionView: "View permissions",
  permissionSettingsHint:
    "Check system access for LAN discovery, input sharing, and clipboard sharing.",
  permissionGranted: "Ready",
  permissionMissing: "Not enabled",
  permissionIneffective: "Not active",
  permissionRestricted: "Restricted by macOS",
  permissionMacFirewallHint:
    "Incoming connections for this app haven't been verified. macOS may ask an administrator to confirm.",
  permissionMacFirewallRestricted:
    "Block all incoming connections is on. App exceptions won't work until that setting is changed in System Settings.",
  permissionMacFirewallSettings: "Open Firewall Settings",
  permissionMacFirewallError:
    "Could not authorize macOS Firewall access. Check the rules under System Settings → Network → Firewall.",
  permissionMacFirewallUnverified:
    "macOS has not confirmed the inbound rule. Check Firewall settings, then recheck.",
  permissionUnknown: "Unverified",
  permissionGrantedTitle: "Ready permissions",
  permissionNeedsAttention: "Some permissions need attention",
  permissionReady: "Required permissions are ready",
  permissionNone: "No permission checks for this platform",
  permissionRecheck: "Recheck",
  permissionChecking: "Checking…",
  permissionCheckFailed: "Could not check permissions. Try again.",
  permissionAutoRecheck:
    "Checks refresh when you return from system settings. Ready items disappear from the sidebar.",
  permissionLocalNetwork: "Local Network",
  permissionLocalNetworkPurpose:
    "Lets ScreenSwitch discover and connect to computers on the same LAN.",
  permissionDeskflowAccessibility: "Deskflow Accessibility",
  permissionDeskflowAccessibilityPurpose:
    "Lets the bundled Deskflow forward keyboard and mouse input.",
  permissionClipboardAccessibility: "ScreenSwitch Accessibility",
  permissionClipboardAccessibilityPurpose:
    "Lets ScreenSwitch replay the paste shortcut to the active app or Finder once remote files are staged.",
  permissionInputMonitoring: "ScreenSwitch Input Monitoring",
  permissionInputMonitoringPurpose:
    "Lets ScreenSwitch detect local keyboard and mouse activity for wake sync and recognize the paste shortcut for on-demand file transfers.",
  permissionOpenGuide: "Open authorization guide",
  permissionGuideError: "Could not open the authorization guide. Try again.",
  permissionFirewallCancelled: "The authorization request was cancelled.",
  permissionFirewallError: "Could not complete the Windows Firewall authorization request.",
  permissionFirewallAddFailed:
    "Windows could not add the firewall rule. See the diagnostic log for the add error.",
  permissionFirewallVerificationFailed:
    "Could not read back and verify the firewall rule. See the diagnostic log for the verification error.",
  permissionFirewallRecheck: "The firewall rules are in place.",
  permissionFirewallAuthorize: "Authorize",
  permissionFirewallWaiting:
    "Waiting for Windows Firewall. If Allow access appears, select your current network type (Public or Private). Only authorize on a trusted LAN.",
  permissionFirewallOpenSettings: "Open Windows Firewall settings",
  permissionFirewallSettingsHint:
    "Access hasn't been confirmed. In Windows Firewall, click Change settings, find deskflow-core.exe, check the box for your current network type (Public or Private), and click OK.",
  permissionFirewallNotEffective:
    "The rule is installed, but Windows did not confirm inbound access. Check for blocking rules or organization policies.",
  permissionFirewallRuntimeUnavailable:
    "Could not prepare bundled Deskflow. No firewall changes were made. Quit and reopen ScreenSwitch, then try again.",
  permissionAppFirewall: "ScreenSwitch firewall",
  permissionAppFirewallPurpose:
    "Lets computers on your trusted LAN discover ScreenSwitch and connect to enabled sharing services.",
  permissionDeskflowFirewall: "Deskflow firewall",
  permissionDeskflowFirewallPurpose:
    "Lets the paired computer connect to the bundled Deskflow input-sharing service.",
  permissionWindowsElevatedInput: "Windows sign-in & admin control",
  permissionWindowsElevatedInputPurpose:
    "Installs a local system service so shared keyboard and mouse input works on the Windows sign-in/lock screen, UAC prompts, Task Manager, and administrator windows.",
  permissionServiceError:
    "Could not install or start the Windows system input service. Confirm the administrator prompt and try again.",
  clipboardPastePreparing: "Preparing to receive files…",
  clipboardPasteReceiving: "Receiving files…",
  clipboardPasteFinalizing: "Files received. Preparing to paste…",
  clipboardPasteCompleted: "Files received.",
  clipboardPasteFailed:
    "Could not paste the files. Check that the peer is online, the files are unchanged and both apps are up to date, then copy and paste again.",
  clipboardPasteReady:
    "Files are ready. Return to the original folder or desktop and press Paste again.",
  sharingDiagnostics: "Diagnostics",
  sharingHint:
    "Keyboard/mouse and clipboard settings sync across paired devices, including when an offline device reconnects.",
  shareVideoOnlyMacPermission:
    "Video switched, but macOS denied Deskflow access. On the Mac, allow the bundled Deskflow.app under System Settings → Privacy & Security → Accessibility, then retry the switch.",
  shareVideoOnlyHandshake:
    "Video switched, but the other computer did not return a valid input-sharing response. Make sure both computers are running the same build, then retry.",
  shareVideoOnly:
    "Video switched, but keyboard and mouse sharing did not connect yet. Retrying automatically in the background.",
  inputShareReconnectingTitle: "Reconnecting keyboard & mouse…",
  inputShareReconnectingDetail:
    "Connection interrupted. Restoring input sharing automatically without switching screens.",
  inputShareRecoveredTitle: "Keyboard & mouse reconnected",
  inputShareRecoveredDetail: "Input control has been restored to this screen.",
  inputShareDisconnected:
    "Keyboard and mouse sharing disconnected. Still retrying in the background—check your LAN connection or use local input.",
  inputAlertFailedTitle: "Keyboard & mouse unavailable",
  sharingDiagHint:
    "Logs are recorded only while diagnostics are enabled. To export both devices’ logs, the paired device must be online and diagnostics must be enabled on both devices.",
  logsExportLocal: "Export local logs",
  logsExportBoth: "Export both devices’ logs",
  logsClear: "Clear logs",
  logsClearConfirm:
    "Delete diagnostics on this device? This won’t remove peer logs or any previous exports.",
  logsClearConfirmButton: "Delete local logs",
  logsClearCancel: "Cancel",
  logsExported: "Diagnostic logs exported.",
  logsCleared: "Local diagnostic logs cleared.",
  logsLocalUnavailable: "Enable diagnostics on this device first.",
  logsPeerUnavailable:
    "Could not export both devices’ logs. Make sure both devices are up to date, online, and have diagnostics enabled.",
  logsExportFailed: "Could not save the logs. Check that the destination is writable.",
  logsClearFailed: "Could not clear local logs.",
  lanUnbind: "Unpair",
  lanUnbindTitle: "Unpair this device?",
  lanUnbindHint:
    "Keyboard and mouse sharing will stop. If the other device is offline, it will unpair when it reconnects.",
  lanOnline: "Online",
  lanOffline: "Offline",
  powerStateSleeping: "Sleeping",
  powerStateHibernating: "Hibernating",
  powerStatePoweredOff: "Powered off",
  powerStateDisconnected: "Disconnected",
  peerWolToggleLabel: "Auto wake with Wake-on-LAN when offline",
  wolCardTitle: "Wake-on-LAN",
  wolRefresh: "Recheck",
  wolApply: "Apply",
  wolWindowsBrief:
    "Supports Wake-on-LAN: sends Magic Packets automatically when switching to a sleeping or offline paired computer (prioritizing wired Ethernet). Reliability depends on BIOS/UEFI, NIC drivers, and Windows power settings; not all sleep, hibernate, or shutdown states can be woken.",
  wolMacBrief:
    "Supports Wake-on-LAN: sends Magic Packets automatically when switching to a sleeping or offline paired computer (prioritizing wired Ethernet). Hardware, docks, and macOS power settings limit remote wake.",
  wolLocalCapabilityLabel: "This computer's WoL readiness",
  wolSupportSupported: "Supported (Ethernet ready)",
  wolSupportConditional: "Conditional",
  wolSupportUnsupported: "Unavailable",
  wolSupportUnknown: "Unknown",
  wolNicEthernet: "Ethernet",
  wolNicWifi: "Wi-Fi",
  wolNicOther: "Other NIC",
  wolCheckOk: "Ready",
  wolCheckWarn: "Check needed",
  wolCheckManual: "Manual check",
  wolCheckEthernetLabel: "Wired Ethernet & MAC address",
  wolCheckEthernetDesc:
    "Prioritized over Wi-Fi for sending and receiving Wake-on-LAN Magic Packets.",
  wolCheckWifiLabel: "Wi-Fi adapter",
  wolCheckWifiDesc:
    "Most Wi-Fi hardware and APs do not stay reachable in sleep or off states; optional only.",
  wolCheckOsLabel: "macOS Wake for Network Access (womp)",
  wolCheckOsDesc:
    "Usually requires AC power and Wake for network access enabled in System Settings.",
  wolCheckNicDriverLabel: "Windows NIC driver WoL & power settings",
  wolCheckNicDriverDesc:
    "Verify Wake on Magic Packet and Allow this device to wake the computer in Device Manager.",
  wolCheckFastStartupLabel: "Windows Fast Startup",
  wolCheckFastStartupDesc:
    "Turning off Fast Startup helps many boards accept Wake-on-LAN after shutdown.",
  wolCheckBiosLabel: "Motherboard BIOS / UEFI wake settings",
  wolCheckBiosDesc:
    "Firmware flags (Wake on PCI-E / PME / disable ErP) cannot be auto-read and must be checked manually.",
  wolAllowWifiLabel: "Allow optional Wi-Fi WoWLAN fallback",
  wolBroadcastLabel: "LAN broadcast address",
  wolBroadcastHint:
    "Auto-detects subnet broadcasts and 255.255.255.255 when empty; enter a subnet broadcast IP if needed.",
  wolRetryLabel: "Wake retries and interval",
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
  overlayWaking: "Waking display…",
  overlayWaiting: "Waiting for the other computer…",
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
