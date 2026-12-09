pub mod span;
pub mod width;

use crate::Result;
use crate::config::Config;
use crate::metrics;
use crate::runtime::LocalData;
use crate::snapshot::Snapshot;
use crate::style::{Color, ColorDepth, Piece, Role, Severity, glyphs};
use crate::widgets::{self, Level, Props};
use serde_json::{Value, json};
use std::path::Path;

pub struct Rendered {
    pub tree: Value,
    pub plain: String,
    pub ansi: String,
    pub diagnostics: Vec<String>,
}

pub fn render(
    s: &Snapshot,
    cfg: &Config,
    local: &LocalData,
    now: i64,
    home: &Path,
) -> Result<Rendered> {
    let mut fields = Vec::new();
    let mut plain = Vec::new();
    let mut ansi = Vec::new();
    let mut diagnostics = Vec::new();
    let depth = match cfg.color_depth.as_str() {
        "none" => ColorDepth::None,
        "16" => ColorDepth::Ansi16,
        "256" => ColorDepth::Ansi256,
        "truecolor" => ColorDepth::TrueColor,
        "auto" if std::env::var_os("NO_COLOR").is_some() => ColorDepth::None,
        "auto" => ColorDepth::TrueColor,
        value => return Err(format!("未知色深 {value}")),
    };
    for entry in &cfg.line[0].left {
        let item = entry.config();
        let spec = metrics::spec(&item.metric).ok_or("未验证的指标")?;
        let (pieces, base, icon_color) = match metrics::read(&item, s, local, now, home) {
            Ok(reading) => {
                let template = item.format.as_deref().unwrap_or(spec.template).to_owned();
                let levels = match &item.levels {
                    Some(values) => values
                        .iter()
                        .map(|(p, s)| {
                            Ok((
                                *p,
                                match s.as_str() {
                                    "good" => Severity::Good,
                                    "warn" => Severity::Warn,
                                    "crit" => Severity::Crit,
                                    _ => return Err("未验证的颜色阈值".to_string()),
                                },
                            ))
                        })
                        .collect::<Result<Vec<_>>>()?,
                    None if item.metric == "context" => metrics::LEVELS.to_vec(),
                    None => Vec::new(),
                };
                let props = Props {
                    kind: item.widget.unwrap_or(spec.widget),
                    bar: item.bar.unwrap_or_default(),
                    cells: usize::from(item.cells.unwrap_or(10)),
                    templates: [template.clone(), template.clone(), template],
                    icon: item
                        .icon
                        .clone()
                        .unwrap_or_else(|| glyphs::icon(spec.icon, cfg.glyphs).into()),
                    levels,
                    coloring: item.coloring.unwrap_or_default(),
                };
                let pieces = widgets::render(&reading, &props, Level::Full, cfg.glyphs)
                    .ok_or_else(|| format!("{} 模板没有产生内容；未隐藏字段", item.metric))?;
                let base = item
                    .fg
                    .as_ref()
                    .or(item.color.as_ref())
                    .and_then(|s| Color::parse(s))
                    .unwrap_or(spec.color);
                let icon_color = item
                    .icon_color
                    .as_ref()
                    .and_then(|s| Color::parse(s))
                    .unwrap_or(base);
                (pieces, base, icon_color)
            }
            Err(error) => {
                diagnostics.push(format!("{}: {error}", item.metric));
                let state = if error.contains("读取中") {
                    "读取中"
                } else if error.contains("尚无开始记录") {
                    "未记录"
                } else if error.contains("尚未提供") || error.contains("尚无输入") {
                    "未提供"
                } else {
                    "错误"
                };
                (
                    vec![Piece::new(format!("{}: {state}", item.metric), Role::Text)],
                    Color::Ansi16(3),
                    Color::Ansi16(3),
                )
            }
        };
        let mut nodes = Vec::new();
        let mut text = String::new();
        let mut ansi_text = String::new();
        for piece in pieces {
            crate::config::visible_text(&piece.text, &item.metric)?;
            let (color, bold) = match piece.role {
                Role::Icon => (icon_color, false),
                Role::Strong => (base, true),
                Role::Muted | Role::Empty => (Color::Ansi16(8), false),
                Role::Sep => (Color::Ansi16(7), false),
                Role::Good | Role::Fill(Severity::Good) => (Color::Ansi16(2), false),
                Role::Bad | Role::Fill(Severity::Crit) => (Color::Ansi16(1), false),
                Role::Fill(Severity::Warn) => (Color::Ansi16(3), false),
                Role::Gradient(r) => (
                    if r >= 0.8 {
                        Color::Ansi16(1)
                    } else if r >= 0.5 {
                        Color::Ansi16(3)
                    } else {
                        base
                    },
                    false,
                ),
                _ => (base, false),
            };
            let color = color.downgrade(depth);
            text.push_str(&piece.text);
            if let Some(c) = color {
                ansi_text.push_str(&format!(
                    "\x1b[{}{}m{}\x1b[0m",
                    if bold { "1;" } else { "" },
                    c.sgr(false),
                    piece.text
                ));
            } else {
                ansi_text.push_str(&piece.text);
            }
            let mut props = serde_json::Map::new();
            if let Some(c) = color {
                let (name, bright) = ui_color(c);
                props.insert("color".into(), name.into());
                if bold || bright {
                    props.insert("weight".into(), "bold".into());
                }
            }
            nodes.push(json!({"type":"text","props":props,"children":[piece.text]}));
        }
        if !fields.is_empty() {
            fields.push(json!({"type":"text","children":[cfg.separator.trim_matches(' ')]}));
        }
        fields.push(json!({"type":"text","children":nodes}));
        plain.push(text);
        ansi.push(ansi_text);
    }
    let gap = cfg.separator.len() - cfg.separator.trim_start_matches(' ').len();
    let tree = json!({"type":"row","props":{"gap":gap,"wrap":"wrap"},"children":fields});
    let plain = plain.join(&cfg.separator);
    // These are Codex's host limits, not an additional validation layer.
    fn count(v: &Value) -> usize {
        1 + v
            .get("children")
            .and_then(Value::as_array)
            .map(|c| c.iter().map(count).sum())
            .unwrap_or(0)
    }
    if plain.len() > 16 * 1024 || count(&tree) > 256 || tree.to_string().len() > 64 * 1024 {
        return Err("状态栏超过 Codex UI 大小限制，请减少字段或缩短名称；未截断数据".into());
    }
    Ok(Rendered {
        tree,
        plain,
        ansi: ansi.join(&cfg.separator),
        diagnostics,
    })
}

