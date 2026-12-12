//! Untrusted, relay-visible summaries. Never accept terminal output or file paths.
use serde::{Deserialize, Serialize};

pub const MAX_REPORT_BYTES: usize = 8192;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestRun {
    pub suite: String,
    pub finished_at: i64,
    pub revision: Option<String>,
    pub passed: u32,
    pub failed: u32,
    pub skipped: u32,
}

pub fn valid_suite(s: &str) -> bool {
    (1..=48).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

pub fn valid_revision(v: &str) -> bool {
    matches!(v.len(), 40 | 64)
        && v.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

pub fn parse_runs(raw: &str) -> Option<Vec<TestRun>> {
    if raw.len() > MAX_REPORT_BYTES {
        return None;
    }
    let mut runs: Vec<TestRun> = serde_json::from_str(raw).ok()?;
    if runs.len() > 20
        || runs.iter().any(|r| {
            !valid_suite(&r.suite)
                || !(1..=253402300799).contains(&r.finished_at)
                || r.revision.as_ref().is_some_and(|v| !valid_revision(v))
                || [r.passed, r.failed, r.skipped]
                    .iter()
                    .any(|&n| n > 10000000)
        })
    {
        return None;
    }
    runs.sort_by_key(|run| std::cmp::Reverse(run.finished_at));
    Some(runs)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn summaries_are_bounded_and_exclude_logs() {
        let row = r#"{"suite":"api","finished_at":1,"passed":2,"failed":0,"skipped":1}"#;
        assert!(parse_runs(&format!("[{row}]")).is_some());
        for bad in [
            row.replace("api", "../key"),
            row.replace("api", "<script>"),
            row.replace("api\"", "api\",\"log\":\"text\""),
            row.replace(":1", ":-1"),
            vec![row; 21].join(","),
        ] {
            assert!(parse_runs(&format!("[{bad}]")).is_none());
        }
        assert!(parse_runs(&" ".repeat(MAX_REPORT_BYTES + 1)).is_none());
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Alert {
    Quarantined,
    Offline,
    HeartbeatOverdue,
    Failed(String),
    NoTests(String),
    ResultsOverdue(String),
}

pub fn evaluate(
    online: bool,
    quarantined: bool,
    seen: Option<i64>,
    runs: &[TestRun],
    now: i64,
) -> Vec<Alert> {
    let mut alerts = vec![];
    if quarantined {
        alerts.push(Alert::Quarantined);
    } else if !online {
        alerts.push(Alert::Offline);
    } else if seen.is_none_or(|t| now.saturating_sub(t) >= 90) {
        alerts.push(Alert::HeartbeatOverdue);
    }
    let mut suites = std::collections::HashSet::new();
    for run in runs {
        if !suites.insert(&run.suite) {
            continue;
        }
        if run.failed > 0 {
            alerts.push(Alert::Failed(run.suite.clone()));
        } else if run.passed == 0 {
            alerts.push(Alert::NoTests(run.suite.clone()));
        }
        if now.saturating_sub(run.finished_at) >= 86400 {
            alerts.push(Alert::ResultsOverdue(run.suite.clone()));
        }
    }
    alerts
}

#[test]
fn alerts_track_recovery_by_suite_and_heartbeat() {
    use Alert::*;
    let run = |name: &str, failed| TestRun {
        suite: name.into(),
        finished_at: 1,
        passed: 1,
        failed,
        skipped: 0,
        revision: None,
    };
    let runs = [run("unit", 0), run("ui", 1), run("unit", 1)];
    assert_eq!(
        evaluate(true, false, Some(1), &runs, 90),
        [Failed("ui".into())]
    );
    assert_eq!(evaluate(true, false, Some(1), &[], 91), [HeartbeatOverdue]);
    assert_eq!(evaluate(false, true, None, &[], 91), [Quarantined]);
    assert_eq!(
        evaluate(false, false, None, &runs[..1], 86401),
        [Offline, ResultsOverdue("unit".into())]
    );
}
