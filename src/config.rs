use crate::style::{BarGlyphs, Color, GlyphTier};
use crate::widgets::{Coloring, WidgetKind};
use crate::{Result, metrics};
use serde::Deserialize;
use std::path::Path;

pub const DEFAULT: &str = include_str!("../config.toml");

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    pub preset: String,
    pub palette: String,
    pub skin: String,
    pub fill: String,
    pub glyphs: GlyphTier,
    pub color_depth: String,
    pub separator: String,
    pub powerline: Powerline,
    pub layout: Layout,
    pub git: Git,
    pub update: Update,
    pub line: Vec<Line>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Powerline {
    pub join: String,
    pub end: String,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub width: String,
    pub padding: String,
    pub reserve: u16,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Git {
    pub cache_ms: u64,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Update {
    pub check: bool,
    pub interval_hours: u32,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub left: Vec<Item>,
    pub right: Vec<Item>,
}

#[derive(Debug, Deserialize)]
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
        if cfg.version != 2
            || cfg.preset != "cometix"
            || cfg.palette != "terminal"
            || cfg.skin != "plain"
            || cfg.fill != "solid"
        {
            return Err(
                "第一版支持 version=2、preset=cometix、palette=terminal、skin=plain、fill=solid"
                    .into(),
            );
        }
        if cfg.powerline.join != "flat" || cfg.powerline.end != "flat" {
            return Err("plain 版本仅接受 powerline.join/end=flat".into());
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
        if cfg.update.check {
            return Err("此本地包尚无公开更新源；update.check 必须为 false，不会查询 ccline 上游冒充本包更新".into());
        }
        if cfg.update.interval_hours == 0 {
            return Err("update.interval_hours 必须大于 0".into());
        }
        if cfg.line.len() != 1 || cfg.line[0].left.is_empty() {
            return Err("第一版需要且只支持一个非空 [[line]].left".into());
        }
        if !cfg.line[0].right.is_empty() {
            return Err("兼容 Codex 0.172.0 的第一版暂不支持右侧分组；请设 right=[]".into());
        }
        if cfg.line[0].left.len() > 12 {
            return Err("单行最多配置 12 个字段".into());
        }
        visible_text(&cfg.separator, "separator")?;
        let left = cfg.separator.len() - cfg.separator.trim_start_matches(' ').len();
        let right = cfg.separator.len() - cfg.separator.trim_end_matches(' ').len();
        if left != right || left > 8 || cfg.separator.trim_matches(' ').is_empty() {
            return Err("separator 需要非空分隔符及两侧相同的 0..8 个空格".into());
        }
        for item in &cfg.line[0].left {
            let item = item.config();
            let spec = metrics::spec(&item.metric).ok_or_else(|| format!("不支持指标 {:?}；可用: model, dir, session_name, duration, git, context, cache", item.metric))?;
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
        Ok(cfg)
    }

    pub fn uses(&self, metric: &str) -> bool {
        self.line[0]
            .left
            .iter()
            .any(|i| i.config().metric == metric)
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
            DEFAULT.replace("2000", "0"),
            DEFAULT.replace("check = false", "check = true"),
            DEFAULT.replace("{pct}", "{unknown}"),
            format!("{DEFAULT}\n[subagent]\nleft=[]"),
            DEFAULT.replace("skin = \"plain\"", "skin = \"powerline\""),
        ] {
            assert!(Config::parse(&text).is_err(), "unexpected success: {text}");
        }
    }
}
