//! 显示跟随式键鼠路由核心状态机。
//!
//! 产品语义：无论键盘鼠标物理连接在哪台设备，输入最终都应作用于
//! 显示器当前正在显示的那台设备。本模块只负责「路由决策 + 仲裁」，
//! 不直接触碰输入事件，键鼠事件始终由 Deskflow 原生链路处理。
//!
//! 关键约束：
//! - 来源设备 == 显示目标  → 本地直通（不经过网络转发）
//! - 来源设备 != 显示目标  → 转发到显示目标
//! - 通过 `route_epoch` 拒绝过期的路由决策 / 旧事件
//! - 同一时刻只允许一个授权输入来源持有租约，防止重复注入

use serde::{Deserialize, Serialize};

pub type DeviceId = String;

/// 一次输入事件应该走哪条链路。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RouteAction {
    /// 本地直通：不通过网络转发。
    LocalBypass,
    /// 转发到远端显示目标。
    Forward,
}

/// 当前路由的整体状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RouteStatus {
    /// 输入与显示都在本机，直接处理。
    Local,
    /// 输入正在转发给远端显示目标。
    Forwarding,
    /// 正在切换显示目标，路由处于过渡期。
    Switching,
    /// 无法确认真实状态（例如 DDC 写入成功但读不到实际输入源）。
    Uncertain,
    /// 路由失败。
    Failed,
}

/// 可序列化的路由状态快照，供前端 / 诊断导出。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputRouteState {
    pub local_device_id: DeviceId,
    pub input_source_device_id: DeviceId,
    pub current_display_device_id: DeviceId,
    pub route_epoch: u64,
    pub transition_id: String,
    pub status: RouteStatus,
}

/// 决定一次来源为 `input_source_device_id`、显示器当前显示
/// `display_device_id` 的输入应当走哪条链路。
pub fn resolve_action(input_source_device_id: &str, display_device_id: &str) -> RouteAction {
    if input_source_device_id == display_device_id {
        RouteAction::LocalBypass
    } else {
        RouteAction::Forward
    }
}

/// 输入路由仲裁器：管理 epoch、切换过渡、租约。
///
/// 所有字段的修改都经过明确的方法，保证状态不会漂移。
#[derive(Clone, Debug)]
pub struct RouteArbiter {
    local: DeviceId,
    input_source: DeviceId,
    display_target: DeviceId,
    epoch: u64,
    transition_id: String,
    status: RouteStatus,
    lease_holder: Option<DeviceId>,
}

impl RouteArbiter {
    pub fn new(local: impl Into<DeviceId>) -> Self {
        let local = local.into();
        Self {
            local: local.clone(),
            input_source: local.clone(),
            display_target: local,
            epoch: 0,
            transition_id: "init".to_string(),
            status: RouteStatus::Local,
            lease_holder: None,
        }
    }

    pub fn local_device_id(&self) -> &str {
        &self.local
    }

    pub fn input_source_device_id(&self) -> &str {
        &self.input_source
    }

