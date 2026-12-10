use codex_ccline::{
    Result, config::Config, install, mcp, render, runtime::Runtime, snapshot::Snapshot,
};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

const HELP: &str = "codex-ccline 0.4.2 — 基于 CCometixLine 2.0.1 的 Codex 原生状态栏

命令:
  preview                  显示内置样例（不是实时数据）
  edit                     交互式配置与实时样例预览
  watch --thread ID        独立终端面板，监控指定主会话的全部直属子代理
  update                   查询 GitHub 正式发布版本，不自动安装
  render --snapshot FILE   用真实 Codex StatuslineState JSON 渲染一次
  check                    检查配置，出错时返回非零退出码
  serve                    stdio MCP 服务，由 Codex 启动
  install                  安装并注册到 Codex；保留当前 provider 选择
  uninstall                移除注册并在本包被选中时切回默认，保留程序和配置

选项:
  --config FILE            显式指定显示配置；不接受缺失或非法配置
  --codex-home DIR          指定 Codex 数据目录（优先于 CODEX_HOME）
  --activate               install 时启用并选择本状态栏
  --subagents              preview 包含子代理样例
  --width N                preview 的左右布局宽度
  --thread ID              watch 绑定的主会话 ID，不按工作目录猜测
  --refresh-ms N           watch 数据读取间隔，500..60000 毫秒，默认 2000
  --once                   watch 读取并打印一次，无需交互式终端
  --json                   preview/render 输出 Codex UI JSON
  --plain                  preview/render 输出无颜色文本
  --version                显示版本

运行要求: Codex CLI >= 0.171.0；Git 字段需要 git；分页会话的时长需要 sqlite3。
model 默认将名称、effort、Fast 合并为一个 block；开启时加 fast，关闭时不加，缺失或未知时加 fast?。
默认不显示独立 Fast、Git 分支和累计缓存命中率；git/cache/fast 仍可手动添加。
可选 cache 显示累计输入 token 的命中率，不显示缓存过期倒计时。
主状态行支持 model/fast/dir/session_name/duration/git/context/cache/weekly/update。
fast 自动读取当前会话的 service_tier，不请求网络；缺失显示未提供，其他等级显示原值且不推测开关。
weekly 读取 Codex 账户七天额度快照，显示剩余百分比，不增加网络查询；重置时间已过显示待更新。
支持多行、子代理、13 种配色、plain/bracket/pill/powerline；自动左右对齐需要 Codex >=0.174.0。
subagent.display=summary 将子代理行改为数量总览；watch 面板不受底栏高度限制。
subagent.display=compact 在原生底栏横排子代理，每个上下两行；compact_columns=1..3 固定显示前几项并提示剩余数量，需要 Codex >=0.174.0。
所有底栏模式在成功确认没有可展示子代理时隐藏整个子代理区域；新任务出现后恢复。
子代理读取错误保持可见，按 refresh_ms 定期重读，成功恢复时记录到 MCP stderr。
子代理多行需要 Codex 全屏模式：/tui 或 tui.fullscreen_transcript=true；不要使用 --no-alt-screen。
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
    let mut preview_agents = false;
    let mut width = None;
    let mut parent_thread = None;
    let mut refresh_ms = None;
    let mut once = false;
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
            "--thread" => parent_thread = Some(args.next().ok_or("--thread 缺少主会话 ID")?),
            "--refresh-ms" => {
                refresh_ms = Some(
                    args.next()
                        .ok_or("--refresh-ms 缺少值")?
                        .parse::<u64>()
                        .map_err(|_| "--refresh-ms 必须为整数")?,
                )
            }
            "--once" => once = true,
            "--activate" => activate = true,
            "--subagents" => preview_agents = true,
            "--width" => {
                width = Some(
                    args.next()
                        .ok_or("--width 缺少值")?
                        .parse::<usize>()
                        .map_err(|_| "--width 必须为正整数")?,
                )
            }
            _ => return Err(format!("未知选项 {arg}")),
        }
    }
    if !codex_home.is_absolute() {
        return Err("Codex home 必须为绝对路径".into());
    }
    if json && plain {
        return Err("--json 与 --plain 不能同时使用".into());
    }
    if (preview_agents || width.is_some()) && command != "preview" {
        return Err("--subagents/--width 仅适用于 preview".into());
    }
    if width.is_some_and(|w| !(20..=1000).contains(&w)) {
        return Err("--width 必须为 20..1000".into());
    }
    if activate && command != "install" {
        return Err("--activate 仅适用于 install".into());
    }
    if command != "watch" && (parent_thread.is_some() || refresh_ms.is_some() || once) {
        return Err("--thread/--refresh-ms/--once 仅适用于 watch".into());
    }
    if command == "watch" && config_path.is_some() {
        return Err("watch 不使用底栏显示配置；刷新间隔请用 --refresh-ms".into());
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
        println!(
            "如需下方子代理行，请在 Codex /tui 中启用全屏模式；升级时保留的旧显示配置需要手动加入 [subagent]。"
        );
        return Ok(());
    }
    if command == "uninstall" {
        install::uninstall(&codex_home)?;
        println!("已移除 MCP 注册，保留程序和显示配置。");
        return Ok(());
    }
    if command == "update" {
        let release = codex_ccline::updates::fetch()?;
        println!(
            "{}",
            match codex_ccline::updates::display(&release)? {
                Some(s) => s,
                None if release.latest.is_none() => "尚无正式发布版本".into(),
                None => "当前已是最新正式版本或更新的开发版本".into(),
            }
        );
        return Ok(());
    }
    if command == "watch" {
        return codex_ccline::watch::run(
            &codex_home,
            &parent_thread.ok_or("watch 需要 --thread 主会话ID；可在主会话 /status 中查看")?,
            refresh_ms.unwrap_or(2000),
            once,
        );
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
    if command == "edit" {
        return codex_ccline::editor::run(&path);
    }
    let cfg = Config::load(&path)?;
    if command == "check" {
        println!("配置有效: {}", path.display());
        return Ok(());
    }
    let now = codex_ccline::now()?;
    if command == "preview" {
        eprintln!("以下为内置样例，不是真实会话数据。");
        let result = codex_ccline::demo(&cfg, width, preview_agents)?;
        return print_render(result, json, plain);
    }
    let (snapshot, local, children) = match command.as_str() {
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
                    && (!cfg.subagents_enabled() || data.children.is_some())
                {
                    break data;
                }
                if std::time::Instant::now() >= deadline {
                    return Err("等待本地会话/Git 数据超时，未用空结果继续".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            let mut children = Vec::new();
            if let Some(Ok(tasks)) = &data.children {
                for child in tasks {
                    if !child.visible(cfg.subagent.as_ref().is_some_and(|s| s.show_completed)) {
                        continue;
                    }
                    children.push(render::ChildView {
                        snapshot: child.snapshot.clone(),
                        local: runtime.child_local(child, &cfg)?,
                    });
                }
            }
            (s, data, children)
        }
        _ => return Err(format!("未知命令 {command}；使用 --help")),
    };
    let result = render::render_all(
        &snapshot,
        &cfg,
        &local,
        &children,
        now,
        Path::new(&home),
        None,
    )?;
    print_render(result, json, plain)
}
fn print_render(result: render::Rendered, json: bool, plain: bool) -> Result<()> {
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
