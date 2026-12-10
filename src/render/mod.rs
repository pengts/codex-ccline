pub mod ansi;
mod compact;
pub mod span;
pub mod width;

use crate::{
    Result,
    config::{Config, Item, Line as ConfigLine},
    metrics,
    runtime::LocalData,
    snapshot::Snapshot,
    style::{
        Category, Color, ColorDepth, Piece, Role, Severity, Theme, glyphs,
        skin::{self, ItemView, Side},
    },
    widgets::{self, Level, Props},
};
use serde_json::{Value, json};
use span::{Line, Span, Style};
use std::path::Path;

pub struct Rendered {
    pub tree: Value,
    pub plain: String,
    pub ansi: String,
    pub diagnostics: Vec<String>,
}
struct Painted {
    left: Line,
    right: Line,
}
pub struct ChildView {
    pub snapshot: Snapshot,
    pub local: LocalData,
}

pub fn render(
    s: &Snapshot,
    cfg: &Config,
    local: &LocalData,
    now: i64,
    home: &Path,
) -> Result<Rendered> {
    render_all(s, cfg, local, &[], now, home, None)
}
pub fn render_all(
    s: &Snapshot,
    cfg: &Config,
    local: &LocalData,
    children: &[ChildView],
    now: i64,
    home: &Path,
    width: Option<usize>,
) -> Result<Rendered> {
    cfg.check_host(&s.app.cli_version)?;
    if cfg.compact() {
        return compact::render(s, cfg, local, now, home, width);
    }
    let version = semver::Version::parse(&s.app.cli_version).map_err(|e| e.to_string())?;
    let modern = version >= semver::Version::new(0, 174, 0);
    let mut diagnostics = Vec::new();
    let theme = cfg.theme()?;
    let mut rows = Vec::new();
    for line in &cfg.line {
        rows.push(paint_line(
            line,
            s,
            cfg,
            local,
            now,
            home,
            &theme,
            &mut diagnostics,
        )?);
    }
    if let Some(sub) = cfg.subagent.as_ref().filter(|x| x.enabled) {
        let remain = cfg.layout.max_rows - rows.len();
        match &local.children {
            None => rows.push(message("subagent: 读取中")),
            Some(Err(e)) => {
                diagnostics.push(format!("subagent: {e}"));
                rows.push(message("subagent: 错误（定期重读）"));
            }
            Some(Ok(list)) if !list.iter().any(|c| c.visible(sub.show_completed)) => {}
            Some(Ok(list)) if sub.display == crate::config::SubagentDisplay::Summary => {
                let mut label = crate::subagents::summary(list);
                if list.iter().any(|child| child.error.is_some()) {
                    label.push_str(" · 定期重读");
                }
                rows.push(message(&label));
                for child in list {
                    if let Some(error) = &child.error {
                        diagnostics.push(format!("{}: {error}", child.label));
                    }
                }
            }
            Some(Ok(list)) => {
                let visible: Vec<_> = list
                    .iter()
                    .filter(|c| c.visible(sub.show_completed))
                    .collect();
                let shown = if visible.len() > remain {
                    remain.saturating_sub(1)
                } else {
                    visible.len()
                };
                let line = ConfigLine {
                    left: sub.left.clone(),
                    right: sub.right.clone(),
                };
                for task in visible.iter().take(shown) {
                    let view = children
                        .iter()
                        .find(|c| c.snapshot.thread.id == task.id)
                        .ok_or("缺少对应子代理渲染数据")?;
                    let mut row = paint_line(
                        &line,
                        &view.snapshot,
                        cfg,
                        &view.local,
                        now,
                        home,
                        &theme,
                        &mut diagnostics,
                    )?;
                    row.left.insert(0, Span::raw("↳ "));
                    if let Some(error) = &task.error {
                        diagnostics.push(format!("{}: {error}", task.label));
                        row.left.push(Span::styled(
                            " [读取错误·定期重读]",
                            Style::fg(Color::Ansi16(1)),
                        ));
                    }
                    rows.push(row);
                }
                if visible.len() > shown {
                    let names = visible
                        .iter()
                        .skip(shown)
                        .map(|c| c.label.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    rows.push(message(&format!(
                        "另 {} 个子代理: {} · 使用 /subagents 查看",
                        visible.len() - shown,
                        names
                    )));
                }
            }
        }
    }
    let has_right = cfg.line.iter().any(|r| !r.right.is_empty())
        || cfg
            .subagent
            .as_ref()
            .filter(|s| s.enabled && s.display == crate::config::SubagentDisplay::Rows)
            .is_some_and(|s| !s.right.is_empty());
    if has_right && !modern && width.is_none() {
        return Err(
            "自动右对齐需要 Codex >=0.174.0；旧版请留空 right，或仅在 preview 中指定 --width"
                .into(),
        );
    }
    let depth = depth(cfg);
    let mut preview = Vec::new();
    let mut trees = Vec::new();
    let mut legacy = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let mut line = row.left.clone();
        if !row.right.is_empty() {
            let used = span::line_width(&line) + span::line_width(&row.right);
            let gap = match width {
                Some(w) if w > used => w - used,
                Some(_) => return Err("preview 宽度不足以容纳左右字段".into()),
                None => 3,
            };
            line.push(Span::raw(" ".repeat(gap)));
            line.extend(row.right.clone());
        }
        preview.push(line.clone());
        if modern {
            let mut sides = vec![ui_text(&row.left, depth)];
            if !row.right.is_empty() {
                sides.push(ui_text(&row.right, depth));
            }
            trees.push(json!({"type":"row","props":{"gap":1,"wrap":"nowrap","justify":if row.right.is_empty(){"start"}else{"between"}},"children":sides}));
        } else {
            if index > 0 {
                legacy.push(json!("\n"));
            }
            legacy.extend(ui_spans(&line, depth));
        }
    }
    let tree = if modern {
        json!({"type":"col","props":{"gap":0},"children":trees})
    } else {
        json!({"type":"text","children":legacy})
    };
    let plain = preview
        .iter()
        .map(|l| span::line_text(l))
        .collect::<Vec<_>>()
        .join("\n");
    fn nodes(v: &Value) -> usize {
        1 + v
            .get("children")
            .and_then(Value::as_array)
            .map(|c| c.iter().map(nodes).sum())
            .unwrap_or(0)
    }
    if plain.len() > 16 * 1024 || tree.to_string().len() > 64 * 1024 || nodes(&tree) > 256 {
        return Err("状态栏超过 Codex UI 大小限制，请减少字段或显示行数；未截断数据".into());
    }
    let ansi = ansi::emit(
        &preview,
        ansi::EmitOptions {
            depth,
            guards: true,
        },
    );
    Ok(Rendered {
        tree,
        plain,
        ansi,
        diagnostics,
    })
}
fn message(text: &str) -> Painted {
    Painted {
        left: vec![Span::styled(text, Style::fg(Color::Ansi16(3)))],
        right: Vec::new(),
    }
}
#[allow(clippy::too_many_arguments)]
fn paint_line(
    line: &ConfigLine,
    s: &Snapshot,
    cfg: &Config,
    local: &LocalData,
    now: i64,
    home: &Path,
    theme: &Theme,
    diagnostics: &mut Vec<String>,
) -> Result<Painted> {
    Ok(Painted {
        left: paint_side(
            &line.left,
            Side::Left,
            s,
            cfg,
            local,
            now,
            home,
            theme,
            diagnostics,
        )?,
        right: paint_side(
            &line.right,
            Side::Right,
            s,
            cfg,
            local,
            now,
            home,
            theme,
            diagnostics,
        )?,
    })
}
#[allow(clippy::too_many_arguments)]
fn paint_side(
    items: &[Item],
    side: Side,
    s: &Snapshot,
    cfg: &Config,
    local: &LocalData,
    now: i64,
    home: &Path,
    theme: &Theme,
    diagnostics: &mut Vec<String>,
) -> Result<Line> {
    let mut data = Vec::new();
    for entry in items {
        let item = entry.config();
        let spec = metrics::spec(&item.metric).ok_or("未知指标")?;
        if item.metric == "update" && !cfg.update.check {
            continue;
        }
        let (pieces, severity) = match metrics::read(&item, s, local, now, home) {
            Ok(reading) => {
                if item.metric == "update" && reading.fields.is_empty() {
                    continue;
                }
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
                                    _ => return Err("无效阈值".into()),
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
                let severity = widgets::severity(&reading, &props.levels);
                let pieces = widgets::render(&reading, &props, Level::Full, cfg.glyphs)
                    .ok_or_else(|| format!("{} 模板未产生内容", item.metric))?;
                (pieces, severity)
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
                    Severity::Warn,
                )
            }
        };
        for p in &pieces {
            crate::config::visible_text(&p.text, &item.metric)?;
        }
        data.push((item, pieces, severity));
    }
    let views = data
        .iter()
        .map(|(item, pieces, severity)| ItemView {
            pieces,
            category: category(&item.metric),
            severity: *severity,
            color: item.color.as_ref().and_then(|c| Color::parse(c)),
            fg: item.fg.as_ref().and_then(|c| Color::parse(c)),
            icon_color: item.icon_color.as_ref().and_then(|c| Color::parse(c)),
        })
        .collect::<Vec<_>>();
    Ok(skin::compose(&views, side, theme))
}
fn category(metric: &str) -> Category {
    match metric {
        "model" | "fast" => Category::Identity,
        "dir" => Category::Workspace,
        "git" => Category::Vcs,
        "context" => Category::Context,
        "cache" => Category::Cache,
        "weekly" => Category::Quota,
        "duration" | "task.elapsed" => Category::Timing,
        "update" => Category::System,
        _ => Category::Session,
    }
}
fn depth(cfg: &Config) -> ColorDepth {
    match cfg.color_depth.as_str() {
        "none" => ColorDepth::None,
        "16" => ColorDepth::Ansi16,
        "256" => ColorDepth::Ansi256,
        "auto" if std::env::var_os("NO_COLOR").is_some() => ColorDepth::None,
        _ => ColorDepth::TrueColor,
    }
}
fn color(c: Color) -> (String, bool) {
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
fn ui_text(spans: &[Span], depth: ColorDepth) -> Value {
    json!({"type":"text","props":{"preserveWhitespace":true},"children":ui_spans(spans,depth)})
}
fn ui_spans(spans: &[Span], depth: ColorDepth) -> Vec<Value> {
    spans.iter().map(|span|{
        let mut props=serde_json::Map::new();
        if let Some(c)=span.style.fg.and_then(|c|c.downgrade(depth)){let(c,bright)=color(c);props.insert("color".into(),c.into());if span.style.bold||bright{props.insert("weight".into(),"bold".into());}}
        if span.style.italic{props.insert("italic".into(),true.into());}
if span.style.underline{props.insert("underline".into(),true.into());}
        let text=json!({"type":"text","props":props,"children":[span.text]});
        if let Some(bg)=span.style.bg.and_then(|c|c.downgrade(depth)){json!({"type":"row","props":{"gap":0,"background":color(bg).0,"wrap":"nowrap"},"children":[text]})}else{text}
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_groups_each_agent_and_keeps_overflow_visible() {
        let mut cfg = Config::parse(include_str!("../../examples/compact.toml")).unwrap();
        assert!(cfg.check_host("0.173.0").unwrap_err().contains("0.174.0"));
        cfg.subagent.as_mut().unwrap().compact_columns = 2;
        let rendered = crate::demo(&cfg, Some(120), true).unwrap();
        assert!(rendered.plain.contains("另 1 个未展开"));
        assert!(!rendered.plain.contains("/root/duration"));
        assert_eq!(rendered.plain.lines().count(), 3);
        assert!(
            rendered
                .plain
                .lines()
                .all(|s| width::display_width(s) <= 120)
        );
        let root = &rendered.tree["children"];
        assert_eq!(root[0]["props"]["maxLines"], 1);
        let columns = root[1]["children"].as_array().unwrap();
        assert_eq!(columns.len(), 3); // Two whole columns and their divider.
        for index in [0, 2] {
            assert_eq!(columns[index]["type"], "col");
            for row in columns[index]["children"].as_array().unwrap() {
                assert_eq!(row["props"]["maxLines"], 1);
            }
        }
    }
    #[test]
    fn summary_uses_one_row_and_reports_all_children() {
        let mut cfg = Config::parse(crate::config::DEFAULT).unwrap();
        cfg.layout.max_rows = 2;
        cfg.subagent.as_mut().unwrap().display = crate::config::SubagentDisplay::Summary;
        let preview = crate::demo(&cfg, None, true).unwrap();
        assert!(preview.plain.contains("子代理 3 · 运行 3"));
        assert_eq!(preview.plain.lines().count(), 2);
        assert!(!preview.plain.contains("/root/layout"));
        assert!(!cfg.subagent_uses("context"));
        let preview = crate::demo(&cfg, None, false).unwrap();
        assert!(!preview.plain.contains("子代理"));
        assert_eq!(preview.plain.lines().count(), 1);
    }
    #[test]
    fn main_and_task_rows_are_distinct() {
        let cfg = Config::parse(crate::config::DEFAULT).unwrap();
        let s = Snapshot::parse(
            serde_json::from_str(include_str!("../../examples/snapshot.json")).unwrap(),
        )
        .unwrap();
        let local = LocalData {
            started: Some(Ok(Some(100))),
            children: Some(Ok(Vec::new())),
            ..LocalData::default()
        };
        let r = render(&s, &cfg, &local, 1000, Path::new("/demo")).unwrap();
        assert!(r.plain.contains("42% · 84.0k tokens"));
        assert!(r.plain.contains("gpt-5.3-codex high fast |"));
        assert!(!r.plain.contains("累计命中"));
        assert!(!r.plain.contains("Fast 开"));
        assert!(!cfg.uses("git") && !cfg.uses("cache") && !cfg.uses("fast"));
    }
    #[test]
    fn demo_subagents_do_not_inherit_main_thread_fast_setting() {
        let mut cfg = Config::parse(crate::config::DEFAULT).unwrap();
        cfg.subagent.as_mut().unwrap().left =
            vec![Item::Name("task.label".into()), Item::Name("fast".into())];
        let preview = crate::demo(&cfg, None, true).unwrap();
        assert!(
            preview
                .plain
                .lines()
                .next()
                .unwrap()
                .contains("high fast |")
        );
        assert!(
            preview
                .plain
                .lines()
                .nth(1)
                .unwrap()
                .contains("Fast 未提供")
        );
    }
    #[test]
    fn compact_model_block_marks_child_fast_unknown_without_parent_inheritance() {
        let cfg = Config::parse(include_str!("../../examples/compact.toml")).unwrap();
        let preview = crate::demo(&cfg, None, true).unwrap();
        assert!(
            preview
                .plain
                .lines()
                .next()
                .unwrap()
                .contains("high fast |")
        );
        assert_eq!(
            preview
                .plain
                .lines()
                .nth(2)
                .unwrap()
                .matches("high fast?")
                .count(),
            3
        );
        assert!(!preview.plain.contains("main *"));
        assert!(!preview.plain.contains("累计命中"));
    }
    #[test]
    fn unsupported_right_alignment_is_explicit() {
        let cfg =
            Config::parse(&crate::config::DEFAULT.replace("right = []", "right = [\"model\"]"))
                .unwrap();
        let s = Snapshot::parse(
            serde_json::from_str(include_str!("../../examples/snapshot.json")).unwrap(),
        )
        .unwrap();
        assert!(
            render(&s, &cfg, &LocalData::default(), 1000, Path::new("/demo"))
                .err()
                .unwrap()
                .contains("0.174.0")
        );
    }
}
