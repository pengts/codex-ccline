use crate::{
    Result,
    snapshot::{Agent, App, Context, Model, Snapshot, Thread, Total, Usage, Workspace},
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug)]
pub struct Child {
    pub id: String,
    pub label: String,
    pub status: String,
    pub started: Option<i64>,
    pub completed: Option<i64>,
    pub created: i64,
    pub snapshot: Snapshot,
    pub error: Option<String>,
    pub details: crate::activity::Details,
}
impl Child {
    pub fn active(&self) -> bool {
        matches!(self.status.as_str(), "running" | "starting")
    }
    pub fn visible(&self, show_completed: bool) -> bool {
        show_completed || self.active() || self.status == "failed" || self.error.is_some()
    }
    pub fn status_label(&self) -> &str {
        match self.status.as_str() {
            "running" => "运行中",
            "starting" => "启动中",
            "completed" => "已完成",
            "interrupted" => "已中断",
            "failed" => "失败",
            "closed" => "已关闭",
            _ => "状态未知",
        }
    }
}

pub fn summary(children: &[Child]) -> String {
    let mut counts = vec![format!("子代理 {}", children.len())];
    for (state, label) in [
        ("running", "运行"),
        ("starting", "启动"),
        ("completed", "完成"),
        ("failed", "失败"),
        ("interrupted", "中断"),
        ("closed", "关闭"),
        ("unknown", "未知"),
    ] {
        let count = children.iter().filter(|c| c.status == state).count();
        if count > 0 {
            counts.push(format!("{label} {count}"));
        }
    }
    let errors = children.iter().filter(|c| c.error.is_some()).count();
    if errors > 0 {
        counts.push(format!("读取错误 {errors}"));
    }
    counts.join(" · ")
}

#[derive(Deserialize)]
struct Row {
    id: String,
    edge_status: String,
    agent_path: Option<String>,
    agent_nickname: Option<String>,
    model: Option<String>,
    reasoning_effort: Option<String>,
    cwd: String,
    created_at: i64,
    rollout_path: String,
    history_mode: String,
}
#[derive(Deserialize)]
struct Turn {
    thread_id: String,
    turn_id: Option<String>,
    status: String,
    started_at: Option<i64>,
    completed_at: Option<i64>,
}

#[derive(Default, Clone)]
struct Log {
    path: PathBuf,
    offset: u64,
    verified: bool,
    status: Option<String>,
    started: Option<i64>,
    completed: Option<i64>,
    context: Option<Context>,
    total: Option<Total>,
    details: crate::activity::Details,
}
#[derive(Default)]
pub struct Reader {
    logs: HashMap<String, Log>,
    errors: HashMap<String, String>,
}

