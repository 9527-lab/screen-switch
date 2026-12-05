use crate::{ddc::InputProtocol, model::platform};
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::Mutex,
};

pub struct Platform {
    pub resources: PathBuf,
    windows: Mutex<Option<WindowsHelper>>,
}

struct WindowsHelper {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    sequence: u64,
}

impl Platform {
    pub fn new(resources: PathBuf) -> Self {
        Self {
            resources,
            windows: Mutex::new(None),
        }
    }

    /// Run a native DDC helper and return its trimmed stdout.
    pub async fn run(&self, file: PathBuf, args: &[String]) -> Result<String> {
        let tool = file
            .file_name()
            .unwrap_or(file.as_os_str())
            .to_string_lossy();
        let invocation = format!("{tool} {}", args.join(" ")).trim().to_owned();
        let mut cmd = Command::new(file);
        cmd.args(args).kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        let output = tokio::time::timeout(Duration::from_secs(7), cmd.output())
            .await
            .with_context(|| format!("原生调用超时：{invocation}"))?
            .map_err(|error| anyhow::anyhow!("无法启动原生工具：{invocation}；{error}"))?;
        ensure!(
            output.status.success(),
            "原生调用失败：{invocation}；退出状态={}；stderr={}；stdout={}",
            output.status,
            native_output_detail(&output.stderr),
            native_output_detail(&output.stdout),
        );
        ensure!(output.stdout.len() <= 1024 * 1024, "原生返回数据过大");
        Ok(String::from_utf8(output.stdout)?.trim().into())
    }

