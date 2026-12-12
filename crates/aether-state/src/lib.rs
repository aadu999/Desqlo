//! Authoritative semantic environment graph, execution lease state machine,
//! precondition validation, and bounded FIFO idempotency journal for Desqlo Aether.
//!
//! This crate intentionally performs zero I/O so host agents, MCP gateways, and tests
//! share identical deterministic types and security invariants (such as the
//! provenance firewall in [`Provenance::is_trusted_policy_input`] and immediate human
//! takeover in [`ControlLease::human_takeover`]).

pub mod action;
pub mod graph;
pub mod journal;
pub mod lease;
pub mod policy;
pub mod task;

pub use action::{
    ActionCapability, ActionOperation, ActionRequest, ActionResult, ActionStatus, AuditRecord,
    Precondition, PreconditionFailure, VerificationEvidence, check_preconditions,
};
pub use graph::{
    EnvironmentGraph, EnvironmentSnapshot, MAX_QUERY_NODES, Provenance, Rect, SemanticDelta,
    SemanticNode, SemanticQuery, StateRevision, WindowInfo,
};
pub use journal::IdempotencyJournal;
pub use lease::{ControlLease, ControlMode, LeaseError};
pub use policy::{ExecutionPolicy, PolicyVerdict};
pub use task::{
    ApprovalRequest, BudgetExceeded, TaskBudget, TaskRecord, TaskState, TaskStore, TaskStoreError,
};
