// Apply ScreenSwitch's reproducible patch set to the pinned Deskflow revision.
// Every edit must match its upstream context exactly once, so a changed
// upstream revision fails loudly instead of producing a half-patched engine.
import { readFileSync, writeFileSync, copyFileSync } from "node:fs";
import { join } from "node:path";
import { fromRoot } from "../lib/project.mjs";

/** Repository files whose contents define the patched engine. */
export const PATCH_INPUTS = [
  "scripts/engine/patch.mjs",
  "native/deskflow/primary-entry.h",
  "native/deskflow/primary-route.h",
  "native/deskflow/receiver-route.h",
];

export function patchEngine(source) {
  const edit = (name, before, after) => {
    const file = join(source, name);
    const text = readFileSync(file, "utf8");
    if (text.split(before).length !== 2)
      throw new Error(`Pinned engine patch context changed: ${name}`);
    writeFileSync(file, text.replace(before, after));
  };
  // Ask from the actual signed executable, without starting Qt, an event tap,
  // or a Deskflow session. TCC permission for ScreenSwitch is not equivalent.
  edit(
    "src/apps/deskflow-core/deskflow-core.cpp",
    "#include <QThread>",
    `#include <QThread>
#if defined(Q_OS_MACOS)
#include <ApplicationServices/ApplicationServices.h>
#include <cstdio>
#endif
#if defined(Q_OS_WIN)
#include <QHostAddress>
#include <QTcpServer>
#endif
#if defined(Q_OS_MACOS) || defined(Q_OS_WIN)
#include <cstring>
#endif`,
  );
  const entry = "int main(int argc, char **argv)\n{";
  edit(
    "src/apps/deskflow-core/deskflow-core.cpp",
    entry,
    `${entry}
#if defined(Q_OS_MACOS)
  if (argc == 2 && std::strcmp(argv[1], "--screenswitch-accessibility-status") == 0) {
    std::puts(AXIsProcessTrusted() ? "granted" : "missing");
    return 0;
  }
#endif`,
  );
  edit(
    "src/apps/deskflow-core/deskflow-core.cpp",
    "  ArchMiscWindows::setInstanceWin32(GetModuleHandle(nullptr));",
    `  // Listen from the exact image Windows will authorize. Never start a
  // Deskflow session, accept a peer, install hooks or access the clipboard.
  if (argc == 4 && std::strcmp(argv[1], "--screenswitch-firewall-probe") == 0) {
    QCoreApplication probe(argc, argv);
    const QHostAddress address(QString::fromLatin1(argv[2]));
    bool validPort = false;
    const quint16 port = QString::fromLatin1(argv[3]).toUShort(&validPort);
    if (address.protocol() != QAbstractSocket::IPv4Protocol || !validPort) return 2;
    QTcpServer socket;
    if (!socket.listen(address, port)) {
      QTextStream(stderr) << socket.errorString() << Qt::endl;
      return 1;
    }
    QTextStream(stdout) << socket.serverPort() << Qt::endl;
    // Without an event loop no incoming connection is accepted or processed.
    QThread::sleep(25);
    return 0;
  }
  ArchMiscWindows::setInstanceWin32(GetModuleHandle(nullptr));`,
  );
  for (const [file, target] of [
    ["primary-entry.h", "DdcPrimaryEntry.h"],
    ["primary-route.h", "DdcPrimaryRoute.h"],
  ])
    copyFileSync(fromRoot("native/deskflow", file), join(source, "src/lib/server", target));
  copyFileSync(
    fromRoot("native/deskflow/receiver-route.h"),
    join(source, "src/lib/platform/DdcReceiverRoute.h"),
  );
  // ScreenSwitch has its own opt-in clipboard protocol. An upstream client
  // otherwise clears the OS clipboard on connect even when sharing is off.
  for (const method of [
    "void Computer::setClipboard(ClipboardID id, const IClipboard *clipboard)",
    "void Computer::grabClipboard(ClipboardID id)",
    "bool Computer::getClipboard(ClipboardID id, IClipboard *clipboard) const",
  ]) {
    const body = `${method}\n{`;
    const result = method.startsWith("bool") ? " false" : "";
    edit(
      "src/lib/deskflow/Computer.cpp",
      body,
      `${body}\n  if (qEnvironmentVariableIsSet("SCREENSWITCH_ROUTE_DIR")) return${result};`,
    );
  }
  edit(
    "src/lib/server/Server.cpp",
    '#include "server/PrimaryClient.h"',
    '#include "server/PrimaryClient.h"\n#include "server/DdcPrimaryRoute.h"',
  );
  edit(
    "src/lib/server/Server.cpp",
    "  assert(dst != nullptr);\n\n  int32_t dx;\n  int32_t dy;\n  int32_t dw;\n  int32_t dh;\n  dst->getShape(dx, dy, dw, dh);",
    `  assert(dst != nullptr);

  int32_t dx;
  int32_t dy;
  int32_t dw;
  int32_t dh;
  dst->getShape(dx, dy, dw, dh);
  // Map before both the transition record and the single native entry warp.
  if (dst == m_primaryClient && m_active != dst &&
      ddcMapPrimaryEntry(getName(m_active), dx, dy, dw, dh, x, y)) {
    LOG_INFO("ddc primary entry mapped");
  }`,
  );
  edit(
    "src/lib/server/Server.cpp",
    "    m_primaryClient->getCursorCenter(m_x, m_y);",
    `    m_primaryClient->getCursorCenter(m_x, m_y);
    int32_t ax, ay, aw, ah;
    m_primaryClient->getShape(ax, ay, aw, ah);
    ddcMapPrimaryEntry(getName(client), ax, ay, aw, ah, m_x, m_y, true);`,
  );
  edit(
    "src/lib/server/Server.h",
    "  ClientList m_clients;",
    "  ClientList m_clients;\n  mutable std::map<BaseClientProxy *, OptionsList> m_ddcSentOptions;",
  );
  edit(
    "src/lib/server/Server.cpp",
    "  m_clients.erase(getName(client));",
    "  m_ddcSentOptions.erase(client);\n  m_clients.erase(getName(client));",
  );
  edit(
    "src/lib/server/Server.cpp",
    "  // send the options\n  client->resetOptions();",
    `  // Edge-only layout reloads do not change input/heartbeat options. Avoid
  // reinitializing the receiver and its keepalive timers on every crossing.
  const auto previous = m_ddcSentOptions.find(client);
  if (previous != m_ddcSentOptions.end() && previous->second == optionsList) return;
  m_ddcSentOptions[client] = optionsList;
  // send the options
  client->resetOptions();`,
  );
  // A private file mailbox; the event-loop thread owns m_active and m_clients.
  // No new network listener or injection of synthetic hotkeys is needed.
  edit(
    "src/lib/server/Server.h",
    "  ClientList m_clients;",
    `  ClientList m_clients;
  void handleScreenSwitchRoute();
  EventQueueTimer *m_screenSwitchRouteTimer = nullptr;
  std::string m_screenSwitchRouteRequest;`,
  );
  edit(
    "src/lib/server/Server.cpp",
    "#include <cmath>",
    `#include <QByteArray>
#include <QFile>
#include <QSaveFile>
#include <QString>
#ifdef __APPLE__
#include <unistd.h>
#endif
#include <cmath>`,
  );
  edit(
    "src/lib/server/Server.cpp",
    "Server::~Server()\n{",
    `void Server::handleScreenSwitchRoute()
{
#ifdef __APPLE__
  const int owner = qEnvironmentVariableIntValue("SCREENSWITCH_PARENT_PID");
  if (owner > 0 && owner != getppid()) {
    m_events->addEvent(Event(EventTypes::Quit));
    return;
  }
#endif
  const auto base = QString::fromLocal8Bit(qgetenv("SCREENSWITCH_ROUTE_DIR"));
  QFile file(base + QStringLiteral("/route"));
  if (!file.open(QIODevice::ReadOnly) || file.size() > 96)
    return;
  const auto payload = file.readAll();
  if (payload.toStdString() == m_screenSwitchRouteRequest)
    return;
  m_screenSwitchRouteRequest = payload.toStdString();
  const auto parts = payload.split(' ');
  if (parts.size() != 2 || parts[0].size() != 32 || m_clients.size() != 2)
    return;
  const auto target = m_clients.find(parts[1].toStdString());
  if (target == m_clients.end())
    return;
  if (m_active != target->second)
    jumpToComputer(target->second);
  if (m_active == target->second) {
    QSaveFile ack(base + QStringLiteral("/route-result"));
    if (ack.open(QIODevice::WriteOnly) && ack.write(payload) == payload.size())
      ack.commit();
  }
}

Server::~Server()
{
  if (m_screenSwitchRouteTimer != nullptr) {
    m_events->removeHandler(EventTypes::Timer, &m_screenSwitchRouteTimer);
    m_events->deleteTimer(m_screenSwitchRouteTimer);
  }`,
  );
  edit(
    "src/lib/server/Server.cpp",
    "  // add connection",
    `  if (!qgetenv("SCREENSWITCH_ROUTE_DIR").isEmpty()) {
    m_screenSwitchRouteTimer = m_events->newTimer(0.05, &m_screenSwitchRouteTimer);
    m_events->addHandler(EventTypes::Timer, &m_screenSwitchRouteTimer, [this](const auto &) {
      handleScreenSwitchRoute();
    });
  }

  // add connection`,
  );
  for (const method of ["enter", "leave"]) {
    edit(
      "src/lib/platform/OSXComputer.mm",
      `void OSXComputer::${method}()\n{`,
      `void OSXComputer::${method}()
{
  // Primary cursor capture must follow the queued warp on the same thread.
  // Secondary entry retains upstream ordering for keys and button resets.
  if (m_isPrimary && m_eventTapRunLoop && CFRunLoopGetCurrent() != m_eventTapRunLoop) {
    CFRunLoopPerformBlock(m_eventTapRunLoop, kCFRunLoopDefaultMode, ^{
      ${method}();
    });
    CFRunLoopWakeUp(m_eventTapRunLoop);
    return;
  }
  m_ddcMoveRemX = 0.0;
  m_ddcMoveRemY = 0.0;
  m_ddcWheelRemX = 0.0;
  m_ddcWheelRemY = 0.0;`,
    );
  }
  edit(
    "src/lib/platform/OSXComputer.mm",
    "void OSXComputer::disable()\n{\n  showCursor();",
    "void OSXComputer::disable()\n{",
  );
  edit(
    "src/lib/server/Server.cpp",
    "    // cut over\n    m_active = dst;",
    `    // cut over
    m_active = dst;
    ddcUpdateRemotePointerScale(dst == m_primaryClient ? 0 : dw, dst == m_primaryClient ? 0 : dh);`,
  );
  edit(
    "src/lib/server/Server.cpp",
    "  // update the mouse coordinates\n  if (client == m_active) {\n    m_x = x;\n    m_y = y;\n  }",
    `  // update the mouse coordinates
  if (client == m_active) {
    m_x = x;
    m_y = y;
  }
  if (m_active != nullptr && m_active != m_primaryClient) {
    int32_t rx, ry, rw, rh;
    m_active->getShape(rx, ry, rw, rh);
    ddcUpdateRemotePointerScale(rw, rh);
  }`,
  );
  patchMacReceiver(edit);
  edit(
    "src/lib/platform/OSXComputer.mm",
    "  if (m_eventTapThread.joinable()) {\n    m_eventTapThread.join();\n  }",
    `  if (m_eventTapThread.joinable()) {
    m_eventTapThread.join();
  }
  // A queued leave may have run while stopping the tap. Restore capture only
  // after joining it, so quit cannot leave physical input detached.
  showCursor();
  if (m_isPrimary) CGAssociateMouseAndMouseCursorPosition(true);`,
  );
  edit(
    "src/lib/server/ClientProxy1_3.cpp",
    "    // reset alarm\n    resetHeartbeatTimer();",
    '    LOG_INFO("ddc transport heartbeat received");\n    // reset alarm\n    resetHeartbeatTimer();',
  );
  edit(
    "src/lib/server/ClientProxy1_3.cpp",
    "  ProtocolUtil::writef(getStream(), kMsgCKeepAlive);",
    '  ProtocolUtil::writef(getStream(), kMsgCKeepAlive);\n  LOG_INFO("ddc transport heartbeat queued");',
  );
  // Optionally map macOS Delete (kKeyBackSpace) to Windows Delete when forwarding
  // to a remote computer. Keep local primary input untouched.
  for (const signature of [
    `void Server::onKeyDown(KeyID id, KeyModifierMask mask, KeyButton button, const std::string &lang, const char *computers)\n{\n  LOG_VERBOSE("onKeyDown id=%d mask=0x%04x button=0x%04x lang=%s", id, mask, button, lang.c_str());\n  assert(m_active != nullptr);`,
    `void Server::onKeyUp(KeyID id, KeyModifierMask mask, KeyButton button, const char *computers)\n{\n  LOG_VERBOSE("onKeyUp id=%d mask=0x%04x button=0x%04x", id, mask, button);\n  assert(m_active != nullptr);`,
    `void Server::onKeyRepeat(KeyID id, KeyModifierMask mask, int32_t count, KeyButton button, const std::string &lang)\n{\n  LOG(\n      (CLOG_VERBOSE "onKeyRepeat id=%d mask=0x%04x count=%d button=0x%04x lang=\\"%s\\"", id, mask, count, button,\n       lang.c_str())\n  );\n  assert(m_active != nullptr);`,
  ]) {
    edit(
      "src/lib/server/Server.cpp",
      signature,
      `${signature}
  if (m_active != m_primaryClient && id == kKeyBackSpace &&
      qEnvironmentVariableIsSet("SCREENSWITCH_BACKSPACE_TO_DELETE")) {
    id = kKeyDelete;
  }`,
    );
  }
}

