use crate::{Result, config::Config, snapshot::Snapshot};
use chrono::DateTime;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct GitInfo {
    pub branch: String,
    pub changed: usize,
    pub conflicts: usize,
    pub ahead: u64,
    pub behind: u64,
}
#[derive(Default, Clone)]
pub struct LocalData {
    pub started: Option<Result<Option<i64>>>,
    pub git: Option<Result<Option<GitInfo>>>,
    pub children: Option<Result<Vec<crate::subagents::Child>>>,
    pub update: Option<Result<crate::updates::Release>>,
    pub task: Option<crate::subagents::Child>,
}

enum Job {
    Session(String),
    Git(String, u64),
    Children(String, bool, bool),
}
enum Update {
    Session(String, Result<Option<i64>>),
    Git(String, Result<Option<GitInfo>>),
    Children(String, Result<Vec<crate::subagents::Child>>),
}
struct SessionEntry {
    value: Option<Result<Option<i64>>>,
    observed_state: String,
    pending: bool,
}
struct GitEntry {
    value: Option<Result<Option<GitInfo>>>,
    pending: bool,
    updated: Option<Instant>,
}
struct ChildrenEntry {
    value: Option<Result<Vec<crate::subagents::Child>>>,
    pending: bool,
    updated: Option<Instant>,
}
pub struct Runtime {
    jobs: SyncSender<Job>,
    updates: Receiver<Update>,
    sessions: HashMap<String, SessionEntry>,
    git: HashMap<String, GitEntry>,
    children: HashMap<String, ChildrenEntry>,
    monitor: Option<crate::updates::Monitor>,
    codex_home: PathBuf,
}

