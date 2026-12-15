use crate::engines::CancellationToken;
use std::collections::HashMap;
use std::sync::Mutex;
use tokio::sync::watch;

/// Tracks active background tasks so the frontend can cancel them safely.
#[derive(Default)]
pub struct TaskRegistry {
    active: Mutex<HashMap<String, watch::Sender<bool>>>,
}

impl TaskRegistry {
    pub fn register(&self, task_id: String) -> CancellationToken {
        let (tx, token) = CancellationToken::pair();
        if let Ok(mut map) = self.active.lock() {
            map.insert(task_id, tx);
        }
        token
    }

    pub fn cancel(&self, task_id: &str) -> bool {
        if let Ok(map) = self.active.lock() {
            if let Some(tx) = map.get(task_id) {
                let _ = tx.send(true);
                return true;
            }
        }
        false
    }

    pub fn unregister(&self, task_id: &str) {
        if let Ok(mut map) = self.active.lock() {
            map.remove(task_id);
        }
    }

    pub fn has_active_tasks(&self) -> bool {
        self.active
            .lock()
            .map(|map| !map.is_empty())
            .unwrap_or(false)
    }
}
