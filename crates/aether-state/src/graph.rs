use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// Hard upper bound on nodes returned by any structural accessibility query.
pub const MAX_QUERY_NODES: usize = 256;

/// Monotonically increasing host state revision (`>= 1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct StateRevision(pub u64);

impl Default for StateRevision {
    fn default() -> Self {
        Self(1)
    }
}

impl StateRevision {
    pub fn next(self) -> Self {
        Self(self.0.saturating_add(1).max(1))
    }
}

/// Origin classification attached to every observation and verification record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provenance {
    HostNative,
    Accessibility,
    ApplicationAdapter,
    Terminal,
    Filesystem,
    VisualCapture,
    Ocr,
    ClientPrediction,
    Inferred,
    Degraded,
}

impl Provenance {
    /// Whether this observation comes from direct host observation rather than heuristic inference.
    pub fn is_authoritative(self) -> bool {
        matches!(
            self,
            Self::HostNative
                | Self::Accessibility
                | Self::ApplicationAdapter
                | Self::Terminal
                | Self::Filesystem
                | Self::VisualCapture
        )
    }

    /// Only host policy stores are trusted inputs for authorization; screen/UI/terminal data are untrusted.
    pub fn is_trusted_policy_input(self) -> bool {
        matches!(self, Self::HostNative)
    }
}

