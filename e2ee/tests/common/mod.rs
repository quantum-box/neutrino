//! A family with several devices, and a server that can be made to lie.
#![allow(dead_code)]
use e2ee::{Error, device::*, identity::*, server::*};
use std::path::PathBuf;
use tempfile::TempDir;

pub const R: &str = "family";

pub struct World(pub TempDir);

impl World {
    pub fn new() -> Self {
        Self(TempDir::new().unwrap())
    }
    pub fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }
    pub fn server(&self) -> Server {
        Server::open(&self.path("server.db")).unwrap()
    }
    pub fn first(&self, account: &str, name: &str) -> Device {
        let mut d = Device::first(&self.path(name), self.server(), account).unwrap().0;
        d.finish_setup().unwrap();
        d
    }
    /// A further device that is approved but has not left any packages yet.
    pub fn unready(&self, old: &mut Device, name: &str) -> Device {
        let d = Device::create(&self.path(name), self.server(), &old.account, &old.person().unwrap()).unwrap();
        old.set_listed(&d.key, true).unwrap();
        d
    }
    pub fn further(&self, old: &mut Device, name: &str) -> Device {
        let mut d = self.unready(old, name);
        d.restock().unwrap();
        d
    }
    // What only a dishonest server would do:
    pub fn force_list(&self, list: &DeviceList) {
        self.server().0.execute("INSERT OR REPLACE INTO lists VALUES(?1, ?2)", [&list.account, &serde_json::to_string(list).unwrap()]).unwrap();
    }
    pub fn force_into(&self, room: &str, account: &str) {
        self.server().0.execute("INSERT OR IGNORE INTO people VALUES(?1, ?2)", [room, account]).unwrap();
    }
    /// Everything the server holds, as raw bytes.
    pub fn server_bytes(&self) -> Vec<u8> {
        std::fs::read(self.path("server.db")).unwrap()
    }
}

pub fn texts(d: &Device) -> Vec<String> {
    d.messages(R).unwrap().into_iter().map(|m| m.text).collect()
}

pub fn befriend(devices: &mut [&mut Device], names: &[&str]) {
    for d in devices {
        for n in names {
            d.befriend(n).unwrap();
        }
    }
}

/// Sends, and insists that it left.
pub fn say(d: &mut Device, room: &str, text: &str) {
    let sent = d.send(room, text).unwrap();
    assert!(sent.waiting.is_none(), "{:?}", sent.waiting);
}

/// Sends, and expects it to stay behind.
pub fn stays(d: &mut Device, text: &str) -> Error {
    d.send(R, text).unwrap().waiting.expect("the message must not leave")
}

pub fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

/// Hanako: phone and iPad. Taro: phone and Mac. Grandmother: phone.
pub fn family(w: &World) -> [Device; 5] {
    let mut hana = w.first("hanako", "hana-phone");
    let mut taro = w.first("taro", "taro-phone");
    let mut gran = w.first("gran", "gran-phone");
    let mut pad = w.further(&mut hana, "hana-pad");
    let mut mac = w.further(&mut taro, "taro-mac");
    befriend(&mut [&mut hana, &mut pad, &mut taro, &mut mac, &mut gran], &["hanako", "taro", "gran"]);
    assert!(hana.create_room(R, &[]).unwrap());
    hana.change(R, &["taro", "gran"], &[]).unwrap();
    let mut all = [hana, pad, taro, mac, gran];
    all.iter_mut().for_each(|d| d.sync().unwrap());
    all
}
