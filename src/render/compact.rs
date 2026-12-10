//! Two-line agent columns. The host clips each line inside its own column.
use super::{
    Painted, Rendered, ansi, depth, paint_line,
    span::{self, Line, Span, Style},
    ui_text,
    width::{display_width, truncate},
};
use crate::{
    Result,
    config::Config,
    runtime::LocalData,
    snapshot::Snapshot,
    style::{ColorDepth, Theme, palette::Token},
    subagents::Child,
};
use serde_json::{Value, json};
use std::path::Path;
use unicode_segmentation::UnicodeSegmentation;

fn styled(text: impl Into<String>, theme: &Theme, token: Token) -> Span {
    Span::styled(
        text,
        Style {
            fg: theme.palette.color(token),
            ..Style::default()
        },
    )
}

fn one_line(spans: &[Span], depth: ColorDepth) -> Value {
    let mut node = ui_text(spans, depth);
    node["props"]["maxLines"] = json!(1);
    node
}

fn short_text(text: &str, cells: usize) -> String {
    // Messages are multi-line source text; compact is explicitly an excerpt.
    // Take only the bounded prefix required for display, retaining the ellipsis.
    let mut prefix = String::new();
    let mut used = 0;
    for grapheme in text.graphemes(true) {
        let next = if grapheme.chars().any(char::is_control) {
            " "
        } else {
            grapheme
        };
        used += display_width(next);
        prefix.push_str(next);
        if used > cells {
            break;
        }
    }
    truncate(&prefix, cells)
}

fn elapsed(child: &Child, now: i64) -> Result<String> {
    let Some(start) = child.started else {
        return Ok("耗时未提供".into());
    };
    let end = match child.completed {
        Some(end) => end,
        None if child.active() => now,
        None => return Ok("结束时间未提供".into()),
    };
    let seconds = end
        .checked_sub(start)
        .filter(|n| *n >= 0)
        .ok_or_else(|| format!("{}: 子代理回合时间倒置", child.id))?;
    Ok(if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m{:02}s", seconds / 60, seconds % 60)
    } else {
        format!("{}h{:02}m", seconds / 3600, seconds % 3600 / 60)
    })
}

fn agent_lines(child: &Child, theme: &Theme, now: i64) -> Result<[Line; 2]> {
    let status_token = match child.status.as_str() {
        "failed" | "unknown" => Token::Crit,
        "interrupted" | "closed" => Token::Muted,
        _ => Token::Ok,
    };
    let mut top = vec![
        styled(short_text(&child.label, 20), theme, Token::Session),
        styled(format!(" {}", child.status_label()), theme, status_token),
    ];
    if child.error.is_some() {
        top.push(styled(" · 读取错误", theme, Token::Crit));
        return Ok([
            top,
            vec![styled("模型/上下文/活动不可用", theme, Token::Crit)],
        ]);
    }
    match &child.details.activity {
        Some(activity) => {
            let age = now
                .checked_sub(activity.at)
                .filter(|n| *n >= 0)
                .ok_or_else(|| format!("{}: 最近活动时间晚于当前时间", child.id))?;
            top.push(styled(
                format!(" · 最近({age}s前): {}", short_text(&activity.text, 32)),
                theme,
                Token::Activity,
            ));
        }
        None => top.push(styled(" · 最近活动未提供", theme, Token::Muted)),
    }
    let model = &child.snapshot.thread.model;
    let mut bottom = vec![styled(
        short_text(&model.display_name, 24),
        theme,
        Token::Identity,
    )];
    match &model.reasoning_level {
        Some(effort) => bottom.push(styled(
            format!(" {}", short_text(effort, 8)),
            theme,
            Token::Muted,
        )),
        None => bottom.push(styled(" 等级未提供", theme, Token::Muted)),
    }
    if let Some(suffix) = model.fast_suffix() {
        bottom.push(styled(
            format!(" {suffix}"),
            theme,
            if suffix == "fast" {
                Token::Ok
            } else {
                Token::Muted
            },
        ));
    }
    let context = &child.snapshot.thread.usage.context;
    let context = match (context.used_percentage, context.used_tokens) {
        (Some(pct), Some(tokens)) => format!("{pct:.0}% · {:.1}k", tokens as f64 / 1000.0),
        _ => "上下文未提供".into(),
    };
    bottom.push(styled(" | ", theme, Token::Separator));
    bottom.push(styled(context, theme, Token::Context));
    bottom.push(styled(" | ", theme, Token::Separator));
    bottom.push(styled(elapsed(child, now)?, theme, Token::Timing));
    Ok([top, bottom])
}

fn clip_line(spans: &[Span], cells: usize) -> Line {
    let clipped = span::line_width(spans) > cells;
    let mut left = cells.saturating_sub(usize::from(clipped));
    let mut out = Vec::new();
    for span in spans {
        let mut copy = span.clone();
        copy.text.clear();
        let mut complete = true;
        for g in span.text.graphemes(true) {
            let n = display_width(g);
            if n > left {
                complete = false;
                break;
            }
            copy.text.push_str(g);
            left -= n;
        }
        if !copy.text.is_empty() {
            out.push(copy);
        }
        if !complete || left == 0 {
            break;
        }
    }
    if clipped && cells > 0 {
        out.push(Span::raw("…"));
    }
    out
}