/// Screen-space bounding rectangle in logical display coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: String,
    pub app_id: String,
    pub title: String,
    pub bounds: Rect,
    pub focused: bool,
    pub pid: Option<u32>,
    pub display_idx: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticNode {
    pub id: String,
    pub window_id: String,
    pub role: String,
    pub name: String,
    pub value: Option<String>,
    pub bounds: Option<Rect>,
    pub focused: bool,
    pub enabled: bool,
    pub actions: Vec<String>,
    pub parent_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentSnapshot {
    pub revision: StateRevision,
    pub timestamp_ms: u64,
    pub active_app: Option<String>,
    pub focused_window_id: Option<String>,
    pub windows: Vec<WindowInfo>,
    pub nodes: Vec<SemanticNode>,
    pub provenance: Provenance,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticDelta {
    pub from_revision: StateRevision,
    pub to_revision: StateRevision,
    pub active_app: Option<String>,
    pub focused_window_changed: Option<Option<String>>,
    pub windows_upsert: Vec<WindowInfo>,
    pub windows_removed: Vec<String>,
    pub nodes_upsert: Vec<SemanticNode>,
    pub nodes_removed: Vec<String>,
    pub provenance: Provenance,
}

/// Bounded structural query over [`EnvironmentGraph`] snapshots.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticQuery {
    pub window_id: Option<String>,
    pub role: Option<String>,
    pub name_contains: Option<String>,
    pub max_nodes: usize,
}

impl SemanticQuery {
    pub fn effective_limit(&self) -> usize {
        if self.max_nodes == 0 {
            MAX_QUERY_NODES
        } else {
            self.max_nodes.min(MAX_QUERY_NODES)
        }
    }
}

/// Authoritative deterministic environment graph held by the host runtime.
#[derive(Debug, Clone)]
pub struct EnvironmentGraph {
    revision: StateRevision,
    timestamp_ms: u64,
    active_app: Option<String>,
    focused_window_id: Option<String>,
    windows: BTreeMap<String, WindowInfo>,
    nodes: BTreeMap<String, SemanticNode>,
    provenance: Provenance,
}

impl Default for EnvironmentGraph {
    fn default() -> Self {
        Self::new()
    }
}

impl EnvironmentGraph {
    pub fn new() -> Self {
        Self {
            revision: StateRevision(1),
            timestamp_ms: 0,
            active_app: None,
            focused_window_id: None,
            windows: BTreeMap::new(),
            nodes: BTreeMap::new(),
            provenance: Provenance::Degraded,
        }
    }

    pub fn revision(&self) -> StateRevision {
        self.revision
    }

    pub fn snapshot(&self) -> EnvironmentSnapshot {
        EnvironmentSnapshot {
            revision: self.revision,
            timestamp_ms: self.timestamp_ms,
            active_app: self.active_app.clone(),
            focused_window_id: self.focused_window_id.clone(),
            windows: self.windows.values().cloned().collect(),
            nodes: self.nodes.values().cloned().collect(),
            provenance: self.provenance,
        }
    }

    /// Replaces current observed windows and semantic nodes, advancing `revision` only when
    /// observable semantic state changed (or `force_advance` is false and state is identical).
    pub fn apply_observation(
        &mut self,
        active_app: Option<String>,
        focused_window_id: Option<String>,
        windows: Vec<WindowInfo>,
        nodes: Vec<SemanticNode>,
        timestamp_ms: u64,
        provenance: Provenance,
    ) -> SemanticDelta {
        let mut next_windows = BTreeMap::new();
        for w in windows {
            next_windows.insert(w.id.clone(), w);
        }
        let mut next_nodes = BTreeMap::new();
        for n in nodes {
            next_nodes.insert(n.id.clone(), n);
        }

        let windows_upsert: Vec<WindowInfo> = next_windows
            .iter()
            .filter(|(k, v)| self.windows.get(*k) != Some(*v))
            .map(|(_, v)| v.clone())
            .collect();
        let next_win_ids: BTreeSet<&str> = next_windows.keys().map(String::as_str).collect();
        let windows_removed: Vec<String> = self
            .windows
            .keys()
            .filter(|k| !next_win_ids.contains(k.as_str()))
            .cloned()
            .collect();

        let nodes_upsert: Vec<SemanticNode> = next_nodes
            .iter()
            .filter(|(k, v)| self.nodes.get(*k) != Some(*v))
            .map(|(_, v)| v.clone())
            .collect();
        let next_node_ids: BTreeSet<&str> = next_nodes.keys().map(String::as_str).collect();
        let nodes_removed: Vec<String> = self
            .nodes
            .keys()
            .filter(|k| !next_node_ids.contains(k.as_str()))
            .cloned()
            .collect();

        let focus_changed =
            (self.focused_window_id != focused_window_id).then(|| focused_window_id.clone());

        let state_changed = self.active_app != active_app
            || focus_changed.is_some()
            || !windows_upsert.is_empty()
            || !windows_removed.is_empty()
            || !nodes_upsert.is_empty()
            || !nodes_removed.is_empty()
            || self.provenance != provenance;

        let from_revision = self.revision;
        if state_changed {
            self.revision = self.revision.next();
            self.active_app = active_app.clone();
            self.focused_window_id = focused_window_id;
            self.windows = next_windows;
            self.nodes = next_nodes;
            self.provenance = provenance;
        }
        self.timestamp_ms = timestamp_ms;

        SemanticDelta {
            from_revision,
            to_revision: self.revision,
            active_app,
            focused_window_changed: focus_changed,
            windows_upsert,
            windows_removed,
            nodes_upsert,
            nodes_removed,
            provenance,
        }
    }

    pub fn query(&self, query: &SemanticQuery) -> Vec<SemanticNode> {
        let limit = query.effective_limit();
        let needle = query.name_contains.as_ref().map(|s| s.to_ascii_lowercase());
        self.nodes
            .values()
            .filter(|node| {
                query
                    .window_id
                    .as_deref()
                    .is_none_or(|wid| node.window_id == wid)
            })
            .filter(|node| {
                query
                    .role
                    .as_deref()
                    .is_none_or(|r| node.role.eq_ignore_ascii_case(r))
            })
            .filter(|node| {
                needle
                    .as_deref()
                    .is_none_or(|sub| node.name.to_ascii_lowercase().contains(sub))
            })
            .take(limit)
            .cloned()
            .collect()
    }
}