impl Runtime {
    pub fn new(codex_home: PathBuf) -> Result<Self> {
        let (jobs, requests) = mpsc::sync_channel(32);
        let (sender, updates) = mpsc::channel();
        let worker_home = codex_home.clone();
        std::thread::Builder::new()
            .name("ccline-local-data".into())
            .spawn(move || {
                let codex_home = worker_home;
                let mut reader = crate::subagents::Reader::default();
                for job in requests {
                    let result = match job {
                        Job::Session(id) => {
                            let value = session_start(&codex_home, &id);
                            Update::Session(id, value)
                        }
                        Job::Git(cwd, timeout) => {
                            let value = git_status_with_timeout(Path::new(&cwd), timeout);
                            Update::Git(cwd, value)
                        }
                        Job::Children(parent, telemetry, details) => {
                            let value = if details {
                                reader.read_details(&codex_home, &parent)
                            } else {
                                reader.read(&codex_home, &parent, telemetry)
                            };
                            Update::Children(parent, value)
                        }
                    };
                    if sender.send(result).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| format!("无法启动本地数据线程: {e}"))?;
        Ok(Self {
            jobs,
            updates,
            sessions: HashMap::new(),
            git: HashMap::new(),
            children: HashMap::new(),
            monitor: None,
            codex_home,
        })
    }

    pub fn read(&mut self, state: &Snapshot, cfg: &Config) -> Result<LocalData> {
        while let Ok(update) = self.updates.try_recv() {
            match update {
                Update::Session(id, value) => {
                    if let Some(entry) = self.sessions.get_mut(&id) {
                        entry.value = Some(value);
                        entry.pending = false;
                    }
                }
                Update::Children(id, value) => {
                    let had_error = self
                        .children
                        .get(&id)
                        .and_then(|e| e.value.as_ref())
                        .is_some_and(|value| match value {
                            Err(_) => true,
                            Ok(children) => children.iter().any(|c| c.error.is_some()),
                        });
                    if had_error
                        && value
                            .as_ref()
                            .is_ok_and(|children| children.iter().all(|c| c.error.is_none()))
                    {
                        eprintln!("codex-ccline [{id}]: subagent: 读取已恢复");
                    }
                    self.children.insert(
                        id,
                        ChildrenEntry {
                            value: Some(value),
                            pending: false,
                            updated: Some(Instant::now()),
                        },
                    );
                }
                Update::Git(cwd, value) => {
                    self.git.insert(
                        cwd,
                        GitEntry {
                            value: Some(value),
                            pending: false,
                            updated: Some(Instant::now()),
                        },
                    );
                }
            }
        }
        let mut data = LocalData::default();
        if cfg.uses("duration") {
            let id = &state.thread.id;
            if !self.sessions.contains_key(id) {
                if self.sessions.len() >= 128 {
                    return Err("本进程已缓存 128 个会话，请重启状态栏服务".into());
                }
                self.jobs
                    .try_send(Job::Session(id.clone()))
                    .map_err(|e| format!("无法排队读取会话: {e}"))?;
                self.sessions.insert(
                    id.clone(),
                    SessionEntry {
                        value: None,
                        observed_state: state.thread.agent.state.clone(),
                        pending: true,
                    },
                );
            }
            let entry = self.sessions.get_mut(id).ok_or("会话缓存缺失")?;
            // A not-yet-persisted thread is checked again only after an observed
            // lifecycle change. Actual I/O/format errors remain errors, not retried.
            if matches!(entry.value, Some(Ok(None)))
                && !entry.pending
                && entry.observed_state != state.thread.agent.state
            {
                self.jobs
                    .try_send(Job::Session(id.clone()))
                    .map_err(|e| format!("无法读取已变化的会话: {e}"))?;
                entry.pending = true;
                entry.observed_state = state.thread.agent.state.clone();
            }
            data.started = entry.value.clone();
        }
        if cfg.uses("git") {
            let cwd = &state.thread.workspace.cwd;
            if !self.git.contains_key(cwd) && self.git.len() >= 128 {
                return Err("本进程已缓存 128 个目录，请重启状态栏服务".into());
            }
            let e = self.git.entry(cwd.clone()).or_insert(GitEntry {
                value: None,
                pending: false,
                updated: None,
            });
            // A failed query stays visible; only successful cached results are refreshed.
            let failed = matches!(e.value, Some(Err(_)));
            if !e.pending
                && !failed
                && e.updated
                    .is_none_or(|t| t.elapsed() >= Duration::from_millis(cfg.git.cache_ms))
            {
                self.jobs
                    .try_send(Job::Git(cwd.clone(), cfg.git.timeout_ms))
                    .map_err(|e| format!("无法排队读取 Git: {e}"))?;
                e.pending = true;
            }
            data.git = e.value.clone();
        }
        if cfg.update.check {
            if self.monitor.is_none() {
                self.monitor = Some(crate::updates::Monitor::new(
                    self.codex_home.join("codex-ccline/update-cache.json"),
                )?);
            }
            let monitor = self.monitor.as_mut().ok_or("更新服务缺失")?;
            monitor.poll(cfg.update.interval_hours)?;
            data.update = monitor.value.clone();
        }
        if let Some(sub) = cfg.subagent.as_ref().filter(|s| s.enabled) {
            let id = &state.thread.id;
            let entry = self.children.entry(id.clone()).or_insert(ChildrenEntry {
                value: None,
                pending: false,
                updated: None,
            });
            // Keep a failed result visible until a scheduled fresh read succeeds.
            // Do not permanently stop observing task completion after a read error.
            if !entry.pending
                && entry
                    .updated
                    .is_none_or(|t| t.elapsed() >= Duration::from_millis(sub.refresh_ms))
            {
                self.jobs
                    .try_send(Job::Children(
                        id.clone(),
                        cfg.subagent_uses("context") || cfg.subagent_uses("cache"),
                        cfg.compact(),
                    ))
                    .map_err(|e| format!("子代理读取无法排队: {e}"))?;
                entry.pending = true;
            }
            data.children = entry.value.clone();
        }
        Ok(data)
    }
    pub fn child_local(
        &mut self,
        child: &crate::subagents::Child,
        cfg: &Config,
    ) -> Result<LocalData> {
        let mut data = LocalData {
            started: Some(Ok(Some(child.created))),
            task: Some(child.clone()),
            ..LocalData::default()
        };
        if cfg.subagent_uses("git") {
            let cwd = &child.snapshot.thread.workspace.cwd;
            let e = self.git.entry(cwd.clone()).or_insert(GitEntry {
                value: None,
                pending: false,
                updated: None,
            });
            if !e.pending
                && !matches!(e.value, Some(Err(_)))
                && e.updated
                    .is_none_or(|t| t.elapsed() >= Duration::from_millis(cfg.git.cache_ms))
            {
                self.jobs
                    .try_send(Job::Git(cwd.clone(), cfg.git.timeout_ms))
                    .map_err(|e| e.to_string())?;
                e.pending = true;
            }
            data.git = e.value.clone();
        }
        Ok(data)
    }
}

fn session_start(codex_home: &Path, id: &str) -> Result<Option<i64>> {
    // Codex 0.172 can store paginated history without a rollout file. Choose
    // the existing state database explicitly; never guess from the UUID/time.
    let database = codex_home.join("state_5.sqlite");
    if database
        .try_exists()
        .map_err(|e| format!("{}: {e}", database.display()))?
    {
        return database_start(&database, id);
    }
    let suffix = format!("-{id}.jsonl");
    let mut stack = Vec::new();
    for name in ["sessions", "archived_sessions"] {
        let root = codex_home.join(name);
        match root.try_exists() {
            Ok(true) => stack.push(root),
            Ok(false) => {}
            Err(e) => return Err(format!("{}: {e}", root.display())),
        }
    }
    let mut matched = Vec::new();
    let mut count = 0;
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
            count += 1;
            if count > 30_000 {
                return Err(
                    "会话目录超过 30000 项，停止查找；请移除 duration 或精简会话目录".into(),
                );
            }
            let ty = entry.file_type().map_err(|e| e.to_string())?;
            if ty.is_dir() {
                stack.push(entry.path());
            } else if ty.is_file() {
                let name = entry.file_name();
                if let Some(name) = name.to_str()
                    && name.starts_with("rollout-")
                    && name.ends_with(&suffix)
                {
                    matched.push(entry.path());
                }
            }
        }
    }
    if matched.is_empty() {
        return Ok(None);
    }
    if matched.len() != 1 {
        return Err(format!(
            "会话 {id}: 找到 {} 份对应记录，需要恰好一份；未推测开始时间",
            matched.len()
        ));
    }
    let file =
        std::fs::File::open(&matched[0]).map_err(|e| format!("{}: {e}", matched[0].display()))?;
    let mut first = String::new();
    BufReader::new(file)
        .take(256 * 1024 + 1)
        .read_line(&mut first)
        .map_err(|e| e.to_string())?;
    if first.len() > 256 * 1024 {
        return Err("会话首条记录超过 256 KiB".into());
    }
    let v: Value =
        serde_json::from_str(&first).map_err(|e| format!("会话首条记录 JSON 错误: {e}"))?;
    if v["type"] != "session_meta" || v["payload"]["id"] != id {
        return Err(format!(
            "{}: session_meta ID 与当前会话不一致",
            matched[0].display()
        ));
    }
    let stamp = v["payload"]["timestamp"]
        .as_str()
        .ok_or("session_meta 缺少 payload.timestamp")?;
    DateTime::parse_from_rfc3339(stamp)
        .map(|t| Some(t.timestamp()))
        .map_err(|e| format!("会话 timestamp 无效: {e}"))
}

