use crate::{Result, config::visible_text};
use serde::Deserialize;
use serde_json::Value;
use std::path::Path;

#[derive(Debug, Deserialize, Clone)]
pub struct Snapshot {
    pub app: App,
    pub thread: Thread,
    pub account: Option<Account>,
}
#[derive(Debug, Deserialize, Clone)]
pub struct Account {
    pub rate_limits: Option<Vec<RateLimit>>,
}
#[derive(Debug, Deserialize, Clone)]
pub struct RateLimit {
    pub limit_id: String,
    pub primary_limit: Option<RateLimitWindow>,
    pub secondary_limit: Option<RateLimitWindow>,
}
#[derive(Debug, Deserialize, Clone)]
pub struct RateLimitWindow {
    pub used_percent: f64,
    pub window_minutes: Option<i64>,
    pub resets_at: Option<i64>,
}
#[derive(Debug, Deserialize, Clone)]
pub struct App {
    pub cli_version: String,
}
#[derive(Debug, Deserialize, Clone)]
pub struct Thread {
    pub id: String,
    pub name: Option<String>,
    pub agent: Agent,
    pub model: Model,
    pub workspace: Workspace,
    pub usage: Usage,
}
#[derive(Debug, Deserialize, Clone)]
pub struct Agent {
    pub state: String,
}
#[derive(Debug, Deserialize, Clone)]
pub struct Model {
    pub display_name: String,
    pub reasoning_level: Option<String>,
    pub service_tier: Option<String>,
    pub service_tier_display_name: Option<String>,
}
impl Model {
    pub fn fast_suffix(&self) -> Option<&'static str> {
        match self.service_tier.as_deref() {
            Some("fast" | "priority") => Some("fast"),
            Some("normal" | "default") => None,
            _ => Some("fast?"),
        }
    }
}
#[derive(Debug, Deserialize, Clone)]
pub struct Workspace {
    pub cwd: String,
}
#[derive(Debug, Deserialize, Clone)]
pub struct Usage {
    pub context: Context,
    pub total: Option<Total>,
}
#[derive(Debug, Deserialize, Clone)]
pub struct Context {
    pub context_window_size: Option<u64>,
    pub used_tokens: Option<u64>,
    pub used_percentage: Option<f64>,
}
#[derive(Debug, Deserialize, Clone)]
pub struct Total {
    pub total_input_tokens: u64,
    pub cache_read_input_tokens: u64,
}

impl Snapshot {
    /// Account-wide Codex quota; the seven-day window can occupy either slot.
    pub fn weekly_window(&self) -> Result<Option<&RateLimitWindow>> {
        let Some(limits) = self.account.as_ref().and_then(|a| a.rate_limits.as_ref()) else {
            return Ok(None);
        };
        let mut codex_limits = limits.iter().filter(|limit| limit.limit_id == "codex");
        let Some(limit) = codex_limits.next() else {
            return Ok(None);
        };
        if codex_limits.next().is_some() {
            return Err("账户快照含多个 limit_id=codex，无法唯一确定 weekly 额度".into());
        }
        let mut weekly = None;
        for window in [&limit.primary_limit, &limit.secondary_limit]
            .into_iter()
            .flatten()
        {
            if window.window_minutes.is_some_and(|minutes| minutes <= 0) {
                return Err("codex 额度的 window_minutes 必须为正数或未提供".into());
            }
            if window.window_minutes != Some(7 * 24 * 60) {
                continue;
            }
            if weekly.is_some() {
                return Err("codex 同时报告两个七天额度窗口，无法唯一确定 weekly 额度".into());
            }
            if !window.used_percent.is_finite() || window.used_percent < 0.0 {
                return Err("weekly used_percent 必须为非负有限数值，未修正异常数据".into());
            }
            if window.resets_at.is_some_and(|timestamp| timestamp <= 0) {
                return Err("weekly resets_at 必须为正的 UNIX 时间或未提供".into());
            }
            weekly = Some(window);
        }
        Ok(weekly)
    }

    pub fn parse(value: Value) -> Result<Self> {
        let state: Self =
            serde_json::from_value(value).map_err(|e| format!("Codex 快照格式错误: {e}"))?;
        let t = &state.thread;
        for (s, label) in [
            (&t.id, "thread.id"),
            (&t.workspace.cwd, "thread.workspace.cwd"),
            (&t.model.display_name, "thread.model.display_name"),
        ] {
            visible_text(s, label)?;
            if s.is_empty() {
                return Err(format!("{label} 不能为空"));
            }
        }
        if t.id.contains(['/', '\\']) || t.id == "." || t.id == ".." {
            return Err("thread.id 不能是文件路径".into());
        }
        if !Path::new(&t.workspace.cwd).is_absolute() {
            return Err("thread.workspace.cwd 必须为绝对路径".into());
        }
        if let Some(name) = &t.name {
            visible_text(name, "thread.name")?;
        }
        if let Some(reasoning) = &t.model.reasoning_level {
            visible_text(reasoning, "thread.model.reasoning_level")?;
        }
        for (value, label) in [
            (&t.model.service_tier, "thread.model.service_tier"),
            (
                &t.model.service_tier_display_name,
                "thread.model.service_tier_display_name",
            ),
        ] {
            if let Some(value) = value {
                visible_text(value, label)?;
                if value.trim().is_empty() {
                    return Err(format!("{label} 已提供但为空，不能用于判断 Fast 状态"));
                }
            }
        }
        let context = &t.usage.context;
        if context
            .used_percentage
            .is_some_and(|n| !n.is_finite() || !(0.0..=100.0).contains(&n))
        {
            return Err("context.used_percentage 必须为 0..100，未将异常值截断".into());
        }
        if context.context_window_size == Some(0) {
            return Err("context.context_window_size 不能为 0".into());
        }
        if let Some(total) = &t.usage.total
            && total.cache_read_input_tokens > total.total_input_tokens
        {
            return Err(
                "cache_read_input_tokens 超过 total_input_tokens，无法计算缓存命中率".into(),
            );
        }
        let version = state
            .app
            .cli_version
            .split(['.', '-'])
            .take(3)
            .map(str::parse::<u32>)
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| format!("无法识别 Codex 版本 {:?}", state.app.cli_version))?;
        if version.len() != 3 || (version[0] == 0 && version[1] < 171) {
            return Err("原生状态栏要求 Codex CLI 0.171.0 或更新版本".into());
        }
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn data() -> Value {
        serde_json::from_str(include_str!("../examples/snapshot.json")).unwrap()
    }
    #[test]
    fn rejects_wrong_types_and_impossible_cache() {
        let mut d = data();
        d["thread"]["usage"]["total"]["cache_read_input_tokens"] = 999999999_u64.into();
        assert!(Snapshot::parse(d).unwrap_err().contains("超过"));
        let mut d = data();
        d["thread"]["usage"]["context"]["used_percentage"] = "25".into();
        assert!(Snapshot::parse(d).is_err());
        let mut d = data();
        d["thread"]["usage"]["context"]["used_percentage"] = 101.into();
        assert!(Snapshot::parse(d).is_err());
    }
}
