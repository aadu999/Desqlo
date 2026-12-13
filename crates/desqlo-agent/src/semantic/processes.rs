use super::{ObservedEnvironment, SemanticObserver};
use std::{future::Future, pin::Pin, time::Duration};

pub(super) struct OperatorObserver<T>(pub(super) T);

impl<T: SemanticObserver> SemanticObserver for OperatorObserver<T> {
    fn observe(&self) -> Pin<Box<dyn Future<Output = ObservedEnvironment> + Send + '_>> {
        self.0.observe()
    }

    fn processes(&self) -> Pin<Box<dyn Future<Output = Option<serde_json::Value>> + Send + '_>> {
        Box::pin(async {
            // Fixed columns only. Never request arguments, usernames or the environment.
            let mut cmd = tokio::process::Command::new("/bin/ps");
            cmd.env_clear()
                .env("LC_ALL", "C")
                .args(["-axo", "pid=,ppid=,state=,pcpu=,rss=,etime=,comm="])
                .kill_on_drop(true);
            let out = tokio::time::timeout(Duration::from_millis(400), cmd.output())
                .await
                .ok()?
                .ok()?;
            if !out.status.success() {
                return None;
            }
            Some(process_table(&String::from_utf8_lossy(&out.stdout)))
        })
    }
}

fn process_table(text: &str) -> serde_json::Value {
    use serde_json::json;
    const LIMIT: usize = 2048;
    let mut rows = Vec::new();
    let mut total = 0;
    for line in text.lines() {
        let mut rest = line.trim();
        let mut next = || {
            let (part, tail) = rest.split_once(char::is_whitespace)?;
            rest = tail.trim_start();
            Some(part)
        };
        let Some(pid) = next().and_then(|v| v.parse::<u32>().ok()) else {
            continue;
        };
        let Some(parent) = next().and_then(|v| v.parse::<u32>().ok()) else {
            continue;
        };
        let Some(state) = next().and_then(|v| v.chars().next()) else {
            continue;
        };
        let Some(cpu) = next().and_then(|v| v.parse::<f32>().ok()) else {
            continue;
        };
        let Some(rss) = next().and_then(|v| v.parse::<u64>().ok()) else {
            continue;
        };
        let Some(elapsed) = next() else { continue };
        total += 1;
        if rows.len() >= LIMIT {
            continue;
        }
        let name = rest
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .chars()
            .take(64)
            .collect::<String>();
        rows.push(json!({"pid":pid,"parent":parent,"state":state,"cpu":cpu,"rss":rss,"elapsed":elapsed,"name":name}));
    }
    json!({"rows":rows,"total":total})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inventory_strips_paths_and_bounds_rows() {
        let line = "  123 1 Ss 4.3 8192 01:02 /private/sample/Example App\n";
        let table = process_table(&line.repeat(2050));
        assert_eq!(table["rows"][0]["name"], "Example App");
        assert_eq!(table["rows"][0]["state"], "S");
        assert_eq!(table["rows"].as_array().unwrap().len(), 2048);
        assert_eq!(table["total"], 2050);
        assert!(!table.to_string().contains("/private"));
    }

    #[tokio::test]
    async fn no_inventory_without_operator_desktop() {
        let observer = crate::semantic::session_observer(false);
        assert!(observer.processes().await.is_none());
        #[cfg(target_os = "macos")]
        assert!(observer.observe().await.windows.is_empty());
    }
}
