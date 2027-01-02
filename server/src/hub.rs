//! Live connections. A user may be connected from several devices at once.
use std::{collections::HashMap, sync::Mutex};

use serde::Serialize;
use tokio::sync::mpsc;

/// Messages a slow device may fall behind by before it is disconnected.
/// Clients refetch over REST when they reconnect, so nothing is lost.
const QUEUE: usize = 256;

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Read { room_id: String, user_id: String, seq: i64 },
    /// Something new in an encrypted room: fetch it.
    Envelope { room_id: String, n: i64 },
    Typing { room_id: String, user_id: String },
    /// About a call, sealed: see calls.rs.
    Signal { room_id: String, call: String, bytes: String },
    /// Friends or rooms changed: refetch. Also the first event on every connection.
    Refresh,
}

#[derive(Default)]
pub struct Hub(Mutex<HashMap<String, Vec<(Option<String>, mpsc::Sender<Event>)>>>);

impl Hub {
    pub fn connect(&self, user_id: &str, device: Option<&str>) -> mpsc::Receiver<Event> {
        let (tx, rx) = mpsc::channel(QUEUE);
        self.0.lock().unwrap().entry(user_id.to_owned()).or_default().push((device.map(Into::into), tx));
        rx
    }

    pub fn send(&self, user_id: &str, event: Event) {
        self.send_but(user_id, None, event);
    }

    /// To all devices of a user except the one that it comes from.
    pub fn send_but(&self, user_id: &str, from: Option<&str>, event: Event) {
        let mut users = self.0.lock().unwrap();
        if let Some(devices) = users.get_mut(user_id) {
            devices.retain(|(d, tx)| from.is_some() && d.as_deref() == from || tx.try_send(event.clone()).is_ok());
            if devices.is_empty() {
                users.remove(user_id);
            }
        }
    }

    pub fn is_connected(&self, user_id: &str) -> bool {
        self.0.lock().unwrap().get(user_id).is_some_and(|all| all.iter().any(|(_, tx)| !tx.is_closed()))
    }

    pub fn is_device_connected(&self, user_id: &str, device: &str) -> bool {
        self.0.lock().unwrap().get(user_id).is_some_and(|all| all.iter().any(|(d, tx)| d.as_deref() == Some(device) && !tx.is_closed()))
    }

    /// Ends every live connection. The devices connect again.
    pub fn close(&self) {
        self.0.lock().unwrap().clear();
    }

    /// Ends every live connection of a user.
    pub fn hang_up_all(&self, user_id: &str) {
        self.0.lock().unwrap().remove(user_id);
    }

    /// Ends the live connections of a device that was removed.
    pub fn hang_up(&self, user_id: &str, device: &str) {
        if let Some(devices) = self.0.lock().unwrap().get_mut(user_id) {
            devices.retain(|(d, _)| d.as_deref() != Some(device));
        }
    }
}
