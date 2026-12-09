use crate::{Result, config, mcp};
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, InlineTable, Item, Table, Value, value};

fn read_document(path: &Path) -> Result<DocumentMut> {
    match std::fs::read_to_string(path) {
        Ok(text) => text
            .parse()
            .map_err(|e| format!("{} TOML 错误: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(DocumentMut::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}
fn ensure_table<'a>(doc: &'a mut DocumentMut, key: &str) -> Result<&'a mut Table> {
    if !doc.contains_key(key) {
        doc[key] = Item::Table(Table::new());
    }
    doc[key]
        .as_table_mut()
        .ok_or_else(|| format!("[{key}] 必须是 TOML 表，未覆盖原值"))
}
fn write_document(path: &Path, doc: &DocumentMut) -> Result<()> {
    let temp = path.with_extension("toml.codex-ccline-tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut f = options
        .open(&temp)
        .map_err(|e| format!("{}: {e}", temp.display()))?;
    use std::io::Write;
    f.write_all(doc.to_string().as_bytes())
        .map_err(|e| e.to_string())?;
    drop(f);
    std::fs::rename(&temp, path).map_err(|e| format!("保存 {} 失败: {e}", path.display()))
}
pub fn install(codex_home: &Path, source_config: Option<&Path>, activate: bool) -> Result<PathBuf> {
    if !codex_home.is_absolute() {
        return Err("--codex-home 必须为绝对路径".into());
    }
    let dir = codex_home.join(mcp::SERVER);
    let binary = dir.join(if cfg!(windows) {
        "codex-ccline.exe"
    } else {
        "codex-ccline"
    });
    let path = codex_home.join("config.toml");
    let cfg_path = dir.join("config.toml");
    let mut doc = read_document(&path)?;
    if let Some(existing) = doc.get("mcp_servers").and_then(|v| v.get(mcp::SERVER)) {
        let command = existing.get("command").and_then(Item::as_str);
        if command != binary.to_str() {
            return Err("已有同名 MCP 服务，安装停止；未覆盖该服务".into());
        }
    }
    if activate
        && doc
            .get("features")
            .and_then(|f| f.get("tui_extensions_statusline"))
            .and_then(Item::as_bool)
            == Some(false)
    {
        return Err("Custom status line 已被显式禁用，请先在 /experimental 中启用".into());
    }
    let config_text = if let Some(source) = source_config {
        std::fs::read_to_string(source).map_err(|e| format!("{}: {e}", source.display()))?
    } else if cfg_path.try_exists().map_err(|e| e.to_string())? {
        std::fs::read_to_string(&cfg_path).map_err(|e| e.to_string())?
    } else {
        config::DEFAULT.into()
    };
    config::Config::parse(&config_text)?;
    let mut registration = Table::new();
    registration["command"] = value(binary.to_str().ok_or("安装路径非 UTF-8")?);
    let mut args = toml_edit::Array::new();
    for s in [
        "serve",
        "--config",
        cfg_path.to_str().ok_or("配置路径非 UTF-8")?,
        "--codex-home",
        codex_home.to_str().ok_or("Codex 路径非 UTF-8")?,
    ] {
        args.push(s);
    }
    registration["args"] = value(args);
    ensure_table(&mut doc, "mcp_servers")?[mcp::SERVER] = Item::Table(registration);
    if activate {
        ensure_table(&mut doc, "features")?["tui_extensions_statusline"] = value(true);
        let mut provider = InlineTable::new();
        provider.insert("server", Value::from(mcp::SERVER));
        provider.insert("tool", Value::from(mcp::TOOL));
        ensure_table(&mut doc, "tui")?["status_line_provider"] = value(provider);
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    if current != binary {
        let temp_binary = dir.join("codex-ccline.installing");
        if temp_binary.try_exists().map_err(|e| e.to_string())? {
            return Err(format!(
                "存在未完成安装文件 {}，请检查后再试",
                temp_binary.display()
            ));
        }
        std::fs::copy(&current, &temp_binary).map_err(|e| format!("复制程序失败: {e}"))?;
        std::fs::rename(&temp_binary, &binary).map_err(|e| format!("安装程序失败: {e}"))?;
    }
    std::fs::write(&cfg_path, config_text).map_err(|e| e.to_string())?;
    write_document(&path, &doc)?;
    Ok(binary)
}

pub fn uninstall(codex_home: &Path) -> Result<()> {
    let path = codex_home.join("config.toml");
    let mut doc = read_document(&path)?;
    if let Some(servers) = doc.get_mut("mcp_servers") {
        let servers = servers.as_table_mut().ok_or("mcp_servers 不是表")?;
        if let Some(server) = servers.get(mcp::SERVER) {
            let expected = codex_home.join(mcp::SERVER).join(if cfg!(windows) {
                "codex-ccline.exe"
            } else {
                "codex-ccline"
            });
            if server.get("command").and_then(Item::as_str) != expected.to_str() {
                return Err("同名 MCP 服务的启动命令已改变，未删除该服务".into());
            }
        }
        servers.remove(mcp::SERVER);
    }
    if let Some(tui) = doc.get_mut("tui") {
        let tui = tui.as_table_mut().ok_or("tui 不是表")?;
        let ours = tui
            .get("status_line_provider")
            .and_then(Item::as_inline_table)
            .and_then(|v| v.get("server"))
            .and_then(Value::as_str)
            == Some(mcp::SERVER);
        if ours {
            tui["status_line_provider"] = value("default");
        }
    }
    write_document(&path, &doc)?;
    // Keep the executable and user's display configuration for reuse.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn install_preserves_other_settings_and_uninstall_preserves_later_selection() {
        let root = std::env::temp_dir().join(format!("ccline-install-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let p = root.join("config.toml");
        std::fs::write(
            &p,
            "# user's comment\nmodel = 'test-model'\n[tui]\nstatus_line=['model']\n",
        )
        .unwrap();
        install(&root, None, true).unwrap();
        let mut doc = read_document(&p).unwrap();
        assert_eq!(doc["model"].as_str(), Some("test-model"));
        assert!(
            std::fs::read_to_string(&p)
                .unwrap()
                .contains("# user's comment")
        );
        doc["tui"]["status_line_provider"] = value("default");
        write_document(&p, &doc).unwrap();
        uninstall(&root).unwrap();
        let doc = read_document(&p).unwrap();
        assert_eq!(doc["tui"]["status_line_provider"].as_str(), Some("default"));
        assert_eq!(doc["tui"]["status_line"].as_array().unwrap().len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }
}
