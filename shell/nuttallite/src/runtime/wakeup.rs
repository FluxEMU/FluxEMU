use std::{
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

#[derive(Debug, Default)]
struct WakeupState {
    pending: Mutex<bool>,
    condvar: Condvar,
}

#[derive(Debug, Clone, Default)]
pub struct Wakeup {
    state: Arc<WakeupState>,
}

impl Wakeup {
    pub fn notify(&self) {
        *self.state.pending.lock().unwrap() = true;
        self.state.condvar.notify_one();
    }

    pub fn wait(&self, timeout: Duration) {
        let guard = self.state.pending.lock().unwrap();

        let (mut guard, _) = self
            .state
            .condvar
            .wait_timeout_while(guard, timeout, |pending| !*pending)
            .unwrap();

        *guard = false;
    }
}
