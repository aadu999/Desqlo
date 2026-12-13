//! Administrator-approved observer endpoints. Never derive CSP from device reports.
use std::collections::BTreeMap;
use std::sync::OnceLock;

#[derive(Default)]
pub(crate) struct Routes {
    pub legacy: Option<String>,
    pub destinations: String,
    pub by_key: BTreeMap<String, String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    fingerprint: String,
    url: String,
}

fn parse(raw: &str) -> Option<Routes> {
    if raw.len() > 16 * 1024 {
        return None;
    }
    let entries: Vec<Entry> = serde_json::from_str(raw).ok()?;
    if entries.len() > 32 {
        return None;
    }
    let mut by_key = BTreeMap::new();
    for Entry { fingerprint, url } in entries {
        if fingerprint.len() != 95
            || fingerprint.split(':').count() != 32
            || !fingerprint.split(':').all(|pair| {
                pair.len() == 2
                    && pair
                        .bytes()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            })
            || downlink_url(&url).is_none()
            || by_key.values().any(|old| old == &url)
            || by_key.insert(fingerprint, url).is_some()
        {
            return None;
        }
    }
    let destinations = by_key.values().cloned().collect::<Vec<_>>().join(" ");
    if destinations.len() > 4096 {
        return None;
    }
    Some(Routes {
        legacy: None,
        destinations,
        by_key,
    })
}

pub(crate) fn configured() -> &'static Routes {
    static ROUTES: OnceLock<Routes> = OnceLock::new();
    ROUTES.get_or_init(|| {
        let fleet = std::env::var_os("DESQLO_DIRECT_ROUTES");
        let single = std::env::var_os("DESQLO_DIRECT_URL");
        let configured = match (fleet, single) {
            (None, None) => return Routes::default(),
            (Some(raw), None) => raw.to_str().and_then(parse),
            (None, Some(raw)) => raw.to_str().and_then(downlink_url).map(|url| Routes {
                legacy: Some(url.to_owned()),
                destinations: url.to_owned(),
                by_key: BTreeMap::new(),
            }),
            _ => None,
        };
        configured.unwrap_or_else(|| {
            eprintln!("Invalid or conflicting direct routes, using relay only");
            Routes::default()
        })
    })
}

// Restrict the optional CSP exception to a canonical WebSocket endpoint.
// No wildcards, credentials, query strings, fragments or arbitrary paths.
fn downlink_url(raw: &str) -> Option<&str> {
    let url = url::Url::parse(raw).ok()?;
    if raw.len() > 300
        || url.as_str() != raw
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/desqlo/downlink"
        || !url
            .host_str()?
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
        || !(url.scheme() == "wss" || (url.scheme() == "ws" && url.host_str() == Some("127.0.0.1")))
    {
        return None;
    }
    Some(raw)
}

#[test]
fn strict_downlink_destination() {
    for origin in ["wss://studio.example", "ws://127.0.0.1:9191"] {
        assert!(downlink_url(&format!("{origin}/desqlo/downlink")).is_some());
    }
    for origin in [
        "ws://studio.example",
        "wss://*.example",
        "wss://user@studio.example",
        "wss://studio.example?x=",
        "wss://example; script-src *",
        "https://studio.example",
    ] {
        assert!(downlink_url(&format!("{origin}/desqlo/downlink")).is_none());
    }
}

#[test]
fn fleet_is_exact_bounded_and_all_or_nothing() {
    use serde_json::json;
    let entry = |n: u8| {
        json!({
            "fingerprint": desqlo_proto::ed25519_fingerprint(&[n; 32]),
            "url": format!("wss://host-{n}.example/desqlo/downlink"),
        })
    };
    let routes = parse(&json!([entry(1), entry(2)]).to_string()).unwrap();
    assert_eq!(routes.by_key.len(), 2);
    assert_eq!(
        routes.by_key[&desqlo_proto::ed25519_fingerprint(&[1; 32])],
        entry(1)["url"]
    );
    assert!(
        !routes
            .by_key
            .contains_key(&desqlo_proto::ed25519_fingerprint(&[3; 32]))
    );
    assert!(routes.legacy.is_none());
    assert_eq!(routes.destinations.split_whitespace().count(), 2);
    for (field, value) in [
        ("fingerprint", entry(1)["fingerprint"].clone()),
        ("url", entry(1)["url"].clone()),
        ("url", json!("ws://host.invalid/desqlo/downlink")),
        ("fingerprint", json!("11:22")),
        ("unexpected", json!(true)),
    ] {
        let mut other = entry(2);
        other[field] = value;
        assert!(parse(&json!([entry(1), other]).to_string()).is_none());
    }
    let large: Vec<_> = (0..33).map(entry).collect();
    assert!(parse(&json!(large).to_string()).is_none());
}
