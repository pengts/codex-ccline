use crate::style::{BarGlyphs, Color, Edges, FillStyle, GlyphTier, SkinKind, Theme, palette};
use crate::widgets::{Coloring, WidgetKind};
use crate::{Result, metrics};
use serde::Deserialize;
use std::path::Path;

pub const DEFAULT: &str = include_str!("../config.toml");

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    pub preset: String,
    pub palette: String,
    pub skin: SkinKind,
    pub fill: FillStyle,
    pub glyphs: GlyphTier,
    pub color_depth: String,
    pub separator: String,
    pub powerline: Edges,
    pub layout: Layout,
    pub git: Git,
    pub update: Update,
    pub line: Vec<Line>,
    pub subagent: Option<Subagent>,
}

impl Config {
    pub fn check_host(&self, version: &str) -> Result<()> {
        let v = semver::Version::parse(version).map_err(|e| format!("Codex 版本无效: {e}"))?;
        if self.compact() && v < semver::Version::new(0, 174, 0) {
            return Err(
                "compact 两行多列布局需要 Codex >=0.174.0 的 col/maxLines 支持；未自动切换布局"
                    .into(),
            );
        }
        let right = self.line.iter().any(|l| !l.right.is_empty())
            || self
                .subagent
                .as_ref()
                .filter(|s| s.enabled && s.display == SubagentDisplay::Rows)
                .is_some_and(|s| !s.right.is_empty());
        if v < semver::Version::new(0, 174, 0)
            && (right || matches!(self.skin, SkinKind::Pill | SkinKind::Powerline))
        {
            return Err("自动右对齐及 pill/powerline 原生绘制需要 Codex >=0.174.0；0.171–0.173 支持 plain/bracket 左侧多行".into());
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub width: String,
    pub padding: String,
    pub reserve: u16,
    #[serde(default = "default_rows")]
    pub max_rows: usize,
}
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Git {
    pub cache_ms: u64,
    #[serde(default = "default_git_timeout")]
    pub timeout_ms: u64,
}
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Update {
    pub check: bool,
    pub interval_hours: u32,
}
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub left: Vec<Item>,
    pub right: Vec<Item>,
}

fn default_rows() -> usize {
    3
}
fn default_git_timeout() -> u64 {
    2000
}
fn default_refresh() -> u64 {
    2000
}
fn enabled() -> bool {
    true
}
fn default_columns() -> usize {
    3
}
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Subagent {
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(default = "default_refresh")]
    pub refresh_ms: u64,
    #[serde(default)]
    pub show_completed: bool,
    #[serde(default)]
    pub display: SubagentDisplay,
    #[serde(default = "default_columns")]
    pub compact_columns: usize,
    pub left: Vec<Item>,
    #[serde(default)]
    pub right: Vec<Item>,
}

#[derive(Debug, Default, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum SubagentDisplay {
    #[default]
    Rows,
    Summary,
    Compact,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(untagged)]
pub enum Item {
    Name(String),
    Config(ItemConfig),
}

#[derive(Debug, Default, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct ItemConfig {
    pub metric: String,
    pub icon: Option<String>,
    pub icon_color: Option<String>,
    pub color: Option<String>,
    pub fg: Option<String>,
    pub widget: Option<WidgetKind>,
    pub bar: Option<BarGlyphs>,
    pub cells: Option<u8>,
    pub format: Option<String>,
    pub levels: Option<Vec<(f64, String)>>,
    pub coloring: Option<Coloring>,
    pub options: Option<DirOptions>,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct DirOptions {
    pub style: String,
}

