pub mod activity;
pub mod config;
pub mod editor;
pub mod install;
pub mod mcp;
pub mod metrics;
pub mod render;
pub mod runtime;
pub mod snapshot;
pub mod style;
pub mod subagents;
pub mod updates;
pub mod watch;
pub mod widgets;

pub type Result<T> = std::result::Result<T, String>;

pub fn now() -> Result<i64> {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| format!("系统时间早于 UNIX epoch: {e}"))?
        .as_secs();
    i64::try_from(seconds).map_err(|e| format!("系统时间无法表示: {e}"))
}

pub fn demo(cfg: &config::Config, width: Option<usize>, agents: bool) -> Result<render::Rendered> {
    use runtime::{GitInfo, LocalData};
    let mut s = snapshot::Snapshot::parse(
        serde_json::from_str(include_str!("../examples/snapshot.json"))
            .map_err(|e| e.to_string())?,
    )?;
    s.app.cli_version = "0.174.0".into();
    let now = now()?;
    let mut local = LocalData {
        started: Some(Ok(Some(now - 900))),
        git: Some(Ok(Some(GitInfo {
            branch: "main".into(),
            changed: 2,
            conflicts: 0,
            ahead: 1,
            behind: 0,
        }))),
        update: Some(Ok(updates::Release {
            checked_at: now,
            latest: Some("0.5.0".into()),
        })),
        children: Some(Ok(Vec::new())),
        ..LocalData::default()
    };
    let mut views = Vec::new();
    let mut children = Vec::new();
    if agents && cfg.subagents_enabled() {
        for (i, name) in ["/root/layout", "/root/git_field", "/root/duration"]
            .iter()
            .enumerate()
        {
            let mut child = s.clone();
            child.thread.id = format!("demo-child-{i}");
            child.thread.name = Some(name.to_string());
            // The local child records do not report service tier; never inherit the parent's.
            child.thread.model.service_tier = None;
            child.thread.model.service_tier_display_name = None;
            let task = subagents::Child {
                id: child.thread.id.clone(),
                label: name.to_string(),
                status: "running".into(),
                started: Some(now - 65),
                completed: None,
                created: now - 65,
                snapshot: child.clone(),
                error: None,
                details: activity::Details {
                    task: Some(activity::Record {
                        text: ["修改布局", "执行 Git 字段测试", "检查计时逻辑"][i].into(),
                        at: now - 65,
                    }),
                    activity: Some(activity::Record {
                        text: ["消息: 修改布局", "命令: cargo test", "消息: 检查计时逻辑"][i]
                            .into(),
                        at: now - 5,
                    }),
                },
            };
            let data = LocalData {
                started: Some(Ok(Some(now - 65))),
                git: local.git.clone(),
                task: Some(task.clone()),
                ..LocalData::default()
            };
            views.push(render::ChildView {
                snapshot: child,
                local: data,
            });
            children.push(task);
        }
    }
    local.children = Some(Ok(children));
    render::render_all(
        &s,
        cfg,
        &local,
        &views,
        now,
        std::path::Path::new("/demo"),
        width,
    )
}
