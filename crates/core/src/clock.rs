//! What time it is, so that tests can say.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::model::Ts;

pub trait Clock: Send + Sync {
    fn now(&self) -> Ts;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Ts {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as Ts)
    }
}
