use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};

pub fn platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "windows") {
        "win32"
    } else {
        "unsupported"
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// Native display UUID on macOS; `<device>#<index>` on Windows.
    pub display_id: String,
    #[serde(default)]
    pub ddc_protocol: crate::ddc::ProtocolChoice,
    /// Detected protocol used when `ddc_protocol` is `Auto`.
    #[serde(default)]
    pub ddc_auto_protocol: crate::ddc::InputProtocol,
    pub local_input: Option<u16>,
    pub peer_input: Option<u16>,
    // Some("") preserves explicit custom mode even when the code is a preset.
    #[serde(default)]
    pub local_input_label: Option<String>,
    #[serde(default)]
    pub peer_input_label: Option<String>,
    pub shortcut: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            display_id: String::new(),
            ddc_protocol: crate::ddc::ProtocolChoice::Auto,
            ddc_auto_protocol: crate::ddc::InputProtocol::Standard,
            local_input: None,
            peer_input: None,
            local_input_label: None,
            peer_input_label: None,
            shortcut: "Cmd+Shift+ArrowRight".into(),
        }
    }
}

impl Config {
    pub fn input_protocol(&self) -> crate::ddc::InputProtocol {
        self.ddc_protocol.resolve(self.ddc_auto_protocol)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.display_id.is_empty()
                && self.display_id.len() <= 512
                && !self.display_id.chars().any(|c| c == '\n' || c == '\r'),
            "请先选择一台显示器"
        );
        ensure!(self.local_input.is_some(), "请设置本机输入源");
        ensure!(self.peer_input.is_some(), "请设置对端输入源");
        ensure!(self.local_input != self.peer_input, "两端输入源不能相同");
        for label in [&self.local_input_label, &self.peer_input_label]
            .into_iter()
            .flatten()
        {
            ensure!(
                label.chars().count() <= 64 && !label.chars().any(char::is_control),
                "输入源标签无效（最多 64 个字符）"
            );
        }
        ensure!(
            self.input_protocol().supported(platform()),
            "当前系统暂不支持 input-alt，请选择标准输入控制"
        );
        ensure!(
            !self.shortcut.trim().is_empty()
                && self.shortcut.len() <= 64
                && !self.shortcut.chars().any(char::is_whitespace),
            "快捷键格式无效"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Config;
    use serde_json::json;

    #[test]
    fn reads_existing_settings_and_round_trips_custom_labels() {
        let mut config: Config = serde_json::from_value(json!({
            "displayId": "display1", "localInput": 17, "peerInput": 15,
            "shortcut": "Cmd+Shift+ArrowRight"
        }))
        .unwrap();
        assert_eq!(config.local_input_label, None);
        assert_eq!(config.peer_input_label, None);
        config.local_input_label = Some("工作电脑".into());
        config.peer_input_label = Some(String::new());
        config.validate().unwrap();
        assert_eq!(
            config,
            serde_json::from_value(serde_json::to_value(&config).unwrap()).unwrap()
        );
    }
}