pub fn query(db: &Path, sql: &str) -> Result<Vec<Value>> {
    let output = Command::new("sqlite3")
        .args(["-readonly", "-json", "-cmd", ".timeout 500"])
        .arg(db)
        .arg(sql)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("启动 sqlite3 失败: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "{}: {}",
            db.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    if output.stdout.is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_slice(&output.stdout).map_err(|e| format!("SQLite JSON 错误: {e}"))
}
pub fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

impl Reader {
    pub fn read(&mut self, home: &Path, parent: &str, telemetry: bool) -> Result<Vec<Child>> {
        self.read_inner(home, parent, telemetry, false)
    }

    pub fn read_details(&mut self, home: &Path, parent: &str) -> Result<Vec<Child>> {
        self.read_inner(home, parent, true, true)
    }

    fn read_inner(
        &mut self,
        home: &Path,
        parent: &str,
        telemetry: bool,
        details: bool,
    ) -> Result<Vec<Child>> {
        let state = home.join("state_5.sqlite");
        if !state.try_exists().map_err(|e| e.to_string())? {
            return Err("子代理需要 state_5.sqlite 的精确父子关系，未按目录猜测任务".into());
        }
        let sql = format!(
            "SELECT t.id,e.status AS edge_status,t.agent_path,t.agent_nickname,t.model,t.reasoning_effort,t.cwd,t.created_at,t.rollout_path,t.history_mode FROM thread_spawn_edges e LEFT JOIN threads t ON t.id=e.child_thread_id WHERE e.parent_thread_id={} ORDER BY t.created_at,t.id;",
            quoted(parent)
        );
        let rows = query(&state, &sql)?
            .into_iter()
            .map(serde_json::from_value)
            .collect::<std::result::Result<Vec<Row>, _>>()
            .map_err(|e| format!("子代理元数据缺失或格式错误: {e}"))?;
        if rows.len() > 128 {
            return Err("当前会话超过 128 个直属子代理，请清理后重启；未截断任务列表".into());
        }
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let history = home.join("thread_history_1.sqlite");
        let indexed: Vec<_> = rows
            .iter()
            .filter(|r| r.history_mode == "paginated")
            .map(|r| quoted(&r.id))
            .collect();
        let mut turns = HashMap::new();
        if !indexed.is_empty() {
            if !history.try_exists().map_err(|e| e.to_string())? {
                return Err("分页子代理缺少 thread_history_1.sqlite，无法判断运行状态".into());
            }
            let turn_id = if details { ",turn_id" } else { "" };
            let sql = format!(
                "SELECT thread_id,status,started_at,completed_at{turn_id} FROM thread_turns t WHERE thread_id IN ({}) AND rollout_ordinal=(SELECT MAX(rollout_ordinal) FROM thread_turns x WHERE x.thread_id=t.thread_id);",
                indexed.join(",")
            );
            for value in query(&history, &sql)? {
                let turn: Turn = serde_json::from_value(value)
                    .map_err(|e| format!("子代理回合记录错误: {e}"))?;
                if turns.insert(turn.thread_id.clone(), turn).is_some() {
                    return Err("同一子代理出现多个最新回合，未选择任意一条".into());
                }
            }
        }
        let mut activities = if details && !turns.is_empty() {
            let targets = turns
                .values()
                .map(|turn| {
                    Ok((
                        turn.thread_id.clone(),
                        turn.turn_id
                            .clone()
                            .ok_or_else(|| format!("{} 缺少 turn_id", turn.thread_id))?,
                    ))
                })
                .collect::<Result<Vec<_>>>()?;
            crate::activity::read_history(&history, &targets)?
        } else {
            HashMap::new()
        };
        let mut children = Vec::new();
        for row in rows {
            let paginated = row.history_mode == "paginated";
            let mut child = self.child(row, &mut turns, telemetry, details)?;
            if paginated
                && details
                && let Some(detail) = activities.remove(&child.id)
            {
                child.details = detail;
            }
            children.push(child);
        }
        Ok(children)
    }

    fn child(
        &mut self,
        row: Row,
        turns: &mut HashMap<String, Turn>,
        telemetry: bool,
        details: bool,
    ) -> Result<Child> {
        if !matches!(row.edge_status.as_str(), "open" | "closed") {
            return Err(format!("{}: 未知父子关系状态 {}", row.id, row.edge_status));
        }
        let mut error = None;
        let mut log = None;
        let path = Path::new(&row.rollout_path);
        if row.history_mode == "legacy"
            || (telemetry && path.try_exists().map_err(|e| e.to_string())?)
        {
            if let Some(previous) = self.errors.get(&row.id) {
                error = Some(previous.clone());
            } else {
                let mut next = self.logs.get(&row.id).cloned().unwrap_or_default();
                match read_log(
                    path,
                    &row.id,
                    &mut next,
                    details && row.history_mode == "legacy",
                ) {
                    Ok(()) => {
                        self.logs.insert(row.id.clone(), next);
                        log = self.logs.get(&row.id);
                    }
                    Err(e) => {
                        self.errors.insert(row.id.clone(), e.clone());
                        error = Some(e);
                    }
                }
            }
        }
        let (status, started, completed) = match row.history_mode.as_str() {
            "paginated" => match turns.remove(&row.id) {
                Some(t) => {
                    let status = match t.status.as_str() {
                        "inProgress" => "running",
                        "completed" => "completed",
                        "interrupted" => "interrupted",
                        "failed" => "failed",
                        other => return Err(format!("{}: 未知回合状态 {other}", row.id)),
                    };
                    (status.to_string(), t.started_at, t.completed_at)
                }
                None => ("starting".into(), None, None),
            },
            "legacy" => match &log {
                Some(l) => (
                    l.status.clone().unwrap_or_else(|| "starting".into()),
                    l.started,
                    l.completed,
                ),
                None => ("unknown".into(), None, None),
            },
            other => return Err(format!("{}: 不支持 history_mode={other}", row.id)),
        };
        let status = if row.edge_status == "closed" {
            "closed".into()
        } else {
            status
        };
        if status == "running" && started.is_none() {
            return Err(format!("{}: 运行中的回合缺少 started_at", row.id));
        }
        if matches!(status.as_str(), "completed" | "failed" | "interrupted") && completed.is_none()
        {
            return Err(format!("{}: 结束的回合缺少 completed_at", row.id));
        }
        if completed
            .zip(started)
            .is_some_and(|(end, start)| end < start)
        {
            return Err(format!("{}: 回合结束时间早于开始", row.id));
        }
        let context = log
            .as_ref()
            .and_then(|l| l.context.clone())
            .unwrap_or(Context {
                context_window_size: None,
                used_tokens: None,
                used_percentage: None,
            });
        let total = log.as_ref().and_then(|l| l.total.clone());
        let label = row
            .agent_path
            .as_ref()
            .or(row.agent_nickname.as_ref())
            .unwrap_or(&row.id)
            .clone();
        crate::config::visible_text(&label, "task.label")?;
        let model = match row.model {
            Some(m) => m,
            None => "未提供".into(),
        };
        crate::config::visible_text(&model, "子代理 model")?;
        crate::config::visible_text(&row.cwd, "子代理 cwd")?;
        if !Path::new(&row.cwd).is_absolute() {
            return Err("子代理 cwd 必须为绝对路径".into());
        }
        let snapshot = Snapshot {
            account: None,
            app: App {
                cli_version: "0.172.0".into(),
            },
            thread: Thread {
                id: row.id.clone(),
                name: Some(label.clone()),
                agent: Agent {
                    state: status.clone(),
                },
                model: Model {
                    display_name: model,
                    reasoning_level: row.reasoning_effort,
                    service_tier: None,
                    service_tier_display_name: None,
                },
                workspace: Workspace { cwd: row.cwd },
                usage: Usage { context, total },
            },
        };
        Ok(Child {
            id: row.id,
            label,
            status,
            started,
            completed,
            created: row.created_at,
            snapshot,
            error,
            details: log.map(|l| l.details.clone()).unwrap_or_default(),
        })
    }
}

fn stamp(v: &Value) -> Result<i64> {
    chrono::DateTime::parse_from_rfc3339(v.as_str().ok_or("记录缺少 timestamp")?)
        .map(|t| t.timestamp())
        .map_err(|e| format!("timestamp 错误: {e}"))
}
fn read_log(path: &Path, id: &str, log: &mut Log, details: bool) -> Result<()> {
    if !log.path.as_os_str().is_empty() && log.path != path {
        return Err(format!("{id}: rollout 路径改变，请重启状态栏"));
    }
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    if size < log.offset {
        return Err(format!("{} 已缩短，未沿用旧数据", path.display()));
    }
    if size - log.offset > 8 * 1024 * 1024 {
        return Err(format!(
            "{} 待读取内容超过 8 MiB，请移除子代理 context/cache 或检查日志",
            path.display()
        ));
    }
    let mut reader = BufReader::new(file);
    reader
        .seek(SeekFrom::Start(log.offset))
        .map_err(|e| e.to_string())?;
    let mut consumed = 0;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        if !line.ends_with('\n') {
            return Err(format!(
                "{}: 末条记录尚未完整写入，未使用不完整数据",
                path.display()
            ));
        }
        consumed += n;
        let v: Value = serde_json::from_str(&line)
            .map_err(|e| format!("{}: JSON 错误 {e}", path.display()))?;
        if !log.verified {
            if v["type"] != "session_meta" || v["payload"]["id"] != id {
                return Err(format!("{}: 会话 ID 不一致", path.display()));
            }
            log.verified = true;
        }
        let p = &v["payload"];
        if details {
            crate::activity::read_rollout(&v, &mut log.details)
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        if v["type"] == "event_msg" {
            match p["type"].as_str() {
                Some("task_started" | "turn_started") => {
                    log.status = Some("running".into());
                    log.started = Some(stamp(&v["timestamp"])?);
                    log.completed = None;
                }
                Some("task_complete" | "turn_complete") => {
                    log.status = Some("completed".into());
                    log.completed = Some(stamp(&v["timestamp"])?);
                }
                Some("turn_aborted") => {
                    log.status = Some("interrupted".into());
                    log.completed = Some(stamp(&v["timestamp"])?);
                }
                Some("token_count") => {
                    let info = &p["info"];
                    if !info.is_null() {
                        let tokens = info["last_token_usage"]["total_tokens"]
                            .as_u64()
                            .ok_or("子代理 token_count 缺少 last_token_usage.total_tokens")?;
                        let window = info["model_context_window"]
                            .as_u64()
                            .filter(|n| *n > 0)
                            .ok_or("子代理 token_count 缺少有效 model_context_window")?;
                        let input = info["total_token_usage"]["input_tokens"]
                            .as_u64()
                            .ok_or("子代理累计 input_tokens 缺失")?;
                        let cached = info["total_token_usage"]["cached_input_tokens"]
                            .as_u64()
                            .ok_or("子代理累计 cached_input_tokens 缺失")?;
                        if cached > input {
                            return Err("子代理缓存计数超过输入计数".into());
                        }
                        log.context = Some(Context {
                            context_window_size: Some(window),
                            used_tokens: Some(tokens),
                            // Codex 0.172's TokenUsage::percent_of_context_window_remaining.
                            // The fixed 12k baseline is part of that host's display definition.
                            used_percentage: Some(context_percent(tokens, window)),
                        });
                        log.total = Some(Total {
                            total_input_tokens: input,
                            cache_read_input_tokens: cached,
                        });
                    }
                }
                Some("context_compacted") => {
                    log.context = None;
                }
                _ => {}
            }
        }
        if v["type"] == "compacted" {
            log.context = None;
        }
    }
    log.path = path.into();
    log.offset += consumed as u64;
    Ok(())
}

fn context_percent(tokens: u64, window: u64) -> f64 {
    if window <= 12_000 {
        return 100.0;
    }
    let effective = window - 12_000;
    let used = tokens.saturating_sub(12_000);
    let remaining = effective.saturating_sub(used);
    100.0 - (remaining as f64 / effective as f64 * 100.0).round()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn open_edges_are_not_running_turns() {
        let child = Child {
            id: "c".into(),
            label: "c".into(),
            status: "completed".into(),
            started: Some(1),
            completed: Some(2),
            created: 1,
            error: None,
            details: crate::activity::Details::default(),
            snapshot: Snapshot::parse(
                serde_json::from_str(include_str!("../examples/snapshot.json")).unwrap(),
            )
            .unwrap(),
        };
        assert!(!child.active());
    }
}