impl Item {
    pub fn config(&self) -> ItemConfig {
        match self {
            Self::Name(name) => ItemConfig {
                metric: name.clone(),
                ..ItemConfig::default()
            },
            Self::Config(item) => item.clone(),
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self> {
        let cfg: Self = toml::from_str(text).map_err(|e| format!("配置解析失败: {e}"))?;
        if cfg.version != 2 || cfg.preset != "cometix" {
            return Err("配置格式要求 version=2、preset=cometix".into());
        }
        if palette::builtin(&cfg.palette).is_none() {
            return Err(format!("未知配色 {:?}", cfg.palette));
        }
        if matches!(cfg.skin, SkinKind::Pill | SkinKind::Powerline) && cfg.glyphs != GlyphTier::Nerd
        {
            return Err("pill/powerline 需要 glyphs=nerd 和 Nerd Font；不会静默更换皮肤".into());
        }
        if cfg.layout.width != "auto" || cfg.layout.padding != "auto" || cfg.layout.reserve != 0 {
            return Err(
                "原生 Codex 负责窗口布局；请使用 width=auto、padding=auto、reserve=0".into(),
            );
        }
        if !matches!(
            cfg.color_depth.as_str(),
            "auto" | "16" | "256" | "truecolor" | "none"
        ) {
            return Err(format!("不支持 color_depth={:?}", cfg.color_depth));
        }
        if !(250..=60_000).contains(&cfg.git.cache_ms) {
            return Err("git.cache_ms 必须在 250..60000 毫秒之间".into());
        }
        if !(250..=30_000).contains(&cfg.git.timeout_ms) {
            return Err("git.timeout_ms 必须在 250..30000 毫秒之间".into());
        }
        if cfg.update.interval_hours == 0 {
            return Err("update.interval_hours 必须大于 0".into());
        }
        if cfg.update.check && !cfg.uses("update") {
            return Err("update.check=true 时请在主状态行 left/right 中加入 update 字段，以显示结果和检查错误".into());
        }
        if !(1..=8).contains(&cfg.layout.max_rows) {
            return Err("layout.max_rows 必须为 1..8；最终高度由 Codex 限制".into());
        }
        if cfg.line.is_empty() || cfg.line.len() > cfg.layout.max_rows {
            return Err("主状态行数量必须为 1..layout.max_rows".into());
        }
        let mut groups: Vec<(&Line, bool)> = cfg.line.iter().map(|l| (l, false)).collect();
        let subline;
        if let Some(sub) = &cfg.subagent {
            if !(500..=60_000).contains(&sub.refresh_ms) {
                return Err("subagent.refresh_ms 必须为 500..60000".into());
            }
            if sub.enabled && cfg.line.len() >= cfg.layout.max_rows {
                return Err("启用子代理时至少留一行显示空间".into());
            }
            if !(1..=3).contains(&sub.compact_columns) {
                return Err("subagent.compact_columns 必须为 1..3".into());
            }
            if cfg.compact() && (cfg.line.len() != 1 || cfg.layout.max_rows < 3) {
                return Err(
                    "compact 需要恰好一个 [[line]] 且 layout.max_rows >= 3（主行和两行子代理）"
                        .into(),
                );
            }
            subline = Line {
                left: sub.left.clone(),
                right: sub.right.clone(),
            };
            groups.push((&subline, true));
        }
        visible_text(&cfg.separator, "separator")?;
        let left = cfg.separator.len() - cfg.separator.trim_start_matches(' ').len();
        let right = cfg.separator.len() - cfg.separator.trim_end_matches(' ').len();
        if left != right || left > 8 || cfg.separator.trim_matches(' ').is_empty() {
            return Err("separator 需要非空分隔符及两侧相同的 0..8 个空格".into());
        }
        for (line, task) in groups {
            if line.left.is_empty() && line.right.is_empty() {
                return Err("状态行不能为空".into());
            }
            if line.left.len() + line.right.len() > 12 {
                return Err("每行最多 12 个字段".into());
            }
            for item in line.left.iter().chain(&line.right) {
                let item = item.config();
                if item.metric.starts_with("task.") && !task {
                    return Err("task.* 只能用于 [subagent]".into());
                }
                if item.metric == "update" && task {
                    return Err("update 只能用于主状态行".into());
                }
                if item.metric == "weekly" && task {
                    return Err("weekly 是账户共享额度，请配置在主状态行而非子代理行".into());
                }
                let spec = metrics::spec(&item.metric).ok_or_else(|| format!("不支持指标 {:?}；可用: model, fast, dir, session_name, duration, git, context, cache, weekly, update（task.* 仅用于子代理）", item.metric))?;
                for (key, value) in [
                    ("icon_color", &item.icon_color),
                    ("color", &item.color),
                    ("fg", &item.fg),
                ] {
                    if let Some(c) = value
                        && Color::parse(c).is_none()
                    {
                        return Err(format!("{}.{} 不是有效颜色: {c:?}", item.metric, key));
                    }
                }
                if let Some(icon) = &item.icon {
                    visible_text(icon, "icon")?;
                }
                if let Some(opts) = &item.options
                    && (item.metric != "dir"
                        || !matches!(
                            opts.style.as_str(),
                            "name" | "parent" | "full" | "tilde" | "short"
                        ))
                {
                    return Err(format!(
                        "{}.options.style 无效；仅 dir 支持 name/parent/full/tilde/short",
                        item.metric
                    ));
                }
                if let Some(widget) = item.widget {
                    if !matches!(
                        widget,
                        WidgetKind::Text | WidgetKind::Bar | WidgetKind::Gauge
                    ) {
                        return Err(format!("{}.widget 暂不支持 sparkline/pace", item.metric));
                    }
                    if widget != WidgetKind::Text
                        && !matches!(item.metric.as_str(), "context" | "cache")
                    {
                        return Err(format!("{} 没有可绘制仪表的比例", item.metric));
                    }
                }
                if item.cells.is_some_and(|n| n == 0 || n > 40) {
                    return Err("cells 必须为 1..40".into());
                }
                if let Some(levels) = &item.levels {
                    let mut last = -1.0;
                    for (n, level) in levels {
                        if !n.is_finite()
                            || *n < 0.0
                            || *n > 100.0
                            || *n <= last
                            || !matches!(level.as_str(), "good" | "warn" | "crit")
                        {
                            return Err(format!(
                                "{}.levels 必须为递增的 0..100 阈值及 good/warn/crit",
                                item.metric
                            ));
                        }
                        last = *n;
                    }
                }
                if let Some(t) = &item.format {
                    visible_text(t, "format")?;
                    crate::widgets::template::validate(t, spec.fields)
                        .map_err(|e| format!("{}.format: {e}", item.metric))?;
                }
            }
        }
        Ok(cfg)
    }

    pub fn uses(&self, metric: &str) -> bool {
        self.line
            .iter()
            .flat_map(|l| l.left.iter().chain(&l.right))
            .any(|i| i.config().metric == metric)
    }
    pub fn subagents_enabled(&self) -> bool {
        self.subagent.as_ref().is_some_and(|s| s.enabled)
    }
    pub fn compact(&self) -> bool {
        self.subagent
            .as_ref()
            .is_some_and(|s| s.enabled && s.display == SubagentDisplay::Compact)
    }
    pub fn subagent_uses(&self, metric: &str) -> bool {
        self.subagent
            .as_ref()
            .filter(|s| s.enabled && s.display == SubagentDisplay::Rows)
            .is_some_and(|s| {
                s.left
                    .iter()
                    .chain(&s.right)
                    .any(|i| i.config().metric == metric)
            })
    }
    pub fn theme(&self) -> Result<Theme> {
        Ok(Theme {
            palette: palette::builtin(&self.palette).ok_or("未知配色")?,
            skin: self.skin,
            fill: self.fill,
            glyphs: self.glyphs,
            separator: Some(self.separator.clone()),
            edges: self.powerline,
        })
    }
}

pub fn visible_text(s: &str, context: &str) -> Result<()> {
    if s.len() > 2048 || s.chars().any(char::is_control) {
        return Err(format!("{context}: 文本过长或包含控制字符"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_invalid_and_unsupported_settings() {
        assert!(Config::parse(DEFAULT).is_ok());
        for text in [
            DEFAULT.replace(
                "display = \"rows\"",
                "display = \"compact\"\ncompact_columns = 0",
            ),
            DEFAULT
                .replace("display = \"rows\"", "display = \"compact\"")
                .replace("max_rows = 3", "max_rows = 2"),
            DEFAULT.replace("2000", "0"),
            DEFAULT.replace("timeout_ms = 2000", "timeout_ms = 0"),
            DEFAULT.replace("{pct}", "{unknown}"),
            format!("{DEFAULT}\n[subagent]\nleft=[]"),
            DEFAULT.replace("skin = \"plain\"", "skin = \"powerline\""),
        ] {
            assert!(Config::parse(&text).is_err(), "unexpected success: {text}");
        }
    }
}
