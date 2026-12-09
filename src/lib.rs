pub mod config;
pub mod install;
pub mod mcp;
pub mod metrics;
pub mod render;
pub mod runtime;
pub mod snapshot;
pub mod style;
pub mod widgets;

pub type Result<T> = std::result::Result<T, String>;

pub fn now() -> Result<i64> {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| format!("系统时间早于 UNIX epoch: {e}"))?
        .as_secs();
    i64::try_from(seconds).map_err(|e| format!("系统时间无法表示: {e}"))
}
