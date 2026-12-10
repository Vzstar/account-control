use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::json;
use tokio::sync::Notify;

use crate::error::CoreError;
use crate::store::Store;

#[derive(Debug, Clone)]
pub struct ShutdownReport {
    pub drained_cleanly: bool,
    pub remaining_in_flight: usize,
    pub transitioned_deliveries: usize,
    pub terminated_children: usize,
    pub wal_checkpointed: bool,
}

#[derive(Clone, Default)]
pub struct ShutdownCoordinator {
    shutting_down: Arc<AtomicBool>,
    in_flight: Arc<AtomicUsize>,
    idle_notify: Arc<Notify>,
    child_pids: Arc<Mutex<HashSet<u32>>>,
}

pub struct InFlightGuard {
    coordinator: ShutdownCoordinator,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let prev = self.coordinator.in_flight.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 {
            self.coordinator.idle_notify.notify_waiters();
        }
    }
}

impl ShutdownCoordinator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::Acquire)
    }

    pub fn active_in_flight(&self) -> usize {
        self.in_flight.load(Ordering::Acquire)
    }

    pub fn try_enter_in_flight(&self) -> Option<InFlightGuard> {
        if self.shutting_down.load(Ordering::Acquire) {
            return None;
        }
        self.in_flight.fetch_add(1, Ordering::AcqRel);
        if self.shutting_down.load(Ordering::Acquire) {
            let prev = self.in_flight.fetch_sub(1, Ordering::AcqRel);
            if prev == 1 {
                self.idle_notify.notify_waiters();
            }
            return None;
        }
        Some(InFlightGuard {
            coordinator: self.clone(),
        })
    }

    pub fn register_child_pid(&self, pid: u32) {
        self.child_pids
            .lock()
            .expect("child_pids mutex poisoned")
            .insert(pid);
    }

    pub fn unregister_child_pid(&self, pid: u32) {
        self.child_pids
            .lock()
            .expect("child_pids mutex poisoned")
            .remove(&pid);
    }

    pub fn tracked_child_pids(&self) -> Vec<u32> {
        self.child_pids
            .lock()
            .expect("child_pids mutex poisoned")
            .iter()
            .copied()
            .collect()
    }

    pub async fn begin_shutdown(
        &self,
        store: &Store,
        grace_timeout: Duration,
        now: DateTime<Utc>,
    ) -> Result<ShutdownReport, CoreError> {
        self.shutting_down.store(true, Ordering::Release);

        let drained_cleanly = if self.active_in_flight() == 0 {
            true
        } else {
            tokio::time::timeout(grace_timeout, async {
                loop {
                    let notified = self.idle_notify.notified();
                    if self.active_in_flight() == 0 {
                        break;
                    }
                    notified.await;
                }
            })
            .await
            .is_ok()
        };

        let remaining_in_flight = self.active_in_flight();

        let recovered = store.recover_interrupted_deliveries(now, true)?;
        for (delivery_id, account_id, old_status, new_status) in &recovered {
            let _ = store.record_audit_event(
                "delivery_shutdown_checkpointed",
                "draft_delivery",
                delivery_id,
                Some(account_id),
                "warning",
                &format!(
                    "Graceful shutdown transitioned in-flight delivery from {} to {}",
                    old_status.as_str(),
                    new_status.as_str()
                ),
                json!({
                    "from": old_status.as_str(),
                    "to": new_status.as_str(),
                    "drained_cleanly": drained_cleanly,
                }),
                now,
            );
        }

        let lingering_pids: Vec<u32> = {
            let mut guard = self.child_pids.lock().expect("child_pids mutex poisoned");
            guard.drain().collect()
        };
        let mut terminated_children = 0usize;
        for pid in lingering_pids {
            if terminate_pid(pid) {
                terminated_children += 1;
            }
        }

        store.checkpoint_wal()?;

        Ok(ShutdownReport {
            drained_cleanly,
            remaining_in_flight,
            transitioned_deliveries: recovered.len(),
            terminated_children,
            wal_checkpointed: true,
        })
    }
}

fn terminate_pid(pid: u32) -> bool {
    #[cfg(windows)]
    {
        std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .status()
            .is_ok_and(|s| s.success())
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status()
            .is_ok_and(|s| s.success())
    }
}
