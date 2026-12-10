use crate::{Result, config::Config};
use crossterm::{
    cursor,
    event::{self, Event, KeyCode, KeyModifiers},
    execute,
    terminal::{self, ClearType},
};
use std::{
    io::{self, IsTerminal, Write},
    path::Path,
};
use toml_edit::{DocumentMut, value};

struct Terminal;
impl Drop for Terminal {
    fn drop(&mut self) {
        if let Err(e) = terminal::disable_raw_mode() {
            eprintln!("退出 raw mode 失败: {e}");
        }
        if let Err(e) = execute!(io::stdout(), terminal::LeaveAlternateScreen, cursor::Show) {
            eprintln!("恢复终端失败: {e}");
        }
    }
}

pub fn run(path: &Path) -> Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("edit 需要交互式终端".into());
    }
    let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let initial = Config::parse(&source)?;
    let mut doc: DocumentMut = source.parse().map_err(|e| format!("TOML 错误: {e}"))?;
    // Explicit config defaults for files written by 0.1; edits are saved only on Ctrl+S.
    if doc["layout"].get("max_rows").is_none() {
        doc["layout"]["max_rows"] = value(initial.layout.max_rows as i64);
    }
    if doc["git"].get("timeout_ms").is_none() {
        doc["git"]["timeout_ms"] = value(initial.git.timeout_ms as i64);
    }
    if !doc.contains_key("subagent") {
        let mut table = toml_edit::Table::new();
        table["enabled"] = value(false);
        table["refresh_ms"] = value(2000);
        table["show_completed"] = value(false);
        let mut left = toml_edit::Array::new();
        for metric in ["task.label", "task.status", "task.elapsed"] {
            left.push(metric);
        }
        table["left"] = value(left);
        table["right"] = value(toml_edit::Array::new());
        doc["subagent"] = toml_edit::Item::Table(table);
    } else {
        for (key, v) in [
            ("enabled", value(initial.subagents_enabled())),
            ("show_completed", value(false)),
            ("refresh_ms", value(2000)),
            ("right", value(toml_edit::Array::new())),
        ] {
            if doc["subagent"].get(key).is_none() {
                doc["subagent"][key] = v;
            }
        }
    }
    if doc["subagent"].get("display").is_none() {
        doc["subagent"]["display"] = value("rows");
    }
    if doc["subagent"].get("compact_columns").is_none() {
        doc["subagent"]["compact_columns"] = value(3);
    }
    terminal::enable_raw_mode().map_err(|e| e.to_string())?;
    execute!(io::stdout(), terminal::EnterAlternateScreen, cursor::Hide)
        .map_err(|e| e.to_string())?;
    let _terminal = Terminal;
    let mut selection = 0usize;
    let mut status = "Ctrl+S 才会写入文件；完整配置也可直接编辑 TOML".to_string();
    let mut group = 0usize;
    loop {
        let cfg = Config::parse(&doc.to_string());
        let groups = doc["line"]
            .as_array_of_tables()
            .ok_or("line 格式错误")?
            .len()
            * 2
            + 2;
        group = group.min(groups - 1);
        let fields = field_array(&mut doc, group)?.len();
        let count = 9 + fields;
        selection = selection.min(count - 1);
        let (width, height) = terminal::size().map_err(|e| e.to_string())?;
        execute!(
            io::stdout(),
            cursor::MoveTo(0, 0),
            terminal::Clear(ClearType::All)
        )
        .map_err(|e| e.to_string())?;
        let mut out = io::stdout();
        write!(out,"codex-ccline 配置  {}\r\n↑↓ 选择 · Tab 换分组 · Enter 编辑 · J/K 排序 · n 新行 · m 布局 · c 列数 · Ctrl+S 保存 · q 放弃\r\n\r\n",path.display()).map_err(|e|e.to_string())?;
        let entries = [
            format!("皮肤: {}", doc["skin"]),
            format!("配色: {}", doc["palette"]),
            format!("字符: {}", doc["glyphs"]),
            format!(
                "子代理: {} · 布局: {}（m） · compact 列数: {}（c）",
                doc["subagent"]["enabled"],
                doc["subagent"]["display"],
                doc["subagent"]["compact_columns"]
            ),
            format!("完成任务: {}", doc["subagent"]["show_completed"]),
            format!("更新检查: {}", doc["update"]["check"]),
            format!("显示行数: {}", doc["layout"]["max_rows"]),
            format!("Git 超时: {} ms", doc["git"]["timeout_ms"]),
            format!(
                "当前分组: {} · Enter 添加字段 · Delete 删除字段",
                group_name(&doc, group)?
            ),
        ];
        let mut labels = entries.to_vec();
        for v in field_array(&mut doc, group)?.iter() {
            labels.push(format!("字段: {}", v.to_string().trim()));
        }
        let start = selection.saturating_sub(usize::from(height).saturating_sub(10));
        for (i, label) in labels
            .iter()
            .enumerate()
            .skip(start)
            .take(usize::from(height).saturating_sub(9))
        {
            writeln!(
                out,
                "{} {}\r",
                if selection == i { " >" } else { "  " },
                label
            )
            .map_err(|e| e.to_string())?;
        }
        writeln!(out, "\r\n样例预览（非实时数据）:\r").map_err(|e| e.to_string())?;
        match cfg {
            Ok(cfg) => match crate::demo(&cfg, Some(usize::from(width).saturating_sub(2)), true) {
                Ok(r) => {
                    for line in r.ansi.lines().take(3) {
                        writeln!(out, "{line}\r").map_err(|e| e.to_string())?;
                    }
                    let extra = r.ansi.lines().count().saturating_sub(3);
                    if extra > 0 {
                        writeln!(
                            out,
                            "另有 {extra} 行，可用 preview --subagents 查看完整样例\r"
                        )
                        .map_err(|e| e.to_string())?;
                    }
                }
                Err(e) => {
                    writeln!(out, "预览错误: {e}\r").map_err(|e| e.to_string())?;
                }
            },
            Err(e) => {
                writeln!(out, "配置错误: {e}\r").map_err(|e| e.to_string())?;
            }
        }
        write!(out, "\r\n{status}\r\n").map_err(|e| e.to_string())?;
        out.flush().map_err(|e| e.to_string())?;
        let Event::Key(key) = event::read().map_err(|e| e.to_string())? else {
            continue;
        };
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('s') {
            match Config::parse(&doc.to_string()) {
                Ok(_) => {
                    std::fs::write(path, doc.to_string()).map_err(|e| e.to_string())?;
                    return Ok(());
                }
                Err(e) => status = e,
            }
            continue;
        }
        match key.code {
            KeyCode::Char('c') => {
                let current = doc["subagent"]["compact_columns"]
                    .as_integer()
                    .ok_or("compact 列数必须是整数")?;
                if !(1..=3).contains(&current) {
                    return Err("compact 列数必须为 1..3".into());
                }
                doc["subagent"]["compact_columns"] =
                    value(if current == 3 { 1 } else { current + 1 });
            }
            KeyCode::Char('m') => {
                let current = doc["subagent"]["display"]
                    .as_str()
                    .ok_or("子代理 display 必须是字符串")?;
                let next = match current {
                    "rows" => "summary",
                    "summary" => "compact",
                    "compact" => "rows",
                    _ => return Err("未知子代理布局".into()),
                };
                doc["subagent"]["display"] = value(next);
            }
            KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
            KeyCode::Up => selection = selection.saturating_sub(1),
            KeyCode::Down => selection = (selection + 1).min(count - 1),
            KeyCode::Tab => {
                group = (group + 1) % groups;
                selection = 8;
            }
            KeyCode::Char('n') => {
                let mut line = toml_edit::Table::new();
                let mut left = toml_edit::Array::new();
                left.push("context");
                line["left"] = value(left);
                line["right"] = value(toml_edit::Array::new());
                doc["line"]
                    .as_array_of_tables_mut()
                    .ok_or("line 格式错误")?
                    .push(line);
                group = groups - 2;
                selection = 8;
            }
            KeyCode::Char('D') if group < groups - 2 => {
                let lines = doc["line"]
                    .as_array_of_tables_mut()
                    .ok_or("line 格式错误")?;
                if lines.len() > 1 {
                    lines.remove(group / 2);
                    group = 0;
                    selection = 8;
                } else {
                    status = "至少保留一个主状态行".into();
                }
            }
            KeyCode::Enter => match selection {
                0 => cycle(&mut doc, "skin", &["plain", "bracket", "pill", "powerline"])?,
                1 => cycle(&mut doc, "palette", &crate::style::palette::BUILTIN_NAMES)?,
                2 => cycle(&mut doc, "glyphs", &["unicode", "ascii", "nerd"])?,
                3..=5 => {
                    let (table, key) = match selection {
                        3 => ("subagent", "enabled"),
                        4 => ("subagent", "show_completed"),
                        _ => ("update", "check"),
                    };
                    let current = doc[table][key].as_bool().ok_or("布尔配置错误")?;
                    doc[table][key] = value(!current);
                }
                6 => {
                    let n = doc["layout"]["max_rows"].as_integer().ok_or("行数错误")?;
                    doc["layout"]["max_rows"] = value(if n >= 8 { 2 } else { n + 1 });
                }
                7 => {
                    let n = doc["git"]["timeout_ms"].as_integer().ok_or("超时错误")?;
                    doc["git"]["timeout_ms"] = value(if n >= 10_000 { 2000 } else { n + 1000 });
                }
                8 => {
                    if let Some(input) =
                        prompt("新增字段：输入名称或内联 TOML 表（如 model）", "model")?
                    {
                        match parse_item(&input) {
                            Ok(v) => {
                                field_array(&mut doc, group)?.push(v);
                            }
                            Err(e) => status = e,
                        }
                    }
                }
                _ => {
                    let current = field_array(&mut doc, group)?
                        .get(selection - 9)
                        .ok_or("字段不存在")?
                        .to_string()
                        .trim()
                        .to_owned();
                    if let Some(input) = prompt("编辑字段：名称或 TOML 内联表", &current)?
                    {
                        match parse_item(&input) {
                            Ok(v) => {
                                let a = field_array(&mut doc, group)?;
                                a.remove(selection - 9);
                                a.insert(selection - 9, v);
                            }
                            Err(e) => status = e,
                        }
                    }
                }
            },
            KeyCode::Delete if selection >= 9 => {
                field_array(&mut doc, group)?.remove(selection - 9);
                selection = 8;
            }
            KeyCode::Char('J' | 'K') if selection >= 9 => {
                let from = selection - 9;
                let to = if key.code == KeyCode::Char('J') {
                    (from + 1).min(fields - 1)
                } else {
                    from.saturating_sub(1)
                };
                let array = field_array(&mut doc, group)?;
                let moved = array.remove(from);
                array.insert(to, moved);
                selection = to + 9;
            }
            _ => {}
        }
    }
}
fn cycle(doc: &mut DocumentMut, key: &str, values: &[&str]) -> Result<()> {
    let current = doc[key].as_str().ok_or_else(|| format!("{key} 非字符串"))?;
    let index = values
        .iter()
        .position(|v| *v == current)
        .ok_or_else(|| format!("{key} 不支持 {current}"))?;
    doc[key] = value(values[(index + 1) % values.len()]);
    Ok(())
}
fn field_array(doc: &mut DocumentMut, group: usize) -> Result<&mut toml_edit::Array> {
    let n = doc["line"]
        .as_array_of_tables()
        .ok_or("line 格式错误")?
        .len();
    let side = if group.is_multiple_of(2) {
        "left"
    } else {
        "right"
    };
    if group / 2 < n {
        doc["line"]
            .as_array_of_tables_mut()
            .ok_or("line 格式错误")?
            .get_mut(group / 2)
            .ok_or("行不存在")?[side]
            .as_array_mut()
            .ok_or("字段组不是数组".into())
    } else {
        doc["subagent"][side]
            .as_array_mut()
            .ok_or("子代理字段组不是数组".into())
    }
}
fn group_name(doc: &DocumentMut, group: usize) -> Result<String> {
    let n = doc["line"]
        .as_array_of_tables()
        .ok_or("line 格式错误")?
        .len();
    let side = if group.is_multiple_of(2) {
        "left"
    } else {
        "right"
    };
    Ok(if group / 2 < n {
        format!("line[{}].{side}", group / 2 + 1)
    } else {
        format!("subagent.{side}")
    })
}
fn parse_item(text: &str) -> Result<toml_edit::Value> {
    let text = text.trim();
    let value = if text.starts_with('"') || text.starts_with('{') {
        text.parse::<toml_edit::Value>()
            .map_err(|e| e.to_string())?
    } else {
        toml_edit::Value::from(text)
    };
    let item: crate::config::Item = toml::from_str::<ItemWrapper>(&format!("item={value}"))
        .map_err(|e| format!("字段格式错误: {e}"))?
        .item;
    if crate::metrics::spec(&item.config().metric).is_none() {
        return Err("未知指标".into());
    }
    Ok(value)
}
#[derive(serde::Deserialize)]
struct ItemWrapper {
    item: crate::config::Item,
}
fn prompt(title: &str, initial: &str) -> Result<Option<String>> {
    let mut text = initial.to_string();
    loop {
        execute!(
            io::stdout(),
            cursor::MoveTo(0, 0),
            terminal::Clear(ClearType::All),
            cursor::Show
        )
        .map_err(|e| e.to_string())?;
        print!("{title}\r\nEnter 确认 · Esc 取消 · Backspace 删除\r\n\r\n{text}");
        io::stdout().flush().map_err(|e| e.to_string())?;
        let Event::Key(key) = event::read().map_err(|e| e.to_string())? else {
            continue;
        };
        match key.code {
            KeyCode::Esc => {
                execute!(io::stdout(), cursor::Hide).map_err(|e| e.to_string())?;
                return Ok(None);
            }
            KeyCode::Enter => {
                execute!(io::stdout(), cursor::Hide).map_err(|e| e.to_string())?;
                return Ok(Some(text));
            }
            KeyCode::Backspace => {
                text.pop();
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => text.push(c),
            _ => {}
        }
    }
}
