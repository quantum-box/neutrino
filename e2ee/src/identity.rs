//! The device list lives in the `keys` crate, which the app and its server use too.

pub use keys::DeviceList;
use serde::{Deserialize, Serialize};

/// What every device shows inside a room. Proves nothing by itself: the device list does.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Badge {
    pub account: String,
    pub person: Vec<u8>,
}
