//! Operator-defined accounting weights. No worker-supplied prices or permissions.
use crate::AuthError;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Worker {
    pub name: String,
    pub role: String,
    pub cents: i64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Policy {
    pub daily_cents: i64,
    pub workers: Vec<Worker>,
}

impl Policy {
    fn invalid() -> AuthError {
        AuthError::Config("Invalid DESQLO_MODEL_POLICY. Check daily_cents and unique worker names, roles and cents.".into())
    }
    fn parse(raw: &str) -> Result<Self, AuthError> {
        let p: Self = serde_json::from_str(raw).map_err(|_| Self::invalid())?;
        let mut names = HashSet::new();
        if !(0..=100_000_000).contains(&p.daily_cents)
            || p.workers.len() > 256
            || p.workers.iter().any(|w| {
                !names.insert(&w.name)
                    || !(1..=40).contains(&w.name.len())
                    || !w
                        .name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                    || !matches!(w.role.as_str(), "analysis" | "review")
                    || !(1..=100_000_000).contains(&w.cents)
            })
        {
            return Err(Self::invalid());
        }
        Ok(p)
    }
    pub fn load() -> Result<Option<Self>, AuthError> {
        std::env::var_os("DESQLO_MODEL_POLICY")
            .map(|raw| Self::parse(raw.to_str().ok_or_else(Self::invalid)?))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_invalid_limits_and_ambiguous_routes() {
        let worker = r#"{"name":"alpha","role":"analysis","cents":2}"#;
        let valid = format!(r#"{{"daily_cents":10,"workers":[{worker}]}}"#);
        assert!(Policy::parse(&valid).is_ok());
        for bad in [
            valid.replace("analysis", "shell"),
            valid.replace(":2", ":0"),
            valid.replace(":10", ":-1"),
            valid.replace(worker, &format!("{worker},{worker}")),
            valid.replace("cents\":2", "cents\":2.5"),
        ] {
            assert!(Policy::parse(&bad).is_err());
        }
    }
}
