//! 开发诊断模式。
//!
//! 安全要求：正式发布版本默认不启用诊断模式，不提供远程调试入口。
//! 本地结构化日志通过 `diagnostic` Cargo feature 隔离；未开启时 `init` 为空操作。
//! 日志只记录事件类型 / 设备 ID / 延迟 / 路由目标 / 错误原因，
//! **不记录**按键内容、剪贴板正文、文件正文、私钥等敏感信息。

use std::path::Path;

#[cfg(feature = "diagnostic")]
mod imp {
    use std::path::Path;

    use anyhow::Context;
    use tracing_appender::non_blocking::WorkerGuard;
    use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

    /// 持有 `tracing-appender` 的 flush guard，drop 时刷新剩余日志。
    pub struct DiagnosticGuard(#[allow(dead_code)] WorkerGuard);

    pub fn init(log_dir: &Path, level: &str) -> anyhow::Result<DiagnosticGuard> {
        std::fs::create_dir_all(log_dir).with_context(|| "创建日志目录失败")?;
        let file_appender = tracing_appender::rolling::daily(log_dir, "screenswitch.jsonl");
        let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);

        let filter = tracing_subscriber::EnvFilter::try_new(level)
            .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));

        tracing_subscriber::registry()
            .with(filter)
            .with(
                tracing_subscriber::fmt::layer()
                    .json()
                    .with_writer(non_blocking)
                    .with_ansi(false),
            )
            .try_init()
            .context("初始化 tracing 订阅器失败")?;

        Ok(DiagnosticGuard(guard))
    }
}

#[cfg(not(feature = "diagnostic"))]
mod imp {
    use std::path::Path;

    /// 空实现，确保关闭 diagnostic feature 时发布包零诊断开销。
    pub struct DiagnosticGuard;

    pub fn init(_log_dir: &Path, _level: &str) -> anyhow::Result<DiagnosticGuard> {
        Ok(DiagnosticGuard)
    }
}

pub use imp::DiagnosticGuard;

/// 初始化本地结构化诊断日志。
pub fn init(log_dir: &Path, level: &str) -> anyhow::Result<DiagnosticGuard> {
    imp::init(log_dir, level)
}
