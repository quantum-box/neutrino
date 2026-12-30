//! The friend on the other end of the iPhone test.
//! friend <folder> invite <account> | friend <folder> say <text> | friend <folder> read
use e2ee::{device::Device, server::Server};
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = Path::new(&a[1]);
    let server = Server::open(&dir.join("server.db")).unwrap();
    let file = dir.join("friend.db");
    let mut d = if file.exists() {
        Device::open(&file, server).unwrap()
    } else {
        let (mut d, _) = Device::first(&file, server, "花子").unwrap();
        d.finish_setup().unwrap();
        d.create_room("family", &[]).unwrap();
        d
    };
    match &*a[2] {
        "invite" => d.change("family", &[&a[3]], &[]).unwrap(),
        "say" => { assert!(d.send("family", &a[3]).unwrap().waiting.is_none()); }
        _ => {
            d.sync().unwrap();
            for m in d.messages("family").unwrap() { println!("{}: {}", m.from, m.text); }
        }
    }
}