pub(super) fn render(
    s: &Snapshot,
    cfg: &Config,
    local: &LocalData,
    now: i64,
    home: &Path,
    width: Option<usize>,
) -> Result<Rendered> {
    let sub = cfg.subagent.as_ref().ok_or("compact 缺少 subagent 配置")?;
    let main = cfg.line.first().ok_or("compact 缺少主状态行")?;
    let theme = cfg.theme()?;
    let depth = depth(cfg);
    let mut diagnostics = Vec::new();
    let mut agents = Vec::new();
    let summary = match &local.children {
        None => Some("子代理: 读取中".to_owned()),
        Some(Err(error)) => {
            diagnostics.push(format!("subagent: {error}"));
            Some("子代理: 读取错误（定期重读）".into())
        }
        Some(Ok(children)) if !children.iter().any(|c| c.visible(sub.show_completed)) => None,
        Some(Ok(children)) => {
            let visible = children
                .iter()
                .filter(|c| c.visible(sub.show_completed))
                .collect::<Vec<_>>();
            let shown = visible.len().min(sub.compact_columns);
            let mut label = crate::subagents::summary(children);
            if visible.len() > shown {
                label.push_str(&format!(" · 另 {} 个未展开", visible.len() - shown));
            }
            if children.iter().any(|child| child.error.is_some()) {
                label.push_str(" · 定期重读");
            }
            for child in children {
                if let Some(error) = &child.error {
                    diagnostics.push(format!("{}: {error}", child.label));
                }
            }
            for child in visible.into_iter().take(shown) {
                agents.push(agent_lines(child, &theme, now)?);
            }
            Some(label)
        }
    };
    let Painted { left, right } =
        paint_line(main, s, cfg, local, now, home, &theme, &mut diagnostics)?;
    let mut header = Vec::new();
    if let Some(summary) = summary {
        header.push(styled(summary, &theme, Token::Session));
    }
    for side in [left, right] {
        if !side.is_empty() {
            if !header.is_empty() {
                header.push(styled(" | ", &theme, Token::Separator));
            }
            header.extend(side);
        }
    }
    let mut nodes = vec![one_line(&header, depth)];
    if !agents.is_empty() {
        let mut columns = Vec::new();
        for (index, lines) in agents.iter().enumerate() {
            if index > 0 {
                let separator = vec![styled("│", &theme, Token::Separator)];
                columns.push(json!({"type":"col","props":{"gap":0},"children":[one_line(&separator,depth),one_line(&separator,depth)]}));
            }
            columns.push(json!({"type":"col","props":{"gap":0},"children":[one_line(&lines[0],depth),one_line(&lines[1],depth)]}));
        }
        nodes.push(json!({"type":"row","props":{"gap":1,"wrap":"nowrap","justify":"between"},"children":columns}));
    }
    let tree = json!({"type":"col","props":{"gap":0},"children":nodes});
    // Preview width is explicit; live layout is allocated by the Codex host.
    let mut preview = vec![match width {
        Some(w) => clip_line(&header, w),
        None => header,
    }];
    if !agents.is_empty() {
        let cells = match width {
            Some(w) => w.saturating_sub((agents.len() - 1) * 3) / agents.len(),
            None => agents
                .iter()
                .flat_map(|a| a.iter())
                .map(|l| span::line_width(l))
                .max()
                .ok_or("compact 预览列缺失")?,
        };
        for row in 0..2 {
            let mut line = Vec::new();
            for (index, lines) in agents.iter().enumerate() {
                if index > 0 {
                    line.push(styled(" │ ", &theme, Token::Separator));
                }
                let part = clip_line(&lines[row], cells);
                let padding = cells.saturating_sub(span::line_width(&part));
                line.extend(part);
                line.push(Span::raw(" ".repeat(padding)));
            }
            preview.push(line);
        }
    }
    let plain = preview
        .iter()
        .map(|l| span::line_text(l))
        .collect::<Vec<_>>()
        .join("\n");
    fn node_count(v: &Value) -> usize {
        1 + v
            .get("children")
            .and_then(Value::as_array)
            .map_or(0, |a| a.iter().map(node_count).sum())
    }
    if tree.to_string().len() > 64 * 1024 || plain.len() > 16 * 1024 || node_count(&tree) > 256 {
        return Err("compact 超出 Codex UI 大小限制，请减少主状态行字段".into());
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clips_styled_wide_characters_without_crossing_cell_budget() {
        let spans = vec![Span::raw("ab"), Span::raw("中文XYZ")];
        assert_eq!(span::line_text(&clip_line(&spans, 5)), "ab中…");
        assert!(span::line_width(&clip_line(&spans, 4)) <= 4);
    }
}
