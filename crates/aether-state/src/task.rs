use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Queued,
    Running,
    WaitingApproval,
    Completed,
    Failed,
    Cancelled,
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum BudgetExceeded {
    #[error("action budget exceeded: {used}/{limit}")]
    MaxActions { used: u32, limit: u32 },
    #[error("region observation budget exceeded: {used}/{limit}")]
    MaxRegionObservations { used: u32, limit: u32 },
    #[error("task timeout: {elapsed_ms}ms exceeds {limit_ms}ms")]
    Timeout { elapsed_ms: u64, limit_ms: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskBudget {
    pub max_actions: u32,
    pub max_region_observations: u32,
    pub timeout_ms: u64,
    pub actions_used: u32,
    pub observations_used: u32,
    pub started_at_ms: Option<u64>,
}

impl Default for TaskBudget {
    fn default() -> Self {
        Self {
            max_actions: 100,
            max_region_observations: 20,
            timeout_ms: 300_000,
            actions_used: 0,
            observations_used: 0,
            started_at_ms: None,
        }
    }
}

impl TaskBudget {
    pub fn consume_action(&mut self) -> Result<(), BudgetExceeded> {
        let next = self.actions_used.saturating_add(1);
        if self.actions_used >= self.max_actions {
            return Err(BudgetExceeded::MaxActions {
                used: next,
                limit: self.max_actions,
            });
        }
        self.actions_used = next;
        Ok(())
    }

    pub fn consume_observation(&mut self) -> Result<(), BudgetExceeded> {
        let next = self.observations_used.saturating_add(1);
        if self.observations_used >= self.max_region_observations {
            return Err(BudgetExceeded::MaxRegionObservations {
                used: next,
                limit: self.max_region_observations,
            });
        }
        self.observations_used = next;
        Ok(())
    }

    pub fn check_timeout(&self, now_ms: u64) -> Result<(), BudgetExceeded> {
        if let Some(started) = self.started_at_ms {
            let elapsed = now_ms.saturating_sub(started);
            if elapsed > self.timeout_ms {
                return Err(BudgetExceeded::Timeout {
                    elapsed_ms: elapsed,
                    limit_ms: self.timeout_ms,
                });
            }
        }
        Ok(())
    }

    pub fn start(&mut self, now_ms: u64) {
        if self.started_at_ms.is_none() {
            self.started_at_ms = Some(now_ms);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRecord {
    pub task_id: String,
    pub principal_id: String,
    pub description: String,
    pub state: TaskState,
    pub budget: TaskBudget,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    #[serde(default)]
    pub require_approval: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub approval_id: String,
    pub task_id: String,
    pub action_id: String,
    pub principal_id: String,
    pub summary: String,
    pub created_at_ms: u64,
    pub decision: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TaskStoreError {
    #[error("approval id reused, principal mismatch or session approval limit reached")]
    ApprovalRejected,
    #[error("task '{task_id}' not found")]
    NotFound { task_id: String },
    #[error("invalid task transition: {from:?} -> {to:?}")]
    InvalidTransition { from: TaskState, to: TaskState },
    #[error("{0}")]
    BudgetExceeded(#[from] BudgetExceeded),
    #[error("approval '{approval_id}' not found")]
    ApprovalNotFound { approval_id: String },
    #[error("approval '{approval_id}' already decided")]
    ApprovalAlreadyDecided { approval_id: String },
}

pub struct TaskStore {
    capacity: usize,
    order: VecDeque<String>,
    tasks: BTreeMap<String, TaskRecord>,
    approvals: BTreeMap<String, ApprovalRequest>,
}

impl Default for TaskStore {
    fn default() -> Self {
        Self::new(256)
    }
}

impl TaskStore {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            order: VecDeque::with_capacity(capacity),
            tasks: BTreeMap::new(),
            approvals: BTreeMap::new(),
        }
    }

    pub fn create_task(
        &mut self,
        task_id: String,
        principal_id: String,
        description: String,
        budget: TaskBudget,
        now_ms: u64,
        require_approval: bool,
    ) -> &TaskRecord {
        if self.tasks.contains_key(&task_id) {
            return &self.tasks[&task_id];
        }
        while self.order.len() >= self.capacity {
            if let Some(evicted_id) = self.order.pop_front() {
                self.tasks.remove(&evicted_id);
                self.invalidate_pending(&evicted_id);
            } else {
                break;
            }
        }

        let record = TaskRecord {
            task_id: task_id.clone(),
            principal_id,
            description,
            state: TaskState::Queued,
            budget,
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
            require_approval,
        };

        self.order.push_back(task_id.clone());
        self.tasks.insert(task_id.clone(), record);
        self.tasks.get(&task_id).unwrap()
    }

    fn invalidate_pending(&mut self, task_id: &str) {
        for approval in self
            .approvals
            .values_mut()
            .filter(|a| a.task_id == task_id && a.decision.is_none())
        {
            approval.decision = Some(false);
        }
    }

    /// Retire running tasks and pending decisions before returning a snapshot
    /// or evaluating a request. Waiting for review consumes the same task deadline.
    pub fn expire_due(&mut self, now_ms: u64) {
        let due: Vec<_> = self
            .tasks
            .values()
            .filter(|task| {
                matches!(task.state, TaskState::Running | TaskState::WaitingApproval)
                    && task.budget.check_timeout(now_ms).is_err()
            })
            .map(|task| task.task_id.clone())
            .collect();
        for id in due {
            let _ = self.transition(&id, TaskState::Expired, now_ms);
        }
    }

    pub fn transition(
        &mut self,
        task_id: &str,
        new_state: TaskState,
        now_ms: u64,
    ) -> Result<&TaskRecord, TaskStoreError> {
        let task = self
            .tasks
            .get_mut(task_id)
            .ok_or_else(|| TaskStoreError::NotFound {
                task_id: task_id.to_string(),
            })?;

        let valid = matches!(
            (task.state, new_state),
            (TaskState::Queued, TaskState::Running | TaskState::Cancelled)
                | (TaskState::Running, TaskState::WaitingApproval)
                | (TaskState::Running, TaskState::Completed)
                | (TaskState::Running, TaskState::Failed)
                | (TaskState::Running, TaskState::Cancelled)
                | (TaskState::WaitingApproval, TaskState::Running)
                | (TaskState::WaitingApproval, TaskState::Cancelled)
                | (TaskState::WaitingApproval, TaskState::Failed)
                | (
                    TaskState::Queued | TaskState::Running | TaskState::WaitingApproval,
                    TaskState::Expired
                )
        );

        if !valid {
            return Err(TaskStoreError::InvalidTransition {
                from: task.state,
                to: new_state,
            });
        }

        let leaving_wait = task.state == TaskState::WaitingApproval;
        task.state = new_state;
        task.updated_at_ms = now_ms;

        if new_state == TaskState::Running {
            task.budget.start(now_ms);
        }

        if leaving_wait {
            self.invalidate_pending(task_id);
        }
        Ok(self.tasks.get(task_id).unwrap())
    }

    pub fn check_and_consume_budget(
        &mut self,
        task_id: &str,
        is_observation: bool,
        now_ms: u64,
    ) -> Result<(), TaskStoreError> {
        let task = self
            .tasks
            .get_mut(task_id)
            .ok_or_else(|| TaskStoreError::NotFound {
                task_id: task_id.to_string(),
            })?;

        if task.state != TaskState::Running {
            return Err(TaskStoreError::InvalidTransition {
                from: task.state,
                to: TaskState::Running,
            });
        }
        let result = task.budget.check_timeout(now_ms).and_then(|()| {
            if is_observation {
                task.budget.consume_observation()
            } else {
                task.budget.consume_action()
            }
        });

        match result {
            Ok(()) => Ok(()),
            Err(budget_err) => {
                // Auto-transition to Failed
                task.state = TaskState::Failed;
                task.updated_at_ms = now_ms;
                Err(TaskStoreError::BudgetExceeded(budget_err))
            }
        }
    }

    pub fn request_approval(
        &mut self,
        approval_id: String,
        task_id: String,
        action_id: String,
        principal_id: String,
        summary: String,
        now_ms: u64,
    ) -> Result<&ApprovalRequest, TaskStoreError> {
        self.expire_due(now_ms);
        if approval_id.is_empty()
            || approval_id.len() > 512
            || action_id.len() > 256
            || principal_id.len() > 256
            || summary.len() > 4096
        {
            return Err(TaskStoreError::ApprovalRejected);
        }
        // Verify task exists and is Running
        let task = self
            .tasks
            .get(&task_id)
            .ok_or_else(|| TaskStoreError::NotFound {
                task_id: task_id.clone(),
            })?;

        if task.state != TaskState::Running {
            return Err(TaskStoreError::InvalidTransition {
                from: task.state,
                to: TaskState::WaitingApproval,
            });
        }

        // Keep decided IDs as replay tombstones for this session.
        if self.approvals.contains_key(&approval_id)
            || self.approvals.len() >= self.capacity
            || task.principal_id != principal_id
        {
            return Err(TaskStoreError::ApprovalRejected);
        }
        // Transition to WaitingApproval
        self.transition(&task_id, TaskState::WaitingApproval, now_ms)?;

        let request = ApprovalRequest {
            approval_id: approval_id.clone(),
            task_id,
            action_id,
            principal_id,
            summary,
            created_at_ms: now_ms,
            decision: None,
        };

        self.approvals.insert(approval_id.clone(), request);
        Ok(self.approvals.get(&approval_id).unwrap())
    }

    pub fn decide_approval(
        &mut self,
        approval_id: &str,
        approved: bool,
        now_ms: u64,
    ) -> Result<(&ApprovalRequest, &TaskRecord), TaskStoreError> {
        self.expire_due(now_ms);
        let approval =
            self.approvals
                .get(approval_id)
                .ok_or_else(|| TaskStoreError::ApprovalNotFound {
                    approval_id: approval_id.to_string(),
                })?;

        if approval.decision.is_some() {
            return Err(TaskStoreError::ApprovalAlreadyDecided {
                approval_id: approval_id.to_string(),
            });
        }

        let task_id = approval.task_id.clone();

        if !self
            .tasks
            .get(&task_id)
            .is_some_and(|t| t.state == TaskState::WaitingApproval)
        {
            return Err(TaskStoreError::ApprovalRejected);
        }

        let new_state = if approved {
            TaskState::Running
        } else {
            TaskState::Failed
        };
        self.transition(&task_id, new_state, now_ms)?;
        self.approvals.get_mut(approval_id).unwrap().decision = Some(approved);

        let approval = self.approvals.get(approval_id).unwrap();
        let task = self.tasks.get(&task_id).unwrap();
        Ok((approval, task))
    }

    pub fn get_task(&self, task_id: &str) -> Option<&TaskRecord> {
        self.tasks.get(task_id)
    }

    pub fn list_tasks(&self) -> Vec<&TaskRecord> {
        self.order
            .iter()
            .filter_map(|id| self.tasks.get(id))
            .collect()
    }

    pub fn list_pending_approvals(&self) -> Vec<&ApprovalRequest> {
        self.approvals
            .values()
            .filter(|a| a.decision.is_none())
            .collect()
    }
}

#[cfg(test)]
mod guard_tests {
    use super::*;

    #[test]
    fn expired_approval_never_resumes_work() {
        let mut store = TaskStore::new(2);
        let budget = TaskBudget {
            timeout_ms: 10,
            ..Default::default()
        };
        store.create_task("t".into(), "p".into(), "".into(), budget, 0, true);
        store.transition("t", TaskState::Running, 1).unwrap();
        store
            .request_approval(
                "a".into(),
                "t".into(),
                "act".into(),
                "p".into(),
                "review".into(),
                2,
            )
            .unwrap();
        assert!(store.decide_approval("a", true, 12).is_err());
        assert!(store.list_pending_approvals().is_empty());
        assert_eq!(store.get_task("t").unwrap().state, TaskState::Expired);
        assert!(store.transition("t", TaskState::Running, 13).is_err());
    }

    #[test]
    fn cancellation_invalidates_approval_and_preserves_budget() {
        let mut store = TaskStore::new(4);
        store.create_task(
            "t".into(),
            "owner".into(),
            "".into(),
            TaskBudget::default(),
            1,
            true,
        );
        store.transition("t", TaskState::Running, 2).unwrap();
        store.check_and_consume_budget("t", false, 3).unwrap();
        let request = |store: &mut TaskStore| {
            store
                .request_approval(
                    "id".into(),
                    "t".into(),
                    "a".into(),
                    "owner".into(),
                    "".into(),
                    4,
                )
                .map(|_| ())
        };
        request(&mut store).unwrap();
        assert!(store.check_and_consume_budget("t", false, 5).is_err());
        store.decide_approval("id", true, 6).unwrap();
        assert!(request(&mut store).is_err());
        store
            .request_approval(
                "next".into(),
                "t".into(),
                "b".into(),
                "owner".into(),
                "".into(),
                7,
            )
            .unwrap();
        store.transition("t", TaskState::Cancelled, 8).unwrap();
        assert!(store.list_pending_approvals().is_empty());
        assert!(store.decide_approval("next", true, 9).is_err());
        let task = store.create_task(
            "t".into(),
            "other".into(),
            "".into(),
            TaskBudget::default(),
            10,
            false,
        );
        assert_eq!(task.state, TaskState::Cancelled);
        assert_eq!(task.budget.actions_used, 1);
        assert!(store.check_and_consume_budget("t", false, 11).is_err());
    }
}
