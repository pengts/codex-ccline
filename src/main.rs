use codex_ccline::{
    Result,
    config::Config,
    install, mcp, render,
    runtime::{GitInfo, LocalData, Runtime},
    snapshot::Snapshot,
};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

const HELP: &str = "codex-ccline 0.1.0 — 基于 CCometixLine 2.0.1 的 Codex 原生状态栏

命令:
  preview                  显示内置样例（不是实时数据）
  render --snapshot FILE   用真实 Codex StatuslineState JSON 渲染一次
  check                    检查配置，出错时返回非零退出码
  serve                    stdio MCP 服务，由 Codex 启动
  install                  安装并注册到 Codex；保留当前 provider 选择
  uninstall                移除注册并在本包被选中时切回默认，保留程序和配置

选项:
  --config FILE            显式指定显示配置；不接受缺失或非法配置
  --codex-home DIR          指定 Codex 数据目录（优先于 CODEX_HOME）
  --activate               install 时启用并选择本状态栏
  --json                   preview/render 输出 Codex UI JSON
  --plain                  preview/render 输出无颜色文本
  --version                显示版本

运行要求: Codex CLI >= 0.171.0；Git 字段需要 git；分页会话的时长需要 sqlite3。
缓存显示累计输入 token 的命中率，不显示缓存过期倒计时。
主状态行支持 model/dir/session_name/duration/git/context/cache。
第一版仅支持 plain + terminal 单行；无子代理独立行或自动更新源。
安装后重启 Codex，打开 /statusline 选择 Codex CCometixLine。
修改显示配置后重启 Codex 以重新加载。
会话起始时间只查询一次并缓存；尚未落盘时显示“未记录”，会话状态变化后重新查询。
数据读取失败会显示“错误”，详细原因写入 Codex 可查看的 MCP stderr。
";

fn main() {
    if let Err(e) = run() {
        eprintln!("codex-ccline: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "--help".into());
    if matches!(command.as_str(), "--help" | "-h" | "help") {
        print!("{HELP}");
        return Ok(());
    }
    if matches!(command.as_str(), "--version" | "-V") {
        println!("codex-ccline {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .ok_or("HOME/USERPROFILE 未设置")?;
    let mut codex_home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));
    let mut config_path = None;
    let mut snapshot_path = None;
    let mut json = false;
    let mut plain = false;
    let mut activate = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--config" => {
                config_path = Some(PathBuf::from(args.next().ok_or("--config 缺少路径")?))
            }
            "--codex-home" => {
                codex_home = PathBuf::from(args.next().ok_or("--codex-home 缺少目录")?)
            }
            "--snapshot" => {
                snapshot_path = Some(PathBuf::from(args.next().ok_or("--snapshot 缺少文件")?))
            }
            "--json" => json = true,
            "--plain" => plain = true,
            "--activate" => activate = true,
            _ => return Err(format!("未知选项 {arg}")),
        }
    }
    if !codex_home.is_absolute() {
        return Err("Codex home 必须为绝对路径".into());
    }
    if json && plain {
        return Err("--json 与 --plain 不能同时使用".into());
    }
    if activate && command != "install" {
        return Err("--activate 仅适用于 install".into());
    }
    if (json || plain) && !matches!(command.as_str(), "preview" | "render") {
        return Err("--json/--plain 仅适用于 preview/render".into());
    }
    if snapshot_path.is_some() && command != "render" {
        return Err("--snapshot 仅适用于 render".into());
    }
    if config_path.is_some() && command == "uninstall" {
        return Err("uninstall 不接受 --config".into());
    }
    if command == "install" {
        let binary = install::install(&codex_home, config_path.as_deref(), activate)?;
        println!(
            "已安装: {}\n配置: {}\n请重启 Codex，并在 /statusline 中选择 Codex CCometixLine。",
            binary.display(),
            binary.parent().unwrap().join("config.toml").display()
        );
        return Ok(());
    }
    if command == "uninstall" {
        install::uninstall(&codex_home)?;
        println!("已移除 MCP 注册，保留程序和显示配置。");
        return Ok(());
    }
    let path = config_path.unwrap_or_else(|| codex_home.join(mcp::SERVER).join("config.toml"));
    if command == "serve" {
        return mcp::serve(
            path,
            codex_home,
            home,
            std::io::stdin().lock(),
            std::io::stdout().lock(),
        );
    }
    let cfg = Config::load(&path)?;
    if command == "check" {
        println!("配置有效: {}", path.display());
        return Ok(());
    }
    let now = codex_ccline::now()?;
    let (snapshot, local) = match command.as_str() {
        "preview" => {
            eprintln!("以下为内置样例，不是真实会话数据。");
            let s = Snapshot::parse(
                serde_json::from_str(include_str!("../examples/snapshot.json"))
                    .map_err(|e| e.to_string())?,
            )?;
            let data = LocalData {
                started: Some(Ok(Some(now - 15 * 60))),
                git: Some(Ok(Some(GitInfo {
                    branch: "main".into(),
                    changed: 2,
                    conflicts: 0,
                    ahead: 1,
                    behind: 0,
                }))),
                refreshing: false,
            };
            (s, data)
        }
        "render" => {
            let source = snapshot_path.ok_or("render 需要 --snapshot FILE")?;
            let text = std::fs::read_to_string(&source)
                .map_err(|e| format!("{}: {e}", source.display()))?;
            let s = Snapshot::parse(serde_json::from_str(&text).map_err(|e| e.to_string())?)?;
            let mut runtime = Runtime::new(codex_home)?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            let data = loop {
                let data = runtime.read(&s, &cfg)?;
                if (!cfg.uses("duration") || data.started.is_some())
                    && (!cfg.uses("git") || data.git.is_some())
                {
                    break data;
                }
                if std::time::Instant::now() >= deadline {
                    return Err("等待本地会话/Git 数据超时，未用空结果继续".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            (s, data)
        }
        _ => return Err(format!("未知命令 {command}；使用 --help")),
    };
    let result = render::render(&snapshot, &cfg, &local, now, Path::new(&home))?;
    for message in &result.diagnostics {
        eprintln!("codex-ccline: {message}");
    }
    if json {
        println!("{}", result.tree);
    } else if plain || !std::io::stdout().is_terminal() {
        println!("{}", result.plain);
    } else {
        println!("{}", result.ansi);
    }
    Ok(())
}
