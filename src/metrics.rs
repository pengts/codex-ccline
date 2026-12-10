//! Reading is adapted from CCometixLine 2.0.1 (MIT); Codex metrics are separate.
use crate::Result;
use crate::config::ItemConfig;
use crate::runtime::LocalData;
use crate::snapshot::Snapshot;
use crate::style::{Color, IconKey, Role, Severity};
use crate::widgets::WidgetKind;
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub text: String,
    pub role: Option<Role>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    pub fields: Vec<(&'static str, Field)>,
    pub ratio: Option<f64>,
    pub elapsed: Option<f64>,
    pub series: Option<Vec<f64>>,
    pub severity: Option<Severity>,
    pub link: Option<String>,
}
impl Reading {
    pub fn set(self, name: &'static str, text: impl Into<String>) -> Self {
        self.set_with(name, text, None)
    }
    pub fn set_role(self, name: &'static str, text: impl Into<String>, role: Role) -> Self {
        self.set_with(name, text, Some(role))
    }
    fn set_with(mut self, name: &'static str, text: impl Into<String>, role: Option<Role>) -> Self {
        let text = text.into();
        if !text.is_empty() {
            self.fields.retain(|(n, _)| *n != name);
            self.fields.push((name, Field { text, role }));
        }
        self
    }
    pub fn get(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|(n, _)| *n == name).map(|(_, f)| f)
    }
    pub fn ratio(mut self, ratio: f64) -> Self {
        self.ratio = Some(ratio);
        self
    }
    pub fn severity(mut self, severity: Severity) -> Self {
        self.severity = Some(severity);
        self
    }
    pub fn link(mut self, link: Option<String>) -> Self {
        self.link = link;
        self
    }
}
pub const LEVELS: &[(f64, Severity)] = &[(50.0, Severity::Warn), (80.0, Severity::Crit)];

pub struct Spec {
    pub fields: &'static [&'static str],
    pub template: &'static str,
    pub icon: IconKey,
    pub color: Color,
    pub widget: WidgetKind,
}
pub fn spec(name: &str) -> Option<Spec> {
    let (fields, template, icon, color): (&[&str], _, _, _) = match name {
        "model" => (
            &["name", "effort", "fast"],
            "{name}[ {effort}][ {fast}]",
            IconKey::Model,
            14,
        ),
        "fast" => (
            &["status", "tier", "label"],
            "Fast {status}",
            IconKey::Fast,
            6,
        ),
        "dir" => (&["path", "name"], "{path}", IconKey::Dir, 10),
        "session_name" => (&["name"], "{name}", IconKey::SessionName, 2),
        "duration" => (&["elapsed"], "{elapsed}", IconKey::Duration, 5),
        "git" => (
            &["branch", "status", "ahead", "behind"],
            "{branch}[ {status}][ {ahead}][ {behind}]",
            IconKey::Git,
            12,
        ),
        "context" => (
            &["pct", "tokens", "window"],
            "{pct}%[ · {tokens} tokens]",
            IconKey::Context,
            13,
        ),
        "cache" => (
            &["hit", "read", "input"],
            "{hit}% 累计命中",
            IconKey::Cache,
            4,
        ),
        "weekly" => (
            &["remaining", "used", "status"],
            "Weekly [剩余 {remaining}%][{status}]",
            IconKey::Quota,
            6,
        ),
        "task.label" | "task.name" => (&["name"], "{name}", IconKey::Agent, 6),
        "task.status" => (&["status"], "{status}", IconKey::Agent, 3),
        "task.elapsed" => (&["elapsed"], "{elapsed}", IconKey::Duration, 5),
        "update" => (&["version"], "{version}", IconKey::Update, 3),
        _ => return None,
    };
    Some(Spec {
        fields,
        template,
        icon,
        color: Color::Ansi16(color),
        widget: if name == "context" {
            WidgetKind::Gauge
        } else {
            WidgetKind::Text
        },
    })
}

