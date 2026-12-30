//! What goes on after a request was answered. Before the server stops, it waits for that.
use std::{future::Future, time::Duration};

use tokio::sync::watch;

use crate::clock;

pub struct Tasks(watch::Sender<usize>);

/// Something that is going on, until this is dropped.
pub struct Busy(watch::Sender<usize>);

impl Default for Tasks {
    fn default() -> Self {
        Self(watch::Sender::new(0))
    }
}

impl Tasks {
    pub fn begin(&self) -> Busy {
        self.0.send_modify(|n| *n += 1);
        Busy(self.0.clone())
    }

    pub fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) {
        let busy = self.begin();
        clock::spawn(async move {
            let _busy = busy;
            work.await;
        });
    }

    /// Waits until nothing is going on, but no longer than this.
    pub async fn done(&self, most: Duration) {
        let _ = clock::within(most, self.0.subscribe().wait_for(|n| *n == 0)).await;
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n -= 1);
    }
}
