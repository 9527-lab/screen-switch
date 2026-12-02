//! Deskflow Adapter —— 配置生成部分。
//!
//! Deskflow Core 通过 `--settings <file>` 读取一个 QSettings INI 文件；
//! Server 模式的 `screens/links/options` 拓扑则单独放在一个 Synergy 配置文件中。
//! 本模块只负责「生成正确的配置文件」，进程管理 / 热路由 / 日志收集在后续阶段接入。

pub const DEFAULT_PORT: u16 = 24800;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    pub fn as_str(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
            Side::Top => "top",
            Side::Bottom => "bottom",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub from: String,
    pub side: Side,
    pub to: String,
}

/// 经典 Synergy 拓扑：`screens` / `links` / `options`。
#[derive(Clone, Debug, Default)]
pub struct ServerConfig {
    pub screens: Vec<String>,
    pub links: Vec<Link>,
    pub options: Vec<String>,
}

impl ServerConfig {
    /// 渲染成 Deskflow 可读的 Server 配置文件。
    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str("section: screens\n");
        for screen in &self.screens {
            out.push_str(&format!("    {}:\n", screen));
        }
        out.push_str("end\n\n");

        out.push_str("section: links\n");
        for link in &self.links {
            out.push_str(&format!(
                "    {}:\n        {} = {}\n",
                link.from,
                link.side.as_str(),
                link.to
            ));
        }
        out.push_str("end\n");

        if !self.options.is_empty() {
            out.push_str("\nsection: options\n");
            for option in &self.options {
                out.push_str(&format!("    {}\n", option));
            }
            out.push_str("end\n");
        }
        out
    }
}

/// 把一组设备排成水平直线拓扑（左/右相邻相连）。
///
/// 这是「显示跟随式」路由的基础拓扑：所有设备都是对等的 Server，
/// 热切换通过 Core IPC 的 `switchToScreen` 驱动，而不依赖鼠标撞屏幕边缘。
pub fn linear_layout(screens: &[String]) -> ServerConfig {
    let mut links = Vec::new();
    for pair in screens.windows(2) {
        links.push(Link {
            from: pair[0].clone(),
            side: Side::Right,
            to: pair[1].clone(),
        });
        links.push(Link {
            from: pair[1].clone(),
            side: Side::Left,
            to: pair[0].clone(),
        });
    }
    ServerConfig {
        screens: screens.to_vec(),
        links,
        options: vec![],
    }
}

/// 渲染 QSettings INI 文件（`--settings` 使用的格式）。
///
/// 键使用 `section/key` 形式（如 `core/port`），与 Deskflow 的 `Settings` 键一致。
pub fn render_qsettings(pairs: &[(&str, &str)]) -> String {
    use std::collections::BTreeMap;

    let mut sections: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for (key, value) in pairs {
        match key.split_once('/') {
            Some((section, k)) => sections.entry(section).or_default().push((k, value)),
            None => sections.entry("").or_default().push((key, value)),
        }
    }

    let mut out = String::new();
    for (section, entries) in sections {
        out.push_str(&format!("[{}]\n", section));
        for (k, v) in entries {
            out.push_str(&format!("{}={}\n", k, v));
        }
        out.push('\n');
    }
    out.trim_end().to_string() + "\n"
}

/// 生成 Server 模式的 QSettings 内容。
pub fn server_settings(computer_name: &str, config_file: &str, cert_file: &str) -> String {
    render_qsettings(&[
        ("core/computerName", computer_name),
        ("core/port", &DEFAULT_PORT.to_string()),
        ("server/externalConfig", "true"),
        ("server/externalConfigFile", config_file),
        ("security/tlsEnabled", "true"),
        ("security/checkPeerFingerprints", "true"),
        ("security/certificate", cert_file),
    ])
}

/// 生成 Client 模式的 QSettings 内容（`remote_hosts` 逗号分隔）。
pub fn client_settings(remote_hosts: &[&str], cert_file: &str) -> String {
    render_qsettings(&[
        ("client/remoteHost", &remote_hosts.join(",")),
        ("core/port", &DEFAULT_PORT.to_string()),
        ("security/tlsEnabled", "true"),
        ("security/checkPeerFingerprints", "true"),
        ("security/certificate", cert_file),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_linear_layout_links_are_bidirectional() {
        let screens = vec!["A".to_string(), "B".to_string()];
        let cfg = linear_layout(&screens);
        let rendered = cfg.render();
        assert!(rendered.contains("section: screens"));
        assert!(rendered.contains("A:"));
        assert!(rendered.contains("B:"));
        assert!(rendered.contains("right = B"));
        assert!(rendered.contains("left = A"));
    }

    #[test]
    fn render_qsettings_groups_by_section() {
        let s = render_qsettings(&[
            ("core/port", "24800"),
            ("core/computerName", "Mac"),
            ("client/remoteHost", "a,b"),
        ]);
        assert!(s.contains("[core]\n"));
        assert!(s.contains("port=24800"));
        assert!(s.contains("computerName=Mac"));
        assert!(s.contains("[client]\n"));
        assert!(s.contains("remoteHost=a,b"));
    }

    #[test]
    fn server_settings_contains_tls_and_config_path() {
        let s = server_settings("Mac", "/tmp/screens.conf", "/tmp/cert.pem");
        assert!(s.contains("computerName=Mac"));
        assert!(s.contains("externalConfig=true"));
        assert!(s.contains("externalConfigFile=/tmp/screens.conf"));
        assert!(s.contains("tlsEnabled=true"));
    }

    #[test]
    fn client_settings_joins_hosts() {
        let s = client_settings(&["192.168.1.10", "192.168.1.11"], "/tmp/cert.pem");
        assert!(s.contains("remoteHost=192.168.1.10,192.168.1.11"));
        assert!(s.contains("tlsEnabled=true"));
    }
}
