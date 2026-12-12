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
        let next = self.actions_used + 1;
        if next > self.max_actions {
            return Err(BudgetExceeded::MaxActions {
                used: next,
                limit: self.max_actions,
            });
        }
        self.actions_used = next;
        Ok(())
    }

    pub fn consume_observation(&mut self) -> Result<(), BudgetExceeded> {
        let next = self.observations_used + 1;
        if next > self.max_region_observations {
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
            capacity,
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
        while self.order.len() >= self.capacity {
            if let Some(evicted_id) = self.order.pop_front() {
                self.tasks.remove(&evicted_id);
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
            (TaskState::Queued, TaskState::Running)
                | (TaskState::Running, TaskState::WaitingApproval)
                | (TaskState::Running, TaskState::Completed)
                | (TaskState::Running, TaskState::Failed)
                | (TaskState::Running, TaskState::Cancelled)
                | (TaskState::WaitingApproval, TaskState::Running)
                | (TaskState::WaitingApproval, TaskState::Cancelled)
                | (TaskState::WaitingApproval, TaskState::Failed)
                | (_, TaskState::Expired)
        );

        if !valid {
            return Err(TaskStoreError::InvalidTransition {
                from: task.state,
                to: new_state,
            });
        }

        task.state = new_state;
        task.updated_at_ms = now_ms;

        if new_state == TaskState::Running {
            task.budget.start(now_ms);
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

        let approval = self.approvals.get_mut(approval_id).unwrap();
        approval.decision = Some(approved);

        let new_state = if approved {
            TaskState::Running
        } else {
            TaskState::Failed
        };
        self.transition(&task_id, new_state, now_ms)?;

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
