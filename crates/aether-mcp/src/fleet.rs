//! Local MCP trust decisions. The relay and tool arguments cannot add devices.
use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, ensure};
use serde::Deserialize;
use uuid::Uuid;

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Access {
    #[default]
    Observer,
    TrustedOperator,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    device_id: String,
    pub fingerprint: String,
    #[serde(default)]
    pub access: Access,
    revision: Option<String>,
    #[serde(default)]
    required_suites: BTreeSet<String>,
}

/// A startup snapshot. Parse before authenticating or accepting tool calls.
pub struct FleetPolicy(BTreeMap<String, Entry>);

impl FleetPolicy {
    pub fn parse(json: &str) -> Result<Self> {
        let entries: Vec<Entry> = serde_json::from_str(json)?;
        ensure!(!entries.is_empty(), "empty device policy");
        let mut devices = BTreeMap::new();
        let mut keys = BTreeSet::new();
        for mut entry in entries {
            let id = &entry.device_id;
            ensure!(
                entry.revision.is_some() != entry.required_suites.is_empty()
                    && entry
                        .revision
                        .as_deref()
                        .is_none_or(desqlo_proto::monitor::valid_revision)
                    && entry.required_suites.len() <= 20
                    && entry
                        .required_suites
                        .iter()
                        .all(|s| desqlo_proto::monitor::valid_suite(s)),
                "configure a full commit SHA and 1-20 valid required suites together for {id}"
            );
            ensure!(
                Uuid::parse_str(id)?.to_string() == *id,
                "use canonical device UUIDs"
            );
            entry.fingerprint.make_ascii_lowercase();
            let fp = &entry.fingerprint;
            ensure!(
                fp.len() == 95
                    && fp
                        .split(':')
                        .all(|pair| pair.len() == 2 && pair.bytes().all(|b| b.is_ascii_hexdigit())),
                "invalid SHA-256 fingerprint for {id}"
            );
            ensure!(keys.insert(fp.clone()), "duplicate device key");
            ensure!(
                devices.insert(id.clone(), entry).is_none(),
                "duplicate device ID"
            );
        }
        Ok(Self(devices))
    }

    pub(crate) fn gate(
        &self,
        devices: &[crate::client::DeviceSummary],
        now: i64,
    ) -> Result<serde_json::Value> {
        use serde_json::json;
        let mut blocked = vec![];
        for (id, entry) in &self.0 {
            let suites = &entry.required_suites;
            let revision = entry.revision.as_deref().ok_or_else(|| {
                anyhow::anyhow!("configure revision and required_suites for every fleet entry")
            })?;
            let mut matches = devices
                .iter()
                .filter(|d| &d.id == id && d.fingerprint == entry.fingerprint);
            let Some(device) = matches.next() else {
                blocked.push(json!({"device_id":id,"reason":"missing_or_unverified"}));
                continue;
            };
            if matches.next().is_some()
                || device.quarantined
                || !device.online
                || device.alerts.is_none()
                || !device
                    .last_seen_at
                    .is_some_and(|seen| (0..90).contains(&now.saturating_sub(seen)))
            {
                blocked.push(json!({"device_id":id,"reason":"unavailable_or_stale"}));
                continue;
            }
            for suite in suites {
                let latest = device
                    .test_runs
                    .iter()
                    .filter(|r| &r.suite == suite)
                    .max_by_key(|r| r.finished_at);
                let reason = match latest {
                    None => "missing",
                    Some(r)
                        if device
                            .test_runs
                            .iter()
                            .filter(|t| t.suite == r.suite && t.finished_at == r.finished_at)
                            .count()
                            != 1 =>
                    {
                        "ambiguous"
                    }
                    Some(r) if r.revision.as_deref() != Some(revision) => "wrong_revision",
                    Some(r) if !(0..3600).contains(&now.saturating_sub(r.finished_at)) => {
                        "stale_or_future"
                    }
                    Some(r) if r.failed != 0 || r.passed == 0 || r.skipped != 0 => {
                        "incomplete_or_failed"
                    }
                    _ => continue,
                };
                blocked.push(json!({"device_id":id,"suite":suite,"expected_revision":revision,"reason":reason}));
            }
        }
        Ok(
            json!({"advisory_only":true,"targets":self.0.len(),"ready_for_review":blocked.is_empty(),"blockers":blocked}),
        )
    }

    pub(crate) fn ids(&self) -> impl Iterator<Item = &String> {
        self.0.keys()
    }

    pub(crate) fn get(&self, id: &str) -> Option<&Entry> {
        self.0.get(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn policy_is_strict_and_defaults_to_observation() {
        let id = Uuid::new_v4().to_string();
        let key = desqlo_proto::ed25519_fingerprint(&[1; 32]);
        let entry = json!({"device_id": id, "fingerprint": key});
        let policy = FleetPolicy::parse(&json!([entry]).to_string()).unwrap();
        assert!(matches!(policy.get(&id).unwrap().access, Access::Observer));
        assert!(policy.get("unlisted").is_none());
        for invalid in [
            json!([]),
            json!([{"device_id": id, "fingerprint": "invalid"}]),
            json!([{"device_id": id, "fingerprint": key, "access":"admin"}]),
            json!([{"device_id": id, "fingerprint": key, "extra":true}]),
            json!([entry, {"device_id": id, "fingerprint":desqlo_proto::ed25519_fingerprint(&[2;32])}]),
            json!([entry, {"device_id":Uuid::new_v4().to_string(), "fingerprint":key.to_uppercase()}]),
        ] {
            assert!(FleetPolicy::parse(&invalid.to_string()).is_err());
        }
    }
}

#[test]
fn rollout_requires_complete_pinned_evidence() {
    use serde_json::json;
    let id = Uuid::new_v4().to_string();
    let key = desqlo_proto::ed25519_fingerprint(&[7; 32]);
    let revision = "f".repeat(40);
    let policy=FleetPolicy::parse(&json!([{"device_id":id,"fingerprint":key,"revision":revision,"required_suites":["smoke"]}]).to_string()).unwrap();
    let mut d: crate::DeviceSummary=serde_json::from_value(json!({"id":id,"label":"test","hostname":"test","os":"test","ed25519_pk_b64":"","fingerprint":key,"online":true,"last_seen_at":4999,"alerts":[],"capabilities":[],"displays":[],"test_runs":[{"suite":"smoke","revision":revision,"finished_at":4990,"passed":5,"failed":0,"skipped":0}]})).unwrap();
    let ready = |devices: &[crate::DeviceSummary]| {
        policy.gate(devices, 5000).unwrap()["ready_for_review"] == true
    };
    assert!(!ready(&[]));
    assert!(ready(&[d.clone()]));
    assert!(!ready(&[d.clone(), d.clone()]));
    d.test_runs[0].finished_at = 100;
    assert!(!ready(&[d.clone()]));
    d.test_runs[0].finished_at = 4990;
    d.test_runs[0].revision = Some("a".repeat(40));
    assert!(!ready(&[d.clone()]));
    d.test_runs[0].revision = Some(revision);
    d.test_runs[0].skipped = 1;
    assert!(!ready(&[d]));
}
