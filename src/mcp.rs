use crate::{Result, config::Config, render, runtime::Runtime, snapshot::Snapshot};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::PathBuf;

pub const SERVER: &str = "codex-ccline";
pub const TOOL: &str = "statusline";
pub const URI: &str = "ui://codex-ccline/footer";
const STATE: &str = "com.openai/codex-statusline-state";

pub fn serve(
    config_path: PathBuf,
    codex_home: PathBuf,
    home: PathBuf,
    input: impl BufRead,
    mut output: impl Write,
) -> Result<()> {
    let mut runtime = Runtime::new(codex_home)?;
    // Keep discovery available even when configuration is invalid.
    let config = Config::load(&config_path);
    let mut previous_diagnostics = Vec::new();
    for line in input.lines() {
        let line = line.map_err(|e| format!("读取 MCP 请求失败: {e}"))?;
        let request: Value = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(e) => {
                writeln!(
                    output,
                    "{}",
                    rpc_error(Value::Null, -32700, &format!("JSON 错误: {e}"))
                )
                .map_err(|e| e.to_string())?;
                output.flush().map_err(|e| e.to_string())?;
                continue;
            }
        };
        let id = request.get("id").cloned();
        let method = request["method"].as_str();
        if id.is_none() && method.is_some_and(|m| m.starts_with("notifications/")) {
            continue;
        }
        let id = id.unwrap_or(Value::Null);
        let p = &request["params"];
        let result: Result<Value> = (|| match method.ok_or("MCP 请求缺少 method")? {
            "initialize" => {
                let version = p["protocolVersion"]
                    .as_str()
                    .ok_or("initialize 缺少 protocolVersion")?;
                if !matches!(version, "2024-11-05" | "2025-03-26" | "2025-06-18") {
                    return Err(format!("不支持 MCP protocolVersion={version}"));
                }
                Ok(
                    json!({"protocolVersion":version,"capabilities":{"resources":{},"tools":{}},"serverInfo":{"name":SERVER,"version":env!("CARGO_PKG_VERSION")}}),
                )
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(
                json!({"tools":[{"name":TOOL,"title":"Codex CCometixLine","description":"CCometixLine-style native Codex footer","inputSchema":{"type":"object","properties":{}},"_meta":{"openai/ui":{"entrypoints":[{"type":"statusline","resourceUri":URI}]}}}]}),
            ),
            "resources/list" => {
                Ok(json!({"resources":[{"name":"footer","uri":URI,"mimeType":"application/json"}]}))
            }
            "resources/templates/list" => Ok(json!({"resourceTemplates":[]})),
            "tools/call" if p["name"] == TOOL => Ok(
                json!({"content":[{"type":"text","text":"在 /statusline 中选择 Codex CCometixLine。"}]}),
            ),
            "resources/read" if p["uri"] == URI => {
                let cfg = config.as_ref().map_err(|e| e.clone())?;
                let snapshot = Snapshot::parse(p["_meta"][STATE].clone())?;
                let local = runtime.read(&snapshot, cfg)?;
                let mut children = Vec::new();
                if let Some(Ok(tasks)) = &local.children {
                    for child in tasks {
                        if !child.visible(cfg.subagent.as_ref().is_some_and(|s| s.show_completed)) {
                            continue;
                        }
                        children.push(render::ChildView {
                            snapshot: child.snapshot.clone(),
                            local: runtime.child_local(child, cfg)?,
                        });
                    }
                }
                let rendered = render::render_all(
                    &snapshot,
                    cfg,
                    &local,
                    &children,
                    crate::now()?,
                    &home,
                    None,
                )?;
                if rendered.diagnostics != previous_diagnostics {
                    for message in &rendered.diagnostics {
                        eprintln!("codex-ccline [{}]: {message}", snapshot.thread.id);
                    }
                    previous_diagnostics = rendered.diagnostics.clone();
                }
                Ok(
                    json!({"contents":[{"uri":URI,"mimeType":"application/json","text":rendered.tree.to_string()}]}),
                )
            }
            name => Err(format!("不支持的 MCP 方法或参数: {name}")),
        })();
        let response = match result {
            Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
            Err(message) => {
                eprintln!("codex-ccline: {message}");
                rpc_error(id, -32603, &message)
            }
        };
        writeln!(output, "{response}").map_err(|e| format!("写入 MCP 响应失败: {e}"))?;
        output.flush().map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
