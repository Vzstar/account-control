use chrono::{DateTime, Duration, Utc};
use std::sync::{Arc, RwLock};

pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

#[derive(Debug, Default, Clone)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

#[derive(Debug, Clone)]
pub struct ManualClock {
    current: Arc<RwLock<DateTime<Utc>>>,
}

impl ManualClock {
    pub fn new(initial: DateTime<Utc>) -> Self {
        Self {
            current: Arc::new(RwLock::new(initial)),
        }
    }

    pub fn advance(&self, delta: Duration) -> DateTime<Utc> {
        let mut guard = self.current.write().expect("manual clock lock poisoned");
        *guard += delta;
        *guard
    }

    pub fn set(&self, time: DateTime<Utc>) {
        let mut guard = self.current.write().expect("manual clock lock poisoned");
        *guard = time;
    }
}

impl Clock for ManualClock {
    fn now(&self) -> DateTime<Utc> {
        *self.current.read().expect("manual clock lock poisoned")
    }
}
