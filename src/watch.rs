use crate::{
    Result,
    activity::Record,
    render::width::{display_width, truncate},
    subagents::{Child, Reader, query, quoted, summary},
};
use crossterm::{
    cursor,
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute, queue,
    style::{Attribute, SetAttribute},
    terminal::{self, ClearType},
};
use std::{
    io::{self, IsTerminal, Write},
    path::Path,
    time::{Duration, Instant},
};
use unicode_segmentation::UnicodeSegmentation;

struct Terminal;
impl Drop for Terminal {
    fn drop(&mut self) {
        if let Err(e) = terminal::disable_raw_mode() {
            eprintln!("退出 raw mode 失败: {e}");
        }
        if let Err(e) = execute!(
            io::stdout(),
            SetAttribute(Attribute::Reset),
            terminal::LeaveAlternateScreen,
            cursor::Show
        ) {
            eprintln!("恢复监控终端失败: {e}");
        }
    }
}

fn timestamp(at: i64) -> Result<String> {
    chrono::DateTime::from_timestamp(at, 0)
        .map(|t| t.format("%Y-%m-%d %H:%M:%S UTC").to_string())
        .ok_or_else(|| format!("时间超出显示范围: {at}"))
}

// Keep line breaks in the detail view, while making terminal controls visible.
fn printable(text: &str) -> String {
    text.chars()
        .flat_map(|ch| {
            if ch.is_control() && ch != '\n' {
                ch.escape_default().to_string().chars().collect::<Vec<_>>()
            } else {
                vec![ch]
            }
        })
        .collect()
}

fn single_line(text: &str) -> String {
    printable(text).replace('\n', " / ")
}

fn elapsed(child: &Child, now: i64) -> Result<String> {
    let Some(start) = child.started else {
        return Ok("未提供".into());
    };
    let end = match child.completed {
        Some(end) => end,
        None if child.active() => now,
        None => return Ok("未提供结束时间".into()),
    };
    let seconds = end
        .checked_sub(start)
        .filter(|s| *s >= 0)
        .ok_or_else(|| format!("{}: 回合时间倒置", child.id))?;
    Ok(if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m{:02}s", seconds / 60, seconds % 60)
    } else {
        format!(
            "{}h{:02}m{:02}s",
            seconds / 3600,
            seconds % 3600 / 60,
            seconds % 60
        )
    })
}

fn model(child: &Child) -> String {
    let model = &child.snapshot.thread.model;
    match &model.reasoning_level {
        Some(effort) => format!("{} · {effort}", model.display_name),
        None => format!("{} · 推理等级未提供", model.display_name),
    }
}

fn context(child: &Child) -> String {
    let c = &child.snapshot.thread.usage.context;
    match (c.used_percentage, c.used_tokens) {
        (Some(pct), Some(tokens)) => format!("{pct:.0}% · {tokens} tokens"),
        _ => "未提供".into(),
    }
}

fn recorded(label: &str, record: Option<&Record>) -> Result<String> {
    match record {
        Some(record) => Ok(format!(
            "{label} [{}]\n{}",
            timestamp(record.at)?,
            printable(&record.text)
        )),
        None => Ok(format!("{label}: 未提供")),
    }
}

fn detail(child: &Child, now: i64) -> Result<String> {
    Ok(format!(
        "{}  [{}]\nID: {}\n模型: {}\n上下文: {} | 当前回合耗时: {}\n{}\n{}",
        printable(&child.label),
        child.status_label(),
        printable(&child.id),
        printable(&model(child)),
        context(child),
        elapsed(child, now)?,
        recorded("本回合任务", child.details.task.as_ref())?,
        recorded("最近活动", child.details.activity.as_ref())?
    ))
}

fn read(reader: &mut Reader, home: &Path, parent: &str) -> Result<Vec<Child>> {
    let children = reader.read_details(home, parent)?;
    for child in &children {
        if let Some(error) = &child.error {
            return Err(format!("{} ({}) 读取失败: {error}", child.label, child.id));
        }
    }
    Ok(children)
}

fn parent_exists(home: &Path, id: &str) -> Result<()> {
    crate::config::visible_text(id, "主会话 ID")?;
    if id.is_empty() {
        return Err("主会话 ID 不能为空".into());
    }
    let db = home.join("state_5.sqlite");
    if !db.try_exists().map_err(|e| e.to_string())? {
        return Err(format!(
            "{} 不存在；请在运行 Codex 的机器指定正确的数据目录",
            db.display()
        ));
    }
    let rows = query(
        &db,
        &format!("SELECT id FROM threads WHERE id={};", quoted(id)),
    )?;
    if rows.len() != 1 {
        return Err(format!("未找到唯一主会话 {id}，未按目录或最近时间猜测"));
    }
    Ok(())
}

