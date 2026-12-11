use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlMode {
    HumanOnly,
    AgentOnly,
    HumanObservingAgent,
    Collaborative,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LeaseError {
    #[error("input lease held by human operator ({0})")]
    HeldByHuman(String),
    #[error("input lease held by another agent ({0})")]
    HeldByOtherAgent(String),
    #[error("lease owner mismatch")]
    OwnerMismatch,
}

/// Time-bounded input ownership state machine preventing human/agent input collisions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlLease {
    pub owner_id: Option<String>,
    pub mode: ControlMode,
    pub revision: u64,
    pub expires_at_ms: u64,
}

impl Default for ControlLease {
    fn default() -> Self {
        Self::new()
    }
}

impl ControlLease {
    pub fn new() -> Self {
        Self {
            owner_id: None,
            mode: ControlMode::HumanOnly,
            revision: 1,
            expires_at_ms: 0,
        }
    }

    pub fn acquire_agent(
        &mut self,
        agent_id: impl Into<String>,
        mode: ControlMode,
        now_ms: u64,
        ttl_ms: u64,
    ) -> Result<(), LeaseError> {
        if mode == ControlMode::HumanOnly {
            return Err(LeaseError::OwnerMismatch);
        }
        let agent_id = agent_id.into();
        let active = self.expires_at_ms > now_ms;
        if active
            && let Some(ref existing) = self.owner_id
            && existing != &agent_id
        {
            if self.mode == ControlMode::HumanOnly {
                return Err(LeaseError::HeldByHuman(existing.clone()));
            }
            return Err(LeaseError::HeldByOtherAgent(existing.clone()));
        }
        self.owner_id = Some(agent_id);
        self.mode = mode;
        self.revision = self.revision.saturating_add(1);
        self.expires_at_ms = now_ms.saturating_add(ttl_ms.max(1));
        Ok(())
    }

    pub fn release(&mut self, owner_id: &str) -> Result<(), LeaseError> {
        if self.owner_id.as_deref() != Some(owner_id) {
            return Err(LeaseError::OwnerMismatch);
        }
        self.owner_id = None;
        self.mode = ControlMode::HumanOnly;
        self.revision = self.revision.saturating_add(1);
        self.expires_at_ms = 0;
        Ok(())
    }

    /// Immediately revokes any active agent input lease in favor of a human operator.
    pub fn human_takeover(&mut self, human_id: impl Into<String>) {
        self.owner_id = Some(human_id.into());
        self.mode = ControlMode::HumanOnly;
        self.revision = self.revision.saturating_add(1);
        self.expires_at_ms = 0;
    }

    /// True if `agent_id` currently owns an unexpired non-`HumanOnly` lease.
    pub fn can_inject_agent_input(&self, agent_id: &str, now_ms: u64) -> bool {
        self.mode != ControlMode::HumanOnly
            && self.expires_at_ms > now_ms
            && self.owner_id.as_deref() == Some(agent_id)
    }
}
