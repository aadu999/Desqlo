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
