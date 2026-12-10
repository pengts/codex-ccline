//! Read recorded activity; never infer what an agent is doing from its name.
use crate::{
    Result,
    subagents::{query, quoted},
};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashMap, path::Path};

#[derive(Clone, Debug)]
pub struct Record {
    pub text: String,
    pub at: i64,
}

#[derive(Clone, Debug, Default)]
pub struct Details {
    pub task: Option<Record>,
    pub activity: Option<Record>,
}

#[derive(Deserialize)]
struct HistoryItem {
    thread_id: String,
    slot: String,
    item_type: String,
    item_json: String,
    created_at_ms: i64,
    started_at_ms: Option<i64>,
    completed_at_ms: Option<i64>,
}

pub fn read_history(db: &Path, turns: &[(String, String)]) -> Result<HashMap<String, Details>> {
    // Two indexed lookups per child, restricted to its latest turn. Reading the
    // latest row again also observes in-place updates to a running tool call.
    let columns =
        "i.thread_id,i.item_type,i.item_json,i.created_at_ms,i.started_at_ms,i.completed_at_ms";
    let targets = turns
        .iter()
        .map(|(thread, turn)| format!("({},{})", quoted(thread), quoted(turn)))
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "WITH targets(thread_id,turn_id) AS (VALUES {targets}), picked AS (
         SELECT t.thread_id,t.turn_id,'task' AS slot,(SELECT i.rollout_ordinal FROM thread_items i WHERE i.thread_id=t.thread_id AND i.turn_id=t.turn_id AND i.item_type='userMessage' ORDER BY i.rollout_ordinal DESC LIMIT 1) AS ordinal FROM targets t
         UNION ALL SELECT t.thread_id,t.turn_id,'activity' AS slot,(SELECT i.rollout_ordinal FROM thread_items i WHERE i.thread_id=t.thread_id AND i.turn_id=t.turn_id AND i.item_type!='userMessage' ORDER BY i.rollout_ordinal DESC LIMIT 1) AS ordinal FROM targets t)
         SELECT {columns},p.slot FROM picked p JOIN thread_items i ON i.thread_id=p.thread_id AND i.turn_id=p.turn_id AND i.rollout_ordinal=p.ordinal;"
    );
    let mut result: HashMap<String, Details> = HashMap::new();
    for value in query(db, &sql)? {
        let row: HistoryItem =
            serde_json::from_value(value).map_err(|e| format!("子代理活动记录格式错误: {e}"))?;
        let parse = || -> Result<Record> {
            let item: Value = serde_json::from_str(&row.item_json).map_err(|e| e.to_string())?;
            if required(&item, "type")? != row.item_type {
                return Err("item_type 与 item_json.type 不一致".into());
            }
            if row.created_at_ms < 0
                || row.started_at_ms.is_some_and(|t| t < 0)
                || row.completed_at_ms.is_some_and(|t| t < 0)
                || row
                    .completed_at_ms
                    .zip(row.started_at_ms)
                    .is_some_and(|(end, start)| end < start)
            {
                return Err("活动时间无效或结束时间早于开始".into());
            }
            Ok(Record {
                text: describe_item(&item)?,
                at: row
                    .completed_at_ms
                    .or(row.started_at_ms)
                    .unwrap_or(row.created_at_ms)
                    / 1000,
            })
        };
        let record = parse().map_err(|e| format!("{} 的 {} 记录: {e}", row.thread_id, row.slot))?;
        let details = result.entry(row.thread_id).or_default();
        let target = match row.slot.as_str() {
            "task" => &mut details.task,
            "activity" => &mut details.activity,
            _ => return Err("未知活动查询分组".into()),
        };
        if target.replace(record).is_some() {
            return Err("子代理存在多条最新活动，无法唯一确定".into());
        }
    }
    Ok(result)
}

fn required<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("活动缺少有效 {key}"))
}

fn content(v: &Value) -> Result<String> {
    let parts = v.as_array().ok_or("消息 content 必须为数组")?;
    if parts.is_empty() {
        return Err("消息 content 为空".into());
    }
    parts
        .iter()
        .map(|part| {
            let kind = required(part, "type")?;
            match kind {
                "text" | "input_text" | "output_text" => Ok(required(part, "text")?.to_owned()),
                _ => Ok(format!("[非文本内容: {kind}]")),
            }
        })
        .collect::<Result<Vec<_>>>()
        .map(|v| v.join("\n"))
}

