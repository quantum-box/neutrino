//! How long one step takes, with nothing else running.
use e2ee::{device::Device, server::Server};
use std::time::Instant;
fn main() {
    let dir = std::env::args().nth(1).unwrap();
    let dir = std::path::Path::new(&dir);
    let server = || Server::open(&dir.join("server")).unwrap();
    let t = Instant::now();
    let mut a = Device::first(&dir.join("a"), server(), "a").unwrap().0;
    let mut b = Device::first(&dir.join("b"), server(), "b").unwrap().0;
    println!("two new devices {:?}", t.elapsed());
    b.befriend("a").unwrap();
    a.create_room("r", &["b"]).unwrap();
    let time = |what: &str, n: u32, f: &mut dyn FnMut(u32)| {
        let t = Instant::now();
        (0..n).for_each(|i| f(i));
        println!("{what}: {:?} each", t.elapsed() / n);
    };
    time("add or remove a person", 20, &mut |i| if i % 2 == 0 { a.change("r", &["b"], &[]) } else { a.change("r", &[], &["b"]) }.unwrap());
    a.change("r", &["b"], &[]).unwrap();
    time("read 11 invitations", 1, &mut |_| b.sync().unwrap());
    time("send", 50, &mut |i| assert!(a.send("r", &i.to_string()).unwrap().waiting.is_none()));
    time("catch up on 50", 1, &mut |_| b.sync().unwrap());
    time("sync with nothing new", 50, &mut |_| b.sync().unwrap());
}