    pub fn display_target_device_id(&self) -> &str {
        &self.display_target
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn transition_id(&self) -> &str {
        &self.transition_id
    }

    pub fn status(&self) -> RouteStatus {
        self.status
    }

    /// 当前应该采取的动作。
    pub fn action(&self) -> RouteAction {
        resolve_action(&self.input_source, &self.display_target)
    }

    /// 标记输入来源设备。切换输入来源时必须释放旧租约（旧设备上按键状态会被清空）。
    pub fn set_input_source(&mut self, source: impl Into<DeviceId>) {
        let source = source.into();
        if source != self.input_source {
            self.release_lease();
        }
        self.input_source = source;
    }

    /// 开始把显示切换到 `target`。递增 epoch，使旧路由 / 旧事件全部过期。
    pub fn begin_switch(&mut self, target: impl Into<DeviceId>) -> u64 {
        let target = target.into();
        self.epoch = self.epoch.wrapping_add(1);
        self.transition_id = format!("t-{:x}", self.epoch);
        self.display_target = target;
        self.status = RouteStatus::Switching;
        self.release_lease();
        self.epoch
    }

    /// 确认一次切换的结果。
    ///
    /// - `confirmed` 为 true 表示已确认显示器真实切换成功。
    /// - 若只是 DDC 写入成功但无法读取实际输入源，应传入 `None`，进入 `Uncertain`。
    pub fn complete_switch(&mut self, confirmed: Option<bool>) {
        self.status = match confirmed {
            Some(true) => {
                if self.display_target == self.local {
                    RouteStatus::Local
                } else {
                    RouteStatus::Forwarding
                }
            }
            Some(false) => RouteStatus::Failed,
            None => RouteStatus::Uncertain,
        };
    }

    /// 是否接受携带 `epoch` 的事件。过期 epoch 的输入必须被丢弃，避免旧事件覆盖新路由。
    pub fn accepts_epoch(&self, epoch: u64) -> bool {
        epoch == self.epoch
    }

    /// 尝试让 `device` 获取输入租约。同一时刻只允许一个授权输入来源。
    pub fn acquire_lease(&mut self, device: &str) -> bool {
        match &self.lease_holder {
            Some(holder) if holder == device => true,
            Some(_) => false,
            None => {
                self.lease_holder = Some(device.to_string());
                true
            }
        }
    }

    /// 释放 `device` 持有的租约（若它正是持有者）。
    pub fn release_lease(&mut self) {
        self.lease_holder = None;
    }

    pub fn lease_holder(&self) -> Option<&str> {
        self.lease_holder.as_deref()
    }

    pub fn snapshot(&self) -> InputRouteState {
        InputRouteState {
            local_device_id: self.local.clone(),
            input_source_device_id: self.input_source.clone(),
            current_display_device_id: self.display_target.clone(),
            route_epoch: self.epoch,
            transition_id: self.transition_id.clone(),
            status: self.status,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_bypass_when_source_equals_display() {
        assert_eq!(resolve_action("A", "A"), RouteAction::LocalBypass);
    }

    #[test]
    fn forward_when_source_differs_from_display() {
        assert_eq!(resolve_action("A", "B"), RouteAction::Forward);
        assert_eq!(resolve_action("B", "A"), RouteAction::Forward);
    }

    #[test]
    fn epoch_rejects_stale_events() {
        let mut r = RouteArbiter::new("A");
        let e0 = r.epoch();
        r.begin_switch("B");
        assert_ne!(r.epoch(), e0);
        assert!(r.accepts_epoch(r.epoch()));
        assert!(!r.accepts_epoch(e0));
    }

    #[test]
    fn switch_transitions_status() {
        let mut r = RouteArbiter::new("A");
        assert_eq!(r.status(), RouteStatus::Local);
        r.begin_switch("B");
        assert_eq!(r.status(), RouteStatus::Switching);
        assert_eq!(r.action(), RouteAction::Forward);
        r.complete_switch(Some(true));
        assert_eq!(r.status(), RouteStatus::Forwarding);
    }

    #[test]
    fn uncertain_when_display_state_unreadable() {
        let mut r = RouteArbiter::new("A");
        r.begin_switch("B");
        r.complete_switch(None);
        assert_eq!(r.status(), RouteStatus::Uncertain);
    }

    #[test]
    fn failed_when_switch_confirmed_failed() {
        let mut r = RouteArbiter::new("A");
        r.begin_switch("B");
        r.complete_switch(Some(false));
        assert_eq!(r.status(), RouteStatus::Failed);
    }

    #[test]
    fn lease_is_exclusive_and_released_on_source_change() {
        let mut r = RouteArbiter::new("A");
        assert!(r.acquire_lease("A"));
        assert!(!r.acquire_lease("B"));
        r.set_input_source("B");
        assert_eq!(r.lease_holder(), None);
    }
}