function patchMacReceiver(edit) {
  edit(
    "src/lib/platform/OSXComputer.mm",
    '#include "platform/OSXClipboard.h"',
    '#include "platform/OSXClipboard.h"\n#include "platform/DdcReceiverRoute.h"\n#include "server/DdcPrimaryEntry.h"\n#include <QtCore/qglobal.h>\n#include <algorithm>',
  );
  edit(
    "src/lib/platform/OSXComputer.h",
    "#include <bitset>",
    "#include <array>\n#include <mutex>\n#include <bitset>",
  );
  edit(
    "src/lib/platform/OSXComputer.h",
    "  bool m_cursorHidden;",
    `  bool m_cursorHidden;
  std::mutex m_ddcCursorMutex;
  std::array<int32_t, 4> m_ddcReceiverShape{};
  EventQueueTimer *m_ddcRouteTimer = nullptr;
  double m_ddcMoveRemX = 0.0;
  double m_ddcMoveRemY = 0.0;
  mutable double m_ddcWheelRemX = 0.0;
  mutable double m_ddcWheelRemY = 0.0;
  void handleScrollWheelEvent(CGEventRef event);
  void refreshDdcReceiverShape(bool notify);`,
  );
  edit(
    "src/lib/platform/OSXComputer.mm",
    "  w = m_w;\n  h = m_h;\n}",
    `  w = m_w;
  h = m_h;
  if (!m_isPrimary && m_ddcReceiverShape[2] > 0) {
    x = m_ddcReceiverShape[0]; y = m_ddcReceiverShape[1];
    w = m_ddcReceiverShape[2]; h = m_ddcReceiverShape[3];
  }
}

void OSXComputer::refreshDdcReceiverShape(bool notify)
{
  if (m_isPrimary) return;
  const auto next = ddcReceiverShape(m_x, m_y, m_w, m_h);
  if (next == m_ddcReceiverShape) return;
  m_ddcReceiverShape = next;
  // Synchronize the actual pointer and the coordinates in the info update.
  // Old packets in flight are clamped by fakeMouseMove until the peer ACKs.
  if (notify && m_isOnComputer) {
    int32_t x, y;
    getCursorPos(x, y);
    fakeMouseMove(x, y);
  }
  LOG_INFO("ddc receiver shape: %d,%d %dx%d", next[0], next[1], next[2], next[3]);
  if (notify) sendEvent(EventTypes::ComputerShapeChanged);
}`,
  );
  edit(
    "src/lib/platform/OSXComputer.mm",
    "  x = mouse.x;\n  y = mouse.y;\n  m_cursorPosValid = true;",
    `  x = mouse.x;
  y = mouse.y;
  if (!m_isPrimary && m_ddcReceiverShape[2] > 0) {
    const auto &b = m_ddcReceiverShape;
    x = std::clamp(x, b[0], b[0] + b[2] - 1);
    y = std::clamp(y, b[1], b[1] + b[3] - 1);
  }
  m_cursorPosValid = true;`,
  );
  edit(
    "src/lib/platform/OSXComputer.mm",
    "void OSXComputer::fakeMouseMove(int32_t x, int32_t y)\n{",
    `void OSXComputer::fakeMouseMove(int32_t x, int32_t y)
{
  if (!m_isPrimary && m_ddcReceiverShape[2] > 0) {
    const auto &b = m_ddcReceiverShape;
    x = std::clamp(x, b[0], b[0] + b[2] - 1);
    y = std::clamp(y, b[1], b[1] + b[3] - 1);
  }`,
  );
  edit(
    "src/lib/platform/OSXComputer.mm",
    "void OSXComputer::enable()\n{",
    `void OSXComputer::enable()
{
  if (!m_isPrimary && !qgetenv("DESKFLOW_DDC_RECEIVER_ROUTE").isEmpty()) {
    // Ready before the first screen-info exchange from any server.
    refreshDdcReceiverShape(false);
    m_ddcRouteTimer = m_events->newTimer(0.1, nullptr);
    m_events->addHandler(EventTypes::Timer, m_ddcRouteTimer,
                        [this](const auto &) { refreshDdcReceiverShape(true); });
  }`,
  );
  edit(
    "src/lib/platform/OSXComputer.mm",
    "  if (m_axTimer != nullptr) {",
    `  if (m_ddcRouteTimer != nullptr) {
    m_events->removeHandler(EventTypes::Timer, m_ddcRouteTimer);
    m_events->deleteTimer(m_ddcRouteTimer);
    m_ddcRouteTimer = nullptr;
  }
  m_ddcReceiverShape = {};
  if (m_axTimer != nullptr) {`,
  );
  edit(
    "src/lib/platform/OSXComputer.mm",
    "  delete[] displays;\n  // We want to notify the peer computer",
    "  delete[] displays;\n  refreshDdcReceiverShape(false);\n  // We want to notify the peer computer",
  );
  // The receiver only observes pointer activity to restore its cursor. A
  // read-only tap does not consume or modify local pointer events.
  edit(
    "src/lib/platform/OSXComputer.mm",
    `    m_eventTapPort = CGEventTapCreate(
        kCGHIDEventTap, kCGHeadInsertEventTap, kCGEventTapOptionDefault, kCGEventMaskForAllEvents,
        handleCGInputEventSecondary, this
    );`,
    `    constexpr CGEventMask pointerActivity = CGEventMaskBit(kCGEventMouseMoved) |
        CGEventMaskBit(kCGEventLeftMouseDragged) | CGEventMaskBit(kCGEventRightMouseDragged) |
        CGEventMaskBit(kCGEventOtherMouseDragged) | CGEventMaskBit(kCGEventLeftMouseDown) |
        CGEventMaskBit(kCGEventRightMouseDown) | CGEventMaskBit(kCGEventOtherMouseDown);
    m_eventTapPort = CGEventTapCreate(
        kCGHIDEventTap, kCGTailAppendEventTap, kCGEventTapOptionListenOnly, pointerActivity,
        handleCGInputEventSecondary, this
    );`,
  );
  const receiverSource = "src/lib/platform/OSXComputer.mm";
  // Restrict the suppression policy to Deskflow's own synthesized pointer
  // events. The receiver must not suppress a real local mouse (including its
  // wheel) during a remote drag, or change the legacy global filters.
  edit(
    "src/lib/platform/OSXComputer.h",
    "  EventQueueTimer *m_ddcRouteTimer = nullptr;",
    "  EventQueueTimer *m_ddcRouteTimer = nullptr;\n  CGEventSourceRef m_ddcPointerSource = nullptr;",
  );
  edit(
    receiverSource,
    "  // watch the clipboard\n",
    `  if (!m_isPrimary) {
    m_ddcPointerSource = CGEventSourceCreate(kCGEventSourceStatePrivate);
    if (m_ddcPointerSource) {
      CGEventSourceSetLocalEventsSuppressionInterval(m_ddcPointerSource, 0.0);
      for (auto state : {kCGEventSuppressionStateSuppressionInterval, kCGEventSuppressionStateRemoteMouseDrag})
        CGEventSourceSetLocalEventsFilterDuringSuppressionState(m_ddcPointerSource, kCGEventFilterMaskPermitAllEvents, state);
    }
  }
  // watch the clipboard
`,
  );
  edit(
    receiverSource,
    "  m_ddcReceiverShape = {};",
    `  m_ddcReceiverShape = {};
  if (m_ddcPointerSource) {
    CFRelease(m_ddcPointerSource);
    m_ddcPointerSource = nullptr;
  }`,
  );
  edit(receiverSource, "void avoidSupression();\n", "");
  edit(receiverSource, "\n    avoidSupression();\n", "");
  edit(
    receiverSource,
    `void avoidSupression()
{
  // avoid suppression of local hardware events
  // stkamp@users.sourceforge.net
  CGSetLocalEventsFilterDuringSupressionState(
      kCGEventFilterMaskPermitAllEvents, kCGEventSupressionStateSupressionInterval
  );
  CGSetLocalEventsFilterDuringSupressionState(
      (kCGEventFilterMaskPermitLocalKeyboardEvents | kCGEventFilterMaskPermitSystemDefinedEvents),
      kCGEventSupressionStateRemoteMouseDrag
  );
}

`,
    "",
  );
  for (const button of ["button", "index"]) {
    edit(
      receiverSource,
      `  CGEventRef event = CGEventCreateMouseEvent(nullptr, type, pos, static_cast<CGMouseButton>(${button}));`,
      `  CGEventRef event = CGEventCreateMouseEvent(m_ddcPointerSource, type, pos, static_cast<CGMouseButton>(${button}));
  if (!event) return;`,
    );
  }
  for (const [method, hidden] of [
    ["showCursor", false],
    ["hideCursor", true],
  ]) {
    edit(
      "src/lib/platform/OSXComputer.mm",
      `void OSXComputer::${method}()\n{`,
      `void OSXComputer::${method}()
{
  std::lock_guard<std::mutex> lock(m_ddcCursorMutex);
  // Balance our own hide/show requests, including local hardware recovery.
  if (!m_isPrimary && m_cursorHidden == ${hidden}) return;`,
    );
    edit(
      "src/lib/platform/OSXComputer.mm",
      `  m_cursorHidden = ${hidden};`,
      `  m_cursorHidden = ${hidden};
  if (!m_isPrimary) LOG_INFO("ddc receiver cursor ${hidden ? "hidden" : "shown"}");`,
    );
    edit(
      receiverSource,
      `  // appears to fix "mouse randomly not ${hidden ? "hiding" : "showing"}" bug
  CGAssociateMouseAndMouseCursorPosition(true);`,
      "  // Only the primary can detach the local cursor.\n  if (m_isPrimary) CGAssociateMouseAndMouseCursorPosition(true);",
    );
  }
  edit(
    "src/lib/platform/OSXComputer.mm",
    `  // this fix is really screwing with the correct show/hide behavior. it
  // should be tested better before reintroducing.
  return event;

  OSXComputer *computer = (OSXComputer *)refcon;
  if (computer->m_cursorHidden && type == kCGEventMouseMoved) {

    CGPoint pos = CGEventGetLocation(event);
    if (pos.x != computer->m_xCenter || pos.y != computer->m_yCenter) {

      LOG_DEBUG("show cursor on secondary, type=%d pos=%d,%d", type, pos.x, pos.y);
      computer->showCursor();
    }
  }
  return event;`,
    `  (void)proxy;
  OSXComputer *computer = (OSXComputer *)refcon;
  if (type == kCGEventTapDisabledByTimeout) {
    CGEventTapEnable(computer->m_eventTapPort, true);
    LOG_INFO("ddc receiver event tap re-enabled");
    return event;
  }
  // Hardware events have no source process. Engine/helper/application input
  // has a PID and must never make a cursor visible after a remote leave.
  switch (type) {
  case kCGEventMouseMoved:
  case kCGEventLeftMouseDragged:
  case kCGEventRightMouseDragged:
  case kCGEventOtherMouseDragged:
  case kCGEventLeftMouseDown:
  case kCGEventRightMouseDown:
  case kCGEventOtherMouseDown:
    if (CGEventGetIntegerValueField(event, kCGEventSourceUnixProcessID) == 0)
      computer->showCursor();
    break;
  default:
    break;
  }
  return event;`,
  );
  // Preserve fractional Retina trackpad deltas and scale to physical remote
  // resolution; distinguish 120 Hz continuous trackpad gestures from discrete wheel clicks.
  edit(
    receiverSource,
    `    int32_t dx = (int32_t)CGEventGetIntegerValueField(event, kCGMouseEventDeltaX);
    int32_t dy = (int32_t)CGEventGetIntegerValueField(event, kCGMouseEventDeltaY);`,
    `    const double scale = deskflow_ddc::g_remotePointerScale.load(std::memory_order_relaxed);
    const int32_t dx = deskflow_ddc::consumeScaledDelta(
        CGEventGetDoubleValueField(event, kCGMouseEventDeltaX), scale, m_ddcMoveRemX);
    const int32_t dy = deskflow_ddc::consumeScaledDelta(
        CGEventGetDoubleValueField(event, kCGMouseEventDeltaY), scale, m_ddcMoveRemY);`,
  );
  edit(
    receiverSource,
    "bool OSXComputer::onMouseWheel(int32_t xDelta, int32_t yDelta) const",
    `void OSXComputer::handleScrollWheelEvent(CGEventRef event)
{
  if (CGEventGetIntegerValueField(event, kCGScrollWheelEventIsContinuous) != 0) {
    if (CGEventGetIntegerValueField(event, kCGScrollWheelEventScrollPhase) == kCGScrollPhaseBegan) {
      m_ddcWheelRemX = 0.0;
      m_ddcWheelRemY = 0.0;
    }
    const int32_t xDelta = deskflow_ddc::consumeScaledDelta(
        -CGEventGetDoubleValueField(event, kCGScrollWheelEventPointDeltaAxis2), 1.5, m_ddcWheelRemX);
    const int32_t yDelta = deskflow_ddc::consumeScaledDelta(
        CGEventGetDoubleValueField(event, kCGScrollWheelEventPointDeltaAxis1), 1.5, m_ddcWheelRemY);
    if (xDelta != 0 || yDelta != 0) {
      onMouseWheel(xDelta, yDelta);
    }
    return;
  }
  int32_t xDelta = mapScrollWheelToDeskflow(
      static_cast<int32_t>(CGEventGetIntegerValueField(event, kCGScrollWheelEventDeltaAxis2)));
  int32_t yDelta = mapScrollWheelToDeskflow(
      static_cast<int32_t>(CGEventGetIntegerValueField(event, kCGScrollWheelEventDeltaAxis1)));
  if (qEnvironmentVariableIsSet("SCREENSWITCH_REVERSE_MAC_WHEEL")) {
    xDelta = -xDelta;
    yDelta = -yDelta;
  }
  if (xDelta != 0 || yDelta != 0) {
    onMouseWheel(xDelta, yDelta);
  }
}

bool OSXComputer::onMouseWheel(int32_t xDelta, int32_t yDelta) const`,
  );
  edit(
    receiverSource,
    `  case kCGEventScrollWheel:
    computer->onMouseWheel(
        computer->mapScrollWheelToDeskflow(CGEventGetIntegerValueField(event, kCGScrollWheelEventDeltaAxis2)),
        computer->mapScrollWheelToDeskflow(CGEventGetIntegerValueField(event, kCGScrollWheelEventDeltaAxis1))
    );
    break;`,
    `  case kCGEventScrollWheel:
    computer->handleScrollWheelEvent(event);
    break;`,
  );
}