fn database_start(database: &Path, id: &str) -> Result<Option<i64>> {
    let quoted = id.replace('\'', "''");
    let query = format!("SELECT created_at FROM threads WHERE id='{quoted}';");
    let output = Command::new("sqlite3")
        .args(["-readonly", "-json", "-cmd", ".timeout 500"])
        .arg(database)
        .arg(query)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("分页会话需要 sqlite3 读取开始时间: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "会话索引读取失败: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    if output.stdout.is_empty() {
        return Ok(None);
    }
    let rows: Vec<Value> = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("sqlite3 JSON 格式错误: {e}"))?;
    if rows.is_empty() {
        return Ok(None);
    }
    if rows.len() != 1 {
        return Err(format!("会话 {id} 匹配多条开始记录"));
    }
    let timestamp = rows[0]["created_at"]
        .as_i64()
        .ok_or("threads.created_at 必须为整数")?;
    if timestamp < 0 {
        return Err("threads.created_at 不能为负数".into());
    }
    Ok(Some(timestamp))
}

pub fn git_status(cwd: &Path) -> Result<Option<GitInfo>> {
    git_status_with_timeout(cwd, 2000)
}
pub fn git_status_with_timeout(cwd: &Path, timeout_ms: u64) -> Result<Option<GitInfo>> {
    if !cwd.is_dir() {
        return Err(format!("工作目录不存在: {}", cwd.display()));
    }
    let mut repo = false;
    for dir in cwd.ancestors() {
        match dir.join(".git").try_exists() {
            Ok(true) => {
                repo = true;
                break;
            }
            Ok(false) => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    if !repo {
        return Ok(None);
    }
    let mut child = Command::new("git")
        .args([
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=normal",
        ])
        .current_dir(cwd)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("无法启动 git: {e}"))?;
    let stdout = child.stdout.take().ok_or("git stdout 不可用")?;
    let stderr = child.stderr.take().ok_or("git stderr 不可用")?;
    let out = std::thread::spawn(move || {
        let mut v = Vec::new();
        stdout
            .take(4 * 1024 * 1024 + 1)
            .read_to_end(&mut v)
            .map(|_| v)
    });
    let err = std::thread::spawn(move || {
        let mut v = Vec::new();
        stderr.take(64 * 1024 + 1).read_to_end(&mut v).map(|_| v)
    });
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if start.elapsed() > Duration::from_millis(timeout_ms) {
            child
                .kill()
                .map_err(|e| format!("Git 超时且无法停止: {e}"))?;
            child.wait().map_err(|e| e.to_string())?;
            return Err(format!(
                "Git 查询超过 {timeout_ms}ms，已停止；可调整 git.timeout_ms 后重启"
            ));
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let out = out
        .join()
        .map_err(|_| "git stdout 线程异常")?
        .map_err(|e| e.to_string())?;
    let err = err
        .join()
        .map_err(|_| "git stderr 线程异常")?
        .map_err(|e| e.to_string())?;
    if out.len() > 4 * 1024 * 1024 || err.len() > 64 * 1024 {
        return Err("Git 输出超出大小限制，未使用截断结果".into());
    }
    if !status.success() {
        return Err(format!(
            "git status 失败: {}",
            String::from_utf8_lossy(&err).trim()
        ));
    }
    parse_git(&out).map(Some)
}

fn parse_git(bytes: &[u8]) -> Result<GitInfo> {
    let mut branch = None;
    let mut oid = None;
    let mut changed = 0;
    let mut conflicts = 0;
    let mut ahead = 0;
    let mut behind = 0;
    let mut records = bytes.split(|b| *b == 0).filter(|b| !b.is_empty());
    while let Some(record) = records.next() {
        if record.starts_with(b"# ") {
            let s =
                std::str::from_utf8(record).map_err(|e| format!("Git 分支信息非 UTF-8: {e}"))?;
            if let Some(v) = s.strip_prefix("# branch.head ") {
                branch = Some(v.to_string());
            } else if let Some(v) = s.strip_prefix("# branch.oid ") {
                oid = Some(v.to_string());
            } else if let Some(v) = s.strip_prefix("# branch.ab ") {
                let parts: Vec<_> = v.split_whitespace().collect();
                if parts.len() != 2 {
                    return Err("Git ahead/behind 格式错误".into());
                }
                ahead = parts[0]
                    .strip_prefix('+')
                    .ok_or("缺少 ahead 标记")?
                    .parse()
                    .map_err(|_| "ahead 非整数")?;
                behind = parts[1]
                    .strip_prefix('-')
                    .ok_or("缺少 behind 标记")?
                    .parse()
                    .map_err(|_| "behind 非整数")?;
            }
        } else if record.starts_with(b"1 ") || record.starts_with(b"? ") {
            changed += 1;
        } else if record.starts_with(b"2 ") {
            changed += 1;
            records.next().ok_or("Git rename 缺少原路径")?;
        } else if record.starts_with(b"u ") {
            changed += 1;
            conflicts += 1;
        } else {
            return Err("无法识别 git status porcelain v2 记录".into());
        }
    }
    let branch = branch.ok_or("Git 没有报告 branch.head")?;
    let branch = if branch == "(detached)" {
        let oid = oid.ok_or("detached HEAD 缺少 oid")?;
        format!("@{}", &oid[..oid.len().min(7)])
    } else {
        branch
    };
    crate::config::visible_text(&branch, "Git branch")?;
    Ok(GitInfo {
        branch,
        changed,
        conflicts,
        ahead,
        behind,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_git_refresh_keeps_cached_display_and_reports_failures() {
        let mut cfg = Config::parse(crate::config::DEFAULT).unwrap();
        cfg.line = vec![crate::config::Line {
            left: vec![crate::config::Item::Name("git".into())],
            right: Vec::new(),
        }];
        cfg.subagent = None;
        let snapshot = Snapshot::parse(
            serde_json::from_str(include_str!("../examples/snapshot.json")).unwrap(),
        )
        .unwrap();
        let cwd = snapshot.thread.workspace.cwd.clone();
        let cached = GitInfo {
            branch: "main".into(),
            changed: 1,
            conflicts: 0,
            ahead: 2,
            behind: 0,
        };
        let expected = crate::render::render(
            &snapshot,
            &cfg,
            &LocalData {
                git: Some(Ok(Some(cached.clone()))),
                ..LocalData::default()
            },
            1000,
            Path::new("/demo"),
        )
        .unwrap();
        let (jobs, requests) = mpsc::sync_channel(32);
        let (sender, updates) = mpsc::channel();
        let mut runtime = Runtime {
            jobs,
            updates,
            sessions: HashMap::new(),
            git: HashMap::from([(
                cwd.clone(),
                GitEntry {
                    value: Some(Ok(Some(cached))),
                    pending: false,
                    updated: Some(Instant::now() - Duration::from_millis(cfg.git.cache_ms + 1)),
                },
            )]),
            children: HashMap::new(),
            monitor: None,
            codex_home: PathBuf::from("/unused"),
        };
        for _ in 0..3 {
            let local = runtime.read(&snapshot, &cfg).unwrap();
            let rendered =
                crate::render::render(&snapshot, &cfg, &local, 1000, Path::new("/demo")).unwrap();
            assert_eq!(rendered.plain, expected.plain);
            assert_eq!(rendered.tree, expected.tree);
            assert!(!rendered.plain.contains("刷新中"));
        }
        assert!(matches!(requests.try_recv().unwrap(), Job::Git(_, _)));
        assert!(
            requests.try_recv().is_err(),
            "do not queue duplicate refreshes"
        );

        // Child rows use the same successful cache while a refresh is pending.
        cfg.subagent = Config::parse(crate::config::DEFAULT).unwrap().subagent;
        cfg.subagent
            .as_mut()
            .unwrap()
            .left
            .push(crate::config::Item::Name("git".into()));
        let child = crate::subagents::Child {
            details: crate::activity::Details::default(),
            id: "child".into(),
            label: "child".into(),
            status: "running".into(),
            started: Some(1),
            completed: None,
            created: 1,
            snapshot: snapshot.clone(),
            error: None,
        };
        let child_local = runtime.child_local(&child, &cfg).unwrap();
        let item = crate::config::ItemConfig {
            metric: "git".into(),
            ..Default::default()
        };
        let reading =
            crate::metrics::read(&item, &snapshot, &child_local, 1000, Path::new("/demo")).unwrap();
        assert_eq!(reading.get("status").unwrap().text, "*");
        cfg.subagent = None;

        sender
            .send(Update::Git(
                cwd.clone(),
                Ok(Some(GitInfo {
                    branch: "main".into(),
                    changed: 0,
                    conflicts: 1,
                    ahead: 0,
                    behind: 0,
                })),
            ))
            .unwrap();
        let local = runtime.read(&snapshot, &cfg).unwrap();
        let changed =
            crate::render::render(&snapshot, &cfg, &local, 1000, Path::new("/demo")).unwrap();
        assert!(changed.plain.contains("冲突"));

        sender
            .send(Update::Git(cwd, Err("test Git timeout".into())))
            .unwrap();
        let local = runtime.read(&snapshot, &cfg).unwrap();
        let failed =
            crate::render::render(&snapshot, &cfg, &local, 1000, Path::new("/demo")).unwrap();
        assert!(failed.plain.contains("git: 错误"));
        assert!(!failed.plain.contains("main"));
        assert!(
            failed
                .diagnostics
                .iter()
                .any(|message| message.contains("test Git timeout"))
        );
    }

    #[test]
    fn git_rename_paths_are_not_status_records() {
        let g = parse_git(b"# branch.head main\0# branch.oid abcdef123\0# branch.ab +2 -1\x002 R. N... 1 1 1 h h R100 new\0? old filename\0? new file\0").unwrap();
        assert_eq!((g.changed, g.ahead, g.behind), (2, 2, 1));
        assert!(parse_git(b"unexpected\0").is_err());
    }
}
