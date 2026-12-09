use crate::Result;
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::PathBuf,
    process::Command,
    sync::mpsc::{self, Receiver, SyncSender},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Release {
    pub checked_at: i64,
    pub latest: Option<String>,
}
pub struct Monitor {
    jobs: SyncSender<()>,
    results: Receiver<Result<Release>>,
    pub value: Option<Result<Release>>,
    pending: bool,
}
impl Monitor {
    pub fn new(cache: PathBuf) -> Result<Self> {
        let value = match std::fs::read_to_string(&cache) {
            Ok(text) => Some(serde_json::from_str(&text).map_err(|e| format!("更新缓存错误: {e}"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => Some(Err(format!("{}: {e}", cache.display()))),
        };
        let (jobs, requests) = mpsc::sync_channel(1);
        let (sender, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("ccline-update".into())
            .spawn(move || {
                for () in requests {
                    let result = fetch().and_then(|r| {
                        if let Some(parent) = cache.parent() {
                            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                        }
                        std::fs::write(&cache, serde_json::to_vec(&r).map_err(|e| e.to_string())?)
                            .map_err(|e| format!("保存更新缓存失败: {e}"))?;
                        Ok(r)
                    });
                    if sender.send(result).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| format!("无法启动更新线程: {e}"))?;
        Ok(Self {
            jobs,
            results,
            value,
            pending: false,
        })
    }
    pub fn poll(&mut self, hours: u32) -> Result<()> {
        while let Ok(result) = self.results.try_recv() {
            self.value = Some(result);
            self.pending = false;
        }
        let due = match &self.value {
            None => true,
            Some(Err(_)) => false,
            Some(Ok(r)) => {
                let now = crate::now()?;
                if r.checked_at > now {
                    self.value = Some(Err("更新缓存时间在未来，未使用该记录".into()));
                    return Ok(());
                }
                now - r.checked_at >= i64::from(hours) * 3600
            }
        };
        if due && !self.pending {
            self.jobs.try_send(()).map_err(|e| e.to_string())?;
            self.pending = true;
        }
        Ok(())
    }
}
pub fn fetch() -> Result<Release> {
    let output = Command::new("curl")
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--connect-timeout",
            "3",
            "--max-time",
            "10",
            "--max-filesize",
            "1048576",
            "--header",
            "Accept: application/vnd.github+json",
            "--user-agent",
            "codex-ccline",
            "https://api.github.com/repos/pengts/codex-ccline/releases?per_page=100",
        ])
        .output()
        .map_err(|e| format!("更新检查无法启动 curl: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "GitHub 更新检查失败: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    if output.stdout.len() > 1024 * 1024 {
        return Err("GitHub Release 响应超过 1 MiB，未使用截断内容".into());
    }
    parse(&output.stdout, crate::now()?)
}
fn parse(bytes: &[u8], now: i64) -> Result<Release> {
    let list: Vec<Value> =
        serde_json::from_slice(bytes).map_err(|e| format!("GitHub Release 响应错误: {e}"))?;
    if list.len() == 100 {
        return Err("Release 列表达到单页上限，无法确认已获取全部版本".into());
    }
    let mut best: Option<Version> = None;
    for r in list {
        let draft = r["draft"].as_bool().ok_or("Release 缺少 draft")?;
        let prerelease = r["prerelease"].as_bool().ok_or("Release 缺少 prerelease")?;
        if draft || prerelease {
            continue;
        }
        let tag = r["tag_name"].as_str().ok_or("Release 缺少 tag_name")?;
        let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag))
            .map_err(|e| format!("Release tag {tag} 非语义版本: {e}"))?;
        if best.as_ref().is_none_or(|b| version > *b) {
            best = Some(version);
        }
    }
    Ok(Release {
        checked_at: now,
        latest: best.map(|v| v.to_string()),
    })
}
pub fn display(value: &Release) -> Result<Option<String>> {
    let current = Version::parse(env!("CARGO_PKG_VERSION")).map_err(|e| e.to_string())?;
    match &value.latest {
        None => Ok(None),
        Some(text) => {
            let latest = Version::parse(text).map_err(|e| format!("更新缓存版本错误: {e}"))?;
            Ok((latest > current).then(|| format!("更新 {latest}")))
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinguishes_no_release_errors_and_new_versions() {
        assert!(parse(b"[]", 1).unwrap().latest.is_none());
        assert!(parse(b"{}", 1).is_err());
        assert_eq!(
            parse(
                br#"[{"draft":false,"prerelease":false,"tag_name":"v0.3.0"}]"#,
                1
            )
            .unwrap()
            .latest
            .as_deref(),
            Some("0.3.0")
        );
        assert!(
            display(&Release {
                checked_at: 1,
                latest: Some("0.3.0".into())
            })
            .unwrap()
            .is_some()
        );
    }
}