fn ui_color(c: Color) -> (String, bool) {
    match c {
        Color::Ansi16(n) => (
            [
                "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
            ][usize::from(n % 8)]
            .into(),
            n >= 8,
        ),
        c => {
            let (r, g, b) = c.to_rgb();
            (format!("#{r:02x}{g:02x}{b:02x}"), false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::GitInfo;
    #[test]
    fn matches_user_layout_and_distinguishes_context_from_cumulative_usage() {
        let cfg = Config::parse(crate::config::DEFAULT).unwrap();
        let s = Snapshot::parse(
            serde_json::from_str(include_str!("../../examples/snapshot.json")).unwrap(),
        )
        .unwrap();
        let data = LocalData {
            started: Some(Ok(Some(100))),
            git: Some(Ok(Some(GitInfo {
                branch: "main".into(),
                changed: 2,
                conflicts: 0,
                ahead: 0,
                behind: 0,
            }))),
            refreshing: false,
        };
        let r = render(&s, &cfg, &data, 1000, Path::new("/demo")).unwrap();
        assert!(r.plain.contains("projects/codex-ccline"));
        assert!(r.plain.contains("15m"));
        assert!(r.plain.contains("42% · 84.0k tokens"));
        assert!(r.plain.contains("88% 累计命中"));
        assert!(!r.plain.contains("800.0k tokens"));
        assert_eq!(r.plain.matches(" | ").count(), 6);
        assert_eq!(r.tree["props"]["gap"], 1);
    }
    #[test]
    fn missing_measurements_are_visible_not_zero() {
        let cfg = Config::parse(crate::config::DEFAULT).unwrap();
        let mut v: Value =
            serde_json::from_str(include_str!("../../examples/snapshot.json")).unwrap();
        v["thread"]["usage"]["context"] = json!({});
        v["thread"]["usage"]["total"] = Value::Null;
        let s = Snapshot::parse(v).unwrap();
        let r = render(&s, &cfg, &LocalData::default(), 1000, Path::new("/demo")).unwrap();
        assert!(r.plain.contains("context: 未提供"));
        assert!(r.plain.contains("cache: 未提供"));
        assert!(!r.plain.contains("0%"));
    }
}
