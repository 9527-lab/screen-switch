import Foundation
import PermissionFlow

@MainActor
private var controller: PermissionFlowController?

// Called synchronously from the Tauri main thread. Use a new controller for
// each target; otherwise PermissionFlow merges old drag candidates into it.
@_cdecl("screenswitch_show_permission_guide")
@MainActor
func showPermissionGuide(
    _ inputMonitoring: Bool,
    _ appPath: UnsafePointer<CChar>,
    _ locale: UnsafePointer<CChar>
) {
    let appURL = URL(fileURLWithPath: String(cString: appPath), isDirectory: true)
    controller?.closePanel()
    let guide = PermissionFlow.makeController(configuration: .init(
        requiredAppURLs: [appURL],
        localeIdentifier: String(cString: locale)
    ))
    controller = guide
    guide.authorize(pane: inputMonitoring ? .inputMonitoring : .accessibility)
}