    /// Talk to the long-lived Windows PowerShell bridge over JSON-lines.
    async fn win(&self, action: &str, payload: Value) -> Result<Value> {
        let mut guard = self.windows.lock().await;
        if guard.is_none() {
            let mut command = Command::new("powershell.exe");
            command
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(self.resources.join("native/monitor.ps1"))
                .args(["-Action", "serve"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            #[cfg(windows)]
            command.creation_flags(0x08000000);
            let mut child = command.spawn()?;
            let input = child.stdin.take().context("无原生输入通道")?;
            let output = BufReader::new(child.stdout.take().context("无原生输出通道")?);
            *guard = Some(WindowsHelper {
                child,
                input,
                output,
                sequence: 0,
            });
        }
        let helper = guard.as_mut().unwrap();
        helper.sequence += 1;
        let id = helper.sequence;
        let mut request = payload;
        request["id"] = serde_json::json!(id);
        request["action"] = action.into();
        let result = async {
            helper
                .input
                .write_all(format!("{request}\n").as_bytes())
                .await?;
            let mut line = String::new();
            helper.output.read_line(&mut line).await?;
            ensure!(line.len() <= 1024 * 1024, "原生返回数据过大");
            let reply: Value = serde_json::from_str(&line)?;
            ensure!(reply["id"] == id, "原生响应序号不匹配");
            if let Some(error) = reply["error"].as_str() {
                bail!(
                    "原生调用失败：Windows 操作={action}；{}",
                    native_output_detail(error.as_bytes())
                )
            }
            Ok(reply["result"].clone())
        };
        let deadline = if action == "get" {
            Duration::from_millis(2500)
        } else {
            Duration::from_secs(8)
        };
        match tokio::time::timeout(deadline, result).await {
            Ok(Ok(v)) => Ok(v),
            r => {
                if let Some(mut h) = guard.take() {
                    let _ = h.child.kill().await;
                }
                match r {
                    Ok(Err(e)) => Err(e),
                    _ => bail!("原生桥超时，已清理"),
                }
            }
        }
    }

    pub(crate) fn mac_ddc_helper(&self) -> PathBuf {
        self.resources.join(if cfg!(target_arch = "x86_64") {
            "native/bin/x86_64/intel-ddc"
        } else {
            "native/bin/arm64/m1ddc"
        })
    }

    pub async fn available(&self) -> bool {
        match platform() {
            "darwin" => self.mac_ddc_helper().is_file(),
            "win32" => self.resources.join("native/monitor.ps1").is_file(),
            _ => false,
        }
    }

    /// List displays with a best-effort current input read (standard protocol).
    pub async fn list(&self) -> Result<Value> {
        if platform() == "win32" {
            return Ok(self.win("list", serde_json::json!({})).await?);
        }
        ensure!(platform() == "darwin", "当前系统不支持 DDC/CI");
        let text = self
            .run(self.mac_ddc_helper(), &["display".into(), "list".into()])
            .await?;
        Ok(parse_mac_displays(&text).into())
    }

    /// List displays and read current input using the configured protocol.
    pub async fn list_for(&self, config: &crate::model::Config) -> Result<Value> {
        if platform() == "win32" {
            let v = self.win("list", serde_json::json!({})).await?;
            return Ok(v);
        }
        let text = self
            .run(self.mac_ddc_helper(), &["display".into(), "list".into()])
            .await?;
        let mut monitors = parse_mac_displays(&text);
        for monitor in &mut monitors {
            let id = monitor["id"].as_str().unwrap().to_owned();
            let protocol = config.input_protocol();
            if let Ok(Ok(value)) = tokio::time::timeout(
                Duration::from_millis(2500),
                self.run(
                    self.mac_ddc_helper(),
                    &[
                        "display".into(),
                        id,
                        "get".into(),
                        protocol.command().into(),
                    ],
                ),
            )
            .await
            {
                if let Some(value) = parse_input(&value) {
                    monitor["currentInput"] = value.into();
                    monitor["readable"] = true.into();
                }
            }
        }
        Ok(monitors.into())
    }

    pub async fn input_with_protocol(
        &self,
        id: &str,
        value: u16,
        protocol: InputProtocol,
    ) -> Result<()> {
        ensure!(
            protocol.supported(platform()),
            "当前系统暂不支持 input-alt，请选择标准输入控制"
        );
        ensure!(
            !id.is_empty() && !id.contains(['\n', '\r', '\0']),
            "显示器标识无效"
        );
        if platform() == "win32" {
            self.win("set", serde_json::json!({"monitorId": id, "value": value}))
                .await?;
        } else {
            self.run(
                self.mac_ddc_helper(),
                &[
                    "display".into(),
                    id.into(),
                    "set".into(),
                    protocol.command().into(),
                    value.to_string(),
                ],
            )
            .await?;
        }
        Ok(())
    }

    pub async fn current_input_with_protocol(
        &self,
        id: &str,
        protocol: InputProtocol,
    ) -> Result<Option<u16>> {
        ensure!(
            protocol.supported(platform()),
            "当前系统暂不支持读取 input-alt"
        );
        ensure!(
            !id.is_empty() && !id.contains(['\n', '\r', '\0']),
            "显示器标识无效"
        );
        if platform() == "win32" {
            let value = self
                .win("get", serde_json::json!({"monitorId": id}))
                .await?;
            return Ok(value.as_u64().and_then(|v| u16::try_from(v).ok()));
        }
        ensure!(platform() == "darwin", "当前系统不支持 DDC/CI");
        let output = tokio::time::timeout(
            Duration::from_millis(2500),
            self.run(
                self.mac_ddc_helper(),
                &[
                    "display".into(),
                    id.into(),
                    "get".into(),
                    protocol.command().into(),
                ],
            ),
        )
        .await
        .context("读取显示器输入源超时")??;
        Ok(parse_input(&output))
    }

    pub async fn close(&self) {
        if let Some(mut h) = self.windows.lock().await.take() {
            let _ = h.child.kill().await;
        }
    }
}

fn native_output_detail(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let detail: String = text.trim().chars().take(700).collect();
    if detail.is_empty() {
        "未提供输出".into()
    } else {
        detail
    }
}

fn parse_mac_displays(output: &str) -> Vec<Value> {
    let regex = regex::Regex::new(r"(?m)^\[(\d+)\][ \t]*(.*?)\s*\(([A-Fa-f0-9-]{36})\)[ \t]*$")
        .expect("static display regex");
    regex
        .captures_iter(output)
        .map(|m| {
            serde_json::json!({
                "id": &m[3],
                "identity": m[3].to_ascii_lowercase(),
                "name": m[2].trim(),
                "readable": false
            })
        })
        .collect()
}

fn parse_input(output: &str) -> Option<u16> {
    let value = output.trim();
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}