pub fn read(
    item: &ItemConfig,
    s: &Snapshot,
    local: &LocalData,
    now: i64,
    home: &Path,
) -> Result<Reading> {
    let t = &s.thread;
    Ok(match item.metric.as_str() {
        "fast" => {
            let mut reading = Reading::default();
            if let Some(label) = &t.model.service_tier_display_name {
                reading = reading.set("label", label);
            }
            match t.model.service_tier.as_deref() {
                Some(tier @ ("fast" | "priority")) => reading
                    .set("status", "开")
                    .set("tier", tier)
                    .severity(Severity::Good),
                Some(tier @ ("normal" | "default")) => {
                    reading.set("status", "关").set("tier", tier)
                }
                Some(tier) => {
                    let detail = match t.model.service_tier_display_name.as_deref() {
                        Some(label) if label != tier => format!("{label} / {tier}"),
                        _ => tier.to_owned(),
                    };
                    reading
                        .set("status", format!("未知（{detail}）"))
                        .set("tier", tier)
                        .severity(Severity::Warn)
                }
                None => reading.set("status", "未提供").severity(Severity::Warn),
            }
        }
        "weekly" => {
            let window = s
                .weekly_window()?
                .ok_or("Codex 尚未提供账户 weekly 七天额度（window_minutes=10080）")?;
            if window.resets_at.is_some_and(|reset| reset <= now) {
                Reading::default()
                    .set("status", "待更新")
                    .severity(Severity::Warn)
            } else {
                // The host allows usage above 100%; keep the negative remainder visible.
                Reading::default()
                    .set("remaining", quota_percent(100.0 - window.used_percent))
                    .set("used", quota_percent(window.used_percent))
            }
        }
        "task.label" | "task.name" => {
            Reading::default().set("name", &local.task.as_ref().ok_or("没有子代理数据")?.label)
        }
        "task.status" => {
            let task = local.task.as_ref().ok_or("没有子代理数据")?;
            if let Some(error) = &task.error {
                return Err(error.clone());
            }
            Reading::default().set("status", task.status_label())
        }
        "task.elapsed" => {
            let task = local.task.as_ref().ok_or("没有子代理数据")?;
            let start = task.started.ok_or("尚未提供子代理回合开始时间")?;
            let end = task.completed.unwrap_or(now);
            if end < start {
                return Err("子代理回合时间倒置".into());
            }
            Reading::default().set("elapsed", duration(end - start))
        }
        "update" => {
            let value = local
                .update
                .as_ref()
                .ok_or("更新检查读取中")?
                .as_ref()
                .map_err(|e| e.clone())?;
            Reading::default().set(
                "version",
                crate::updates::display(value)?.unwrap_or_default(),
            )
        }
        "model" => {
            let mut r = Reading::default().set("name", &t.model.display_name);
            if let Some(e) = &t.model.reasoning_level {
                r = r.set_role("effort", e, Role::Muted);
            }
            if let Some(suffix) = t.model.fast_suffix() {
                r = r.set_role(
                    "fast",
                    suffix,
                    if suffix == "fast" {
                        Role::Good
                    } else {
                        Role::Muted
                    },
                );
            }
            r
        }
        "dir" => {
            let path = &t.workspace.cwd;
            let parts: Vec<_> = path.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
            let name = parts.last().copied().unwrap_or("/");
            let tilde = || match Path::new(path).strip_prefix(home) {
                Ok(p) if p.as_os_str().is_empty() => "~".into(),
                Ok(p) => format!("~/{}", p.display()),
                Err(_) => path.clone(),
            };
            let shown = match item
                .options
                .as_ref()
                .map(|o| o.style.as_str())
                .unwrap_or("name")
            {
                "name" => name.to_string(),
                "parent" => parts[parts.len().saturating_sub(2)..].join("/"),
                "full" => path.clone(),
                "tilde" => tilde(),
                "short" => {
                    let p = tilde();
                    let parts: Vec<_> = p.split('/').collect();
                    parts
                        .iter()
                        .enumerate()
                        .map(|(i, s)| {
                            if i + 1 == parts.len() || *s == "~" {
                                s.to_string()
                            } else {
                                s.chars().take(1).collect()
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("/")
                }
                other => return Err(format!("dir.style 不支持 {other}")),
            };
            Reading::default().set("path", shown).set("name", name)
        }
        "session_name" => Reading::default().set(
            "name",
            t.name
                .as_deref()
                .filter(|n| !n.is_empty())
                .unwrap_or("未命名"),
        ),
        "duration" => {
            let start = local
                .started
                .as_ref()
                .ok_or("会话时长读取中")?
                .as_ref()
                .map_err(|e| e.clone())?
                .as_ref()
                .ok_or("会话尚无开始记录，未推测时长")?;
            if *start > now {
                return Err("会话开始时间晚于当前时间".into());
            }
            let seconds = now - start;
            let text = if seconds < 60 {
                format!("{seconds}s")
            } else if seconds < 3600 {
                format!("{}m", seconds / 60)
            } else {
                format!("{}h{:02}m", seconds / 3600, seconds % 3600 / 60)
            };
            Reading::default().set("elapsed", text)
        }
        "git" => {
            let info = local
                .git
                .as_ref()
                .ok_or("Git 状态读取中")?
                .as_ref()
                .map_err(|e| e.clone())?;
            match info {
                None => Reading::default().set("branch", "非 Git 目录"),
                Some(g) => {
                    let mut r = Reading::default().set("branch", &g.branch).set(
                        "status",
                        if g.conflicts > 0 {
                            "冲突"
                        } else if g.changed > 0 {
                            "*"
                        } else {
                            "clean"
                        },
                    );
                    if g.ahead > 0 {
                        r = r.set("ahead", format!("↑{}", g.ahead));
                    }
                    if g.behind > 0 {
                        r = r.set("behind", format!("↓{}", g.behind));
                    }
                    r
                }
            }
        }
        "context" => {
            if let Some(error) = local.task.as_ref().and_then(|t| t.error.as_ref()) {
                return Err(error.clone());
            }
            let c = &t.usage.context;
            let pct = c.used_percentage.ok_or("Codex 尚未提供上下文百分比")?;
            let tokens = c.used_tokens.ok_or("Codex 尚未提供当前上下文 token 数")?;
            let mut r = Reading::default()
                .set("pct", format!("{pct:.0}"))
                .set("tokens", compact(tokens))
                .ratio(pct / 100.0);
            if let Some(size) = c.context_window_size {
                r = r.set("window", compact(size));
            }
            r
        }
        "cache" => {
            let totals = t.usage.total.as_ref().ok_or("Codex 尚未提供缓存统计")?;
            if totals.total_input_tokens == 0 {
                return Err("尚无输入 token，缓存命中率未定义".into());
            }
            let hit = totals.cache_read_input_tokens as f64 / totals.total_input_tokens as f64;
            Reading::default()
                .set("hit", format!("{:.0}", hit * 100.0))
                .set("read", compact(totals.cache_read_input_tokens))
                .set("input", compact(totals.total_input_tokens))
                .ratio(hit)
        }
        name => return Err(format!("不支持指标 {name}")),
    })
}

fn quota_percent(value: f64) -> String {
    if value > 0.0 && value < 0.1 {
        return "<0.1".into();
    }
    if value < 0.0 && value > -0.1 {
        return ">-0.1".into();
    }
    format!("{value:.1}").trim_end_matches(".0").to_owned()
}

pub fn compact(n: u64) -> String {
    if n < 1000 {
        n.to_string()
    } else if n < 1_000_000 {
        format!("{:.1}k", n as f64 / 1000.0)
    } else {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    }
}

fn duration(seconds: i64) -> String {
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m", seconds / 60)
    } else {
        format!("{}h{:02}m", seconds / 3600, seconds % 3600 / 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn combined_model_template_uses_one_space_and_explicit_fast_state() {
        let mut data: Value =
            serde_json::from_str(include_str!("../examples/snapshot.json")).unwrap();
        for (tier, suffix) in [
            (json!("fast"), " fast"),
            (json!("priority"), " fast"),
            (json!("normal"), ""),
            (json!("default"), ""),
            (Value::Null, " fast?"),
            (json!("acme-priority"), " fast?"),
        ] {
            data["thread"]["model"]["service_tier"] = tier;
            // A display label must never override an unknown or disabled tier.
            data["thread"]["model"]["service_tier_display_name"] = json!("Fast");
            let snapshot = Snapshot::parse(data.clone()).unwrap();
            let reading = read(
                &ItemConfig {
                    metric: "model".into(),
                    ..ItemConfig::default()
                },
                &snapshot,
                &LocalData::default(),
                1000,
                Path::new("/demo"),
            )
            .unwrap();
            let pieces =
                crate::widgets::template::render(spec("model").unwrap().template, &reading);
            let text = pieces.iter().map(|p| p.text.as_str()).collect::<String>();
            assert_eq!(text, format!("gpt-5.3-codex high{suffix}"));
            let old = crate::widgets::template::render("{name}[ · {effort}]", &reading);
            assert_eq!(
                old.iter().map(|p| p.text.as_str()).collect::<String>(),
                "gpt-5.3-codex · high"
            );
        }
    }

    fn fast(tier: Value, label: Value) -> Result<Reading> {
        let mut data: Value =
            serde_json::from_str(include_str!("../examples/snapshot.json")).unwrap();
        data["thread"]["model"]["service_tier"] = tier;
        data["thread"]["model"]["service_tier_display_name"] = label;
        let state = Snapshot::parse(data)?;
        read(
            &ItemConfig {
                metric: "fast".into(),
                ..ItemConfig::default()
            },
            &state,
            &LocalData::default(),
            1000,
            Path::new("/demo"),
        )
    }

    #[test]
    fn fast_uses_explicit_tier_and_keeps_absent_or_other_tiers_distinct() {
        for (tier, expected) in [
            ("fast", "开"),
            ("priority", "开"),
            ("normal", "关"),
            ("default", "关"),
        ] {
            let reading = fast(json!(tier), Value::Null).unwrap();
            assert_eq!(reading.get("status").unwrap().text, expected);
            assert_eq!(reading.get("tier").unwrap().text, tier);
        }
        let missing = fast(Value::Null, json!("Fast")).unwrap();
        assert_eq!(missing.get("status").unwrap().text, "未提供");
        assert!(missing.get("tier").is_none());
        let other = fast(json!("acme-priority"), json!("Turbo")).unwrap();
        assert_eq!(
            other.get("status").unwrap().text,
            "未知（Turbo / acme-priority）"
        );
        assert_eq!(
            fast(json!("flex"), Value::Null)
                .unwrap()
                .get("status")
                .unwrap()
                .text,
            "未知（flex）"
        );
        assert_eq!(
            fast(json!("Fast"), Value::Null)
                .unwrap()
                .get("status")
                .unwrap()
                .text,
            "未知（Fast）"
        );
    }

    #[test]
    fn fast_rejects_malformed_tier_instead_of_reporting_off() {
        for tier in [
            json!(true),
            json!(42),
            json!(""),
            json!("  "),
            json!("fast\n"),
        ] {
            assert!(fast(tier, Value::Null).is_err());
        }
        assert!(fast(json!("fast"), json!(7)).is_err());
        assert!(fast(json!("fast"), json!("\u{1b}[31mFast")).is_err());
    }

    fn weekly(account: Value) -> Result<Reading> {
        let mut data: Value =
            serde_json::from_str(include_str!("../examples/snapshot.json")).unwrap();
        data["account"] = account;
        let state = Snapshot::parse(data)?;
        read(
            &ItemConfig {
                metric: "weekly".into(),
                ..ItemConfig::default()
            },
            &state,
            &LocalData::default(),
            1000,
            Path::new("/demo"),
        )
    }

    fn account(primary: Value, secondary: Value) -> Value {
        json!({"rate_limits":[{"limit_id":"codex","primary_limit":primary,"secondary_limit":secondary}]})
    }

    fn window(minutes: Value, used: Value) -> Value {
        json!({"window_minutes":minutes,"used_percent":used,"resets_at":2000})
    }

    #[test]
    fn weekly_selects_seven_day_window_in_either_slot_and_keeps_zero_and_overage() {
        for used in [0.0, 38.0, 100.0, 108.5, 99.96] {
            let expected = match used {
                0.0 => "100",
                38.0 => "62",
                100.0 => "0",
                108.5 => "-8.5",
                _ => "<0.1",
            };
            let week = window(json!(10080), json!(used));
            let short = window(json!(300), json!(99));
            for (primary, secondary) in
                [(short.clone(), week.clone()), (week.clone(), short.clone())]
            {
                let reading = weekly(account(primary, secondary)).unwrap();
                assert_eq!(reading.get("remaining").unwrap().text, expected);
            }
        }
    }

    #[test]
    fn weekly_never_guesses_missing_ambiguous_or_invalid_quota() {
        for missing in [
            Value::Null,
            json!({}),
            json!({"rate_limits":[]}),
            json!({"rate_limits":[{"limit_id":"other-plan","primary_limit":window(json!(10080),json!(10))}]}),
            account(Value::Null, window(Value::Null, json!(10))),
            account(window(json!(300), json!(10)), Value::Null),
        ] {
            assert!(weekly(missing).unwrap_err().contains("尚未提供"));
        }
        let valid = window(json!(10080), json!(38));
        assert!(
            weekly(account(valid.clone(), valid.clone()))
                .unwrap_err()
                .contains("两个")
        );
        let mut duplicate = account(valid.clone(), Value::Null);
        let repeated = duplicate["rate_limits"][0].clone();
        duplicate["rate_limits"]
            .as_array_mut()
            .unwrap()
            .push(repeated);
        assert!(weekly(duplicate).unwrap_err().contains("多个"));
        assert!(weekly(account(window(json!(10080), json!(-1)), Value::Null)).is_err());
        assert!(weekly(account(window(json!(10080), json!("38")), Value::Null)).is_err());
        let mut invalid_reset = valid;
        invalid_reset["resets_at"] = json!(-1);
        assert!(weekly(account(invalid_reset, Value::Null)).is_err());
    }

    #[test]
    fn weekly_marks_passed_reset_as_awaiting_update_instead_of_filling_the_quota() {
        let mut week = window(json!(10080), json!(38));
        week["resets_at"] = json!(1000);
        let reading = weekly(account(week.clone(), Value::Null)).unwrap();
        assert!(reading.get("remaining").is_none());
        assert_eq!(reading.get("status").unwrap().text, "待更新");
        week["resets_at"] = Value::Null;
        assert_eq!(
            weekly(account(week, Value::Null))
                .unwrap()
                .get("remaining")
                .unwrap()
                .text,
            "62"
        );
    }
}