fn describe_item(item: &Value) -> Result<String> {
    Ok(match required(item, "type")? {
        "userMessage" => content(&item["content"])?,
        "agentMessage" => format!("消息: {}", required(item, "text")?),
        "commandExecution" => format!(
            "命令 [{}]: {}",
            required(item, "status")?,
            required(item, "command")?
        ),
        "mcpToolCall" => format!(
            "工具 [{}]: {} / {}",
            required(item, "status")?,
            required(item, "server")?,
            required(item, "tool")?
        ),
        "dynamicToolCall" | "collabAgentToolCall" => format!(
            "工具 [{}]: {}",
            required(item, "status")?,
            required(item, "tool")?
        ),
        "fileChange" => {
            let changes = item["changes"]
                .as_array()
                .ok_or("fileChange 缺少 changes")?;
            let paths = changes
                .iter()
                .map(|c| required(c, "path"))
                .collect::<Result<Vec<_>>>()?;
            format!(
                "文件修改 [{}]: {}",
                required(item, "status")?,
                paths.join(", ")
            )
        }
        "plan" => format!("计划: {}", required(item, "text")?),
        "reasoning" => "推理记录（不展示内容）".into(),
        other => format!("记录类型: {other}（尚未支持详情）"),
    })
}

pub fn read_rollout(event: &Value, details: &mut Details) -> Result<()> {
    let payload = &event["payload"];
    let outer = required(event, "type")?;
    if !matches!(outer, "event_msg" | "response_item") {
        return Ok(());
    }
    let kind = required(payload, "type")?;
    if outer == "event_msg" && matches!(kind, "task_started" | "turn_started") {
        *details = Details::default();
        return Ok(());
    }
    let message = match (outer, kind) {
        ("event_msg", "user_message") => Some((true, required(payload, "message")?.to_owned())),
        ("event_msg", "agent_message") => {
            Some((false, format!("消息: {}", required(payload, "message")?)))
        }
        ("response_item", "message") => match required(payload, "role")? {
            "user" => Some((true, content(&payload["content"])?)),
            "assistant" => Some((false, format!("消息: {}", content(&payload["content"])?))),
            // Developer/system instructions are not the assigned user task.
            "developer" | "system" => None,
            role => return Err(format!("未知消息角色 {role}")),
        },
        ("response_item", "function_call" | "custom_tool_call") => {
            Some((false, format!("工具调用: {}", required(payload, "name")?)))
        }
        ("response_item", "function_call_output" | "custom_tool_call_output") => Some((
            false,
            format!("工具返回: {}", required(payload, "call_id")?),
        )),
        ("response_item", "reasoning") => Some((false, "推理记录（不展示内容）".into())),
        ("response_item", other) => Some((false, format!("记录类型: {other}（尚未支持详情）"))),
        _ => None,
    };
    if let Some((task, text)) = message {
        let at = chrono::DateTime::parse_from_rfc3339(required(event, "timestamp")?)
            .map_err(|e| format!("活动 timestamp 错误: {e}"))?
            .timestamp();
        let record = Record { text, at };
        if task {
            details.task = Some(record);
        } else {
            details.activity = Some(record);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn malformed_known_items_fail_and_unknown_types_stay_visible() {
        assert!(describe_item(&json!({"type":"commandExecution","status":"completed"})).is_err());
        assert!(
            describe_item(&json!({"type":"newActivity"}))
                .unwrap()
                .contains("尚未支持")
        );
        assert_eq!(
            describe_item(&json!({"type":"reasoning","content":"private"})).unwrap(),
            "推理记录（不展示内容）"
        );
    }

    #[test]
    fn rollout_reads_messages_and_clears_previous_turn_activity() {
        let mut details = Details::default();
        read_rollout(&json!({"type":"response_item","timestamp":"2026-12-10T00:00:00Z","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"修复布局"}]}}), &mut details).unwrap();
        read_rollout(&json!({"type":"response_item","timestamp":"2026-12-10T00:00:01Z","payload":{"type":"function_call","name":"exec_command"}}), &mut details).unwrap();
        assert_eq!(details.task.as_ref().unwrap().text, "修复布局");
        assert_eq!(
            details.activity.as_ref().unwrap().text,
            "工具调用: exec_command"
        );
        read_rollout(
            &json!({"type":"event_msg","payload":{"type":"task_started"}}),
            &mut details,
        )
        .unwrap();
        assert!(details.activity.is_none() && details.task.is_none());
    }
}