fn cell(text: &str, width: usize) -> String {
    let text = truncate(&single_line(text), width);
    format!("{text}{}", " ".repeat(width - display_width(&text)))
}

fn table_row(child: &Child, now: i64, width: usize) -> Result<String> {
    let widths = column_widths(width);
    let c = &child.snapshot.thread.usage.context;
    let context = match (c.used_percentage, c.used_tokens) {
        (Some(pct), Some(tokens)) if width < 110 => {
            format!("{pct:.0}%/{:.1}k", tokens as f64 / 1000.0)
        }
        _ => context(child),
    };
    let mut row = [
        &child.label,
        child.status_label(),
        &model(child),
        &context,
        &elapsed(child, now)?,
    ]
    .iter()
    .zip(widths)
    .map(|(text, width)| cell(text, width))
    .collect::<Vec<_>>()
    .join(" ");
    if width >= 110 {
        row.push(' ');
        row.push_str(
            &child
                .details
                .activity
                .as_ref()
                .map(|a| single_line(&a.text))
                .unwrap_or_else(|| "最近活动未提供".into()),
        );
    }
    Ok(row)
}

fn column_widths(width: usize) -> [usize; 5] {
    if width < 110 {
        [14, 6, 22, 14, 10]
    } else {
        [22, 8, 31, 23, 12]
    }
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for line in text.split('\n') {
        let mut out = String::new();
        let mut used = 0;
        for grapheme in line.graphemes(true) {
            let size = display_width(grapheme);
            if used + size > width && !out.is_empty() {
                lines.push(std::mem::take(&mut out));
                used = 0;
            }
            out.push_str(grapheme);
            used += size;
        }
        lines.push(out);
    }
    lines
}

fn draw(
    parent: &str,
    children: &[Child],
    selected: usize,
    detail_offset: &mut usize,
    observed: i64,
) -> Result<()> {
    let (width, height) = terminal::size().map_err(|e| e.to_string())?;
    let mut out = io::stdout().lock();
    queue!(out, cursor::MoveTo(0, 0), terminal::Clear(ClearType::All))
        .map_err(|e| e.to_string())?;
    let width = usize::from(width.saturating_sub(1));
    let height = usize::from(height);
    if width < 70 || height < 12 {
        write!(
            out,
            "{}",
            truncate("窗口过小：需要至少 71 列、12 行；q 退出", width)
        )
        .map_err(|e| e.to_string())?;
        return out.flush().map_err(|e| e.to_string());
    }
    let now = crate::now()?;
    let mut lines = vec![
        format!("codex-ccline 子代理监控 | 主会话 {parent}"),
        summary(children),
        format!(
            "数据读取: {} | 最近活动是已记录内容，可能延迟",
            timestamp(observed)?
        ),
        "↑↓/j/k 选任务 · PgUp/PgDn 滚动详情 · q/Ctrl+C 退出".into(),
    ];
    let table_slots = ((height - 8) / 2).max(1);
    let start = selected / table_slots * table_slots;
    let end = (start + table_slots).min(children.len());
    let mut heading = ["子代理", "状态", "模型", "上下文占用", "回合耗时"]
        .iter()
        .zip(column_widths(width))
        .map(|(text, width)| cell(text, width))
        .collect::<Vec<_>>()
        .join(" ");
    if width >= 110 {
        heading.push_str(" 最近活动");
    }
    lines.push(heading);
    let selected_row = if children.is_empty() {
        None
    } else {
        Some(lines.len() + selected - start)
    };
    for child in &children[start..end] {
        lines.push(table_row(child, now, width)?);
    }
    if children.is_empty() {
        lines.push("当前主会话尚无直属子代理".into());
    }
    lines.push(format!(
        "显示 {}/{} 个任务（↑↓ 翻页）；表格省略内容见下方详情",
        end - start,
        children.len()
    ));
    let available = height.saturating_sub(lines.len() + 1);
    if let Some(child) = children.get(selected) {
        let details = wrap(&detail(child, now)?, width);
        *detail_offset = (*detail_offset).min(details.len().saturating_sub(available));
        lines.push(format!(
            "详情 {}/{} 行（PgUp/PgDn）",
            *detail_offset + 1,
            details.len()
        ));
        lines.extend(details.into_iter().skip(*detail_offset).take(available));
    }
    for (y, line) in lines.iter().take(height).enumerate() {
        queue!(out, cursor::MoveTo(0, y as u16)).map_err(|e| e.to_string())?;
        if Some(y) == selected_row {
            queue!(out, SetAttribute(Attribute::Reverse)).map_err(|e| e.to_string())?;
        }
        write!(out, "{}", truncate(line, width)).map_err(|e| e.to_string())?;
        queue!(out, SetAttribute(Attribute::Reset)).map_err(|e| e.to_string())?;
    }
    out.flush().map_err(|e| e.to_string())
}

