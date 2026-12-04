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

fn default_shortcut() -> String {
    if cfg!(target_os = "windows") {
        "Ctrl+Shift+ArrowRight".into()
    } else {
        "Cmd+Shift+ArrowRight".into()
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
    // Some("") preserves explicit custom mode even when the code is a preset.
    #[serde(default)]
    pub local_input_label: Option<String>,
    #[serde(default = "default_shortcut")]
    pub shortcut: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            display_id: String::new(),
            ddc_protocol: crate::ddc::ProtocolChoice::Auto,
            ddc_auto_protocol: crate::ddc::InputProtocol::Standard,
            local_input: None,
            local_input_label: None,
            shortcut: default_shortcut(),
        }
    }
}

impl Config {
    pub fn input_protocol(&self) -> crate::ddc::InputProtocol {
        self.ddc_protocol.resolve(self.ddc_auto_protocol)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            (self.local_input.is_none() || !self.display_id.is_empty())
                && self.display_id.len() <= 512
                && !self.display_id.chars().any(|c| c == '\n' || c == '\r'),
            "请先选择一台显示器"
        );
        if let Some(label) = &self.local_input_label {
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
    fn missing_shortcut_uses_the_platform_default() {
        let config: Config = serde_json::from_value(json!({"displayId": "display1"})).unwrap();
        let expected = if cfg!(target_os = "windows") {
            "Ctrl+Shift+ArrowRight"
        } else {
            "Cmd+Shift+ArrowRight"
        };
        assert_eq!(config.shortcut, expected);
        assert_eq!(Config::default().shortcut, expected);
    }

    #[test]
    fn reads_existing_settings_and_round_trips_custom_labels() {
        let mut config: Config = serde_json::from_value(json!({
            "displayId": "display1", "localInput": 17, "peerInput": 15,
            "shortcut": "Cmd+Shift+ArrowRight"
        }))
        .unwrap();
        assert_eq!(config.shortcut, "Cmd+Shift+ArrowRight");
        assert_eq!(config.local_input_label, None);
        config.local_input_label = Some("工作电脑".into());
        config.validate().unwrap();
        assert_eq!(
            config,
            serde_json::from_value(serde_json::to_value(&config).unwrap()).unwrap()
        );
    }
}
