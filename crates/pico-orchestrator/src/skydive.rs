//! Live-steering workflow controller (Skydive-style) for multi-step execution.

use pico_core::routing::DeterministicCommandKind;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkydiveState {
    Idle,
    Running { step: usize, total: usize },
    Paused { reason: String },
    Aborted { reason: String },
}

/// Thread-safe live-steering state shared across turns and steering commands.
#[derive(Debug)]
pub struct SkydiveController {
    state: Mutex<SkydiveState>,
    skip_current: AtomicBool,
    abort_flag: AtomicBool,
    paused_flag: AtomicBool,
    last_total: Mutex<usize>,
    last_step: Mutex<usize>,
}

impl Default for SkydiveController {
    fn default() -> Self {
        Self::new()
    }
}

impl SkydiveController {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(SkydiveState::Idle),
            skip_current: AtomicBool::new(false),
            abort_flag: AtomicBool::new(false),
            paused_flag: AtomicBool::new(false),
            last_total: Mutex::new(0),
            last_step: Mutex::new(0),
        }
    }

    pub fn begin_workflow(&self, total: usize) {
        self.skip_current.store(false, Ordering::Release);
        self.abort_flag.store(false, Ordering::Release);
        self.paused_flag.store(false, Ordering::Release);
        if let Ok(mut lt) = self.last_total.lock() {
            *lt = total;
        }
        if let Ok(mut ls) = self.last_step.lock() {
            *ls = 0;
        }
        if let Ok(mut st) = self.state.lock() {
            *st = SkydiveState::Running { step: 0, total };
        }
    }

    pub fn begin_step(&self, step: usize) {
        if let Ok(mut ls) = self.last_step.lock() {
            *ls = step;
        }
        let total = self.last_total.lock().map(|g| *g).unwrap_or(step);
        if let Ok(mut st) = self.state.lock() {
            if matches!(*st, SkydiveState::Running { .. }) {
                *st = SkydiveState::Running { step, total };
            }
        }
    }

    pub fn pause(&self, reason: impl Into<String>) {
        self.paused_flag.store(true, Ordering::Release);
        if let Ok(mut st) = self.state.lock() {
            *st = SkydiveState::Paused {
                reason: reason.into(),
            };
        }
    }

    pub fn resume(&self) {
        self.paused_flag.store(false, Ordering::Release);
        if self.abort_flag.load(Ordering::Acquire) {
            return;
        }
        let step = self.last_step.lock().map(|g| *g).unwrap_or(0);
        let total = self.last_total.lock().map(|g| *g).unwrap_or(0);
        if let Ok(mut st) = self.state.lock() {
            *st = if total > 0 {
                SkydiveState::Running { step, total }
            } else {
                SkydiveState::Idle
            };
        }
    }

    pub fn request_skip_current(&self) {
        self.skip_current.store(true, Ordering::Release);
    }

    pub fn take_skip_current(&self) -> bool {
        self.skip_current.swap(false, Ordering::AcqRel)
    }

    pub fn abort(&self, reason: impl Into<String>) {
        self.abort_flag.store(true, Ordering::Release);
        self.paused_flag.store(false, Ordering::Release);
        if let Ok(mut st) = self.state.lock() {
            *st = SkydiveState::Aborted {
                reason: reason.into(),
            };
        }
    }

    pub fn finish(&self) {
        self.skip_current.store(false, Ordering::Release);
        self.abort_flag.store(false, Ordering::Release);
        self.paused_flag.store(false, Ordering::Release);
        if let Ok(mut lt) = self.last_total.lock() {
            *lt = 0;
        }
        if let Ok(mut ls) = self.last_step.lock() {
            *ls = 0;
        }
        if let Ok(mut st) = self.state.lock() {
            *st = SkydiveState::Idle;
        }
    }

    pub fn state(&self) -> SkydiveState {
        self.state
            .lock()
            .map(|g| g.clone())
            .unwrap_or(SkydiveState::Idle)
    }

    pub fn should_abort(&self) -> bool {
        self.abort_flag.load(Ordering::Acquire)
    }

    pub fn is_paused(&self) -> bool {
        self.paused_flag.load(Ordering::Acquire)
    }
}

/// Identifies destructive or high-impact deterministic commands that require extra guardrails.
/// Explicit `SendEnter` is intentional user action and returns `false`.
pub fn is_sensitive_command(cmd: &DeterministicCommandKind) -> bool {
    matches!(cmd, DeterministicCommandKind::CloseActiveWindow)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skydive_lifecycle_start_pause_resume_skip_abort() {
        let ctrl = SkydiveController::new();
        assert_eq!(ctrl.state(), SkydiveState::Idle);
        assert!(!ctrl.is_paused());
        assert!(!ctrl.should_abort());

        ctrl.begin_workflow(3);
        assert_eq!(ctrl.state(), SkydiveState::Running { step: 0, total: 3 });

        ctrl.begin_step(1);
        assert_eq!(ctrl.state(), SkydiveState::Running { step: 1, total: 3 });

        ctrl.pause("user requested pause");
        assert!(ctrl.is_paused());
        assert_eq!(
            ctrl.state(),
            SkydiveState::Paused {
                reason: "user requested pause".into()
            }
        );

        ctrl.resume();
        assert!(!ctrl.is_paused());
        assert_eq!(ctrl.state(), SkydiveState::Running { step: 1, total: 3 });

        ctrl.request_skip_current();
        assert!(ctrl.take_skip_current());
        assert!(!ctrl.take_skip_current());

        ctrl.abort("user aborted");
        assert!(ctrl.should_abort());
        assert_eq!(
            ctrl.state(),
            SkydiveState::Aborted {
                reason: "user aborted".into()
            }
        );

        // Resume must not resurrect an aborted workflow.
        ctrl.resume();
        assert!(ctrl.should_abort());

        ctrl.finish();
        assert_eq!(ctrl.state(), SkydiveState::Idle);
        assert!(!ctrl.should_abort());
    }

    #[test]
    fn sensitive_command_classification() {
        assert!(is_sensitive_command(
            &DeterministicCommandKind::CloseActiveWindow
        ));
        assert!(!is_sensitive_command(&DeterministicCommandKind::SendEnter));
        assert!(!is_sensitive_command(&DeterministicCommandKind::NewLine));
    }
}