pub fn run(home: &Path, parent: &str, refresh_ms: u64, once: bool) -> Result<()> {
    if !(500..=60_000).contains(&refresh_ms) {
        return Err("--refresh-ms 必须为 500..60000".into());
    }
    if !once && (!io::stdin().is_terminal() || !io::stdout().is_terminal()) {
        return Err("watch 需要交互式终端；一次性读取请加 --once".into());
    }
    parent_exists(home, parent)?;
    let mut reader = Reader::default();
    let mut children = read(&mut reader, home, parent)?;
    let mut observed = crate::now()?;
    if once {
        println!(
            "主会话 {parent}\n{}\n数据读取: {}",
            summary(&children),
            timestamp(observed)?
        );
        for child in &children {
            println!("\n{}", detail(child, observed)?);
        }
        return Ok(());
    }
    terminal::enable_raw_mode().map_err(|e| e.to_string())?;
    let _terminal = Terminal;
    execute!(io::stdout(), terminal::EnterAlternateScreen, cursor::Hide)
        .map_err(|e| e.to_string())?;
    let mut selected = 0;
    let mut detail_offset = 0;
    let interval = Duration::from_millis(refresh_ms);
    let mut next_read = Instant::now() + interval;
    loop {
        draw(parent, &children, selected, &mut detail_offset, observed)?;
        let wait = next_read
            .saturating_duration_since(Instant::now())
            .min(Duration::from_secs(1));
        if event::poll(wait).map_err(|e| e.to_string())?
            && let Event::Key(key) = event::read().map_err(|e| e.to_string())?
            && key.kind == KeyEventKind::Press
        {
            match key.code {
                KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    return Ok(());
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    selected = selected.saturating_sub(1);
                    detail_offset = 0;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    selected = (selected + 1).min(children.len().saturating_sub(1));
                    detail_offset = 0;
                }
                KeyCode::PageDown => detail_offset += 5,
                KeyCode::PageUp => detail_offset = detail_offset.saturating_sub(5),
                KeyCode::Home => {
                    selected = 0;
                    detail_offset = 0;
                }
                KeyCode::End => {
                    selected = children.len().saturating_sub(1);
                    detail_offset = 0;
                }
                _ => {}
            }
        }
        if Instant::now() >= next_read {
            let selected_id = children.get(selected).map(|c| c.id.clone());
            children = read(&mut reader, home, parent)?;
            selected = match selected_id {
                Some(id) => match children.iter().position(|c| c.id == id) {
                    Some(index) => index,
                    None => {
                        detail_offset = 0;
                        0
                    }
                },
                None => 0,
            };
            observed = crate::now()?;
            next_read = Instant::now() + interval;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn details_wrap_chinese_and_escape_terminal_controls() {
        assert_eq!(wrap("中文abc\n下一行", 4), ["中文", "abc", "下一", "行"]);
        assert_eq!(printable("a\u{1b}[2J\nb"), "a\\u{1b}[2J\nb");
    }
    #[test]
    fn finished_round_stops_elapsed_and_closed_round_does_not_guess_an_end() {
        let mut child = Child {
            id: "child".into(),
            label: "child".into(),
            status: "completed".into(),
            started: Some(10),
            completed: Some(75),
            created: 1,
            error: None,
            details: crate::activity::Details::default(),
            snapshot: crate::snapshot::Snapshot::parse(
                serde_json::from_str(include_str!("../examples/snapshot.json")).unwrap(),
            )
            .unwrap(),
        };
        assert_eq!(elapsed(&child, 100).unwrap(), "1m05s");
        assert_eq!(elapsed(&child, 10000).unwrap(), "1m05s");
        child.status = "closed".into();
        child.completed = None;
        assert_eq!(elapsed(&child, 100).unwrap(), "未提供结束时间");
        child.status = "running".into();
        assert!(elapsed(&child, 9).is_err());
    }
}
