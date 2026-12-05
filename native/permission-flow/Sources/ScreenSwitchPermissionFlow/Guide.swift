import AppKit
import PermissionFlow

@MainActor
private final class GuideSession {
    let id: UInt64
    let controller: PermissionFlowController
    weak var panel: NSPanel?

    init(id: UInt64, controller: PermissionFlowController, panel: NSPanel?) {
        self.id = id
        self.controller = controller
        self.panel = panel
    }
}

@MainActor
private var session: GuideSession?

// Called synchronously from the Tauri main thread. Use a new controller for
// each target; otherwise PermissionFlow merges old drag candidates into it.
@_cdecl("screenswitch_show_permission_guide")
@MainActor
func showPermissionGuide(
    _ id: UInt64,
    _ inputMonitoring: Bool,
    _ appPath: UnsafePointer<CChar>,
    _ locale: UnsafePointer<CChar>
) {
    let appURL = URL(fileURLWithPath: String(cString: appPath), isDirectory: true)
    session?.controller.closePanel()
    let guide = PermissionFlow.makeController(configuration: .init(
        requiredAppURLs: [appURL],
        localeIdentifier: String(cString: locale)
    ))
    // PermissionFlow creates the panel synchronously, but does not expose its
    // visibility. Track only the newly created panel via AppKit so a manual
    // dismissal stops the watcher, without relying on a title or private API.
    let previous = Set(NSApp.windows.map { ObjectIdentifier($0) })
    guide.authorize(pane: inputMonitoring ? .inputMonitoring : .accessibility)
    let panel = NSApp.windows.lazy.compactMap { $0 as? NSPanel }.first {
        !previous.contains(ObjectIdentifier($0))
    }
    session = GuideSession(id: id, controller: guide, panel: panel)
}

@_cdecl("screenswitch_permission_guide_is_open")
@MainActor
func permissionGuideIsOpen(_ id: UInt64) -> Bool {
    guard let session, session.id == id else { return false }
    return session.panel?.isVisible == true
}

// Return 0 for an old or dismissed guide, 1 if it was closed, and 2 when the
// app should also take focus back from System Settings. Never quit Settings
// or steal focus from another app (including a system authentication dialog).
@_cdecl("screenswitch_finish_permission_guide")
@MainActor
func finishPermissionGuide(_ id: UInt64) -> UInt8 {
    guard let current = session, permissionGuideIsOpen(id) else { return 0 }
    let settingsIsFrontmost = NSWorkspace.shared.frontmostApplication?.bundleIdentifier
        == "com.apple.systempreferences"
    current.controller.closePanel()
    session = nil
    return settingsIsFrontmost ? 2 : 1
}
