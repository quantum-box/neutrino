//! One process using a device's file, as the app or its notification extension would.
//! worker <device file> <server file> <room> receive <seconds>
//! worker <device file> <server file> <room> send <count> <label>
//! worker <device file> <server file> <room> churn <count> <account to add and remove>
use e2ee::{device::Device, server::Server};
use std::{path::Path, time::{Duration, Instant}};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut d = Device::open(Path::new(&a[1]), Server::open(Path::new(&a[2])).unwrap()).unwrap();
    let n: u64 = a[5].parse().unwrap();
    println!("ready");
    match &*a[4] {
        "receive" => {
            let end = Instant::now() + Duration::from_secs(n);
            while Instant::now() < end {
                d.sync().unwrap();
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        "send" => {
            d.flush(&a[3]).unwrap(); // Finish what an earlier run left behind.
            for i in 0..n {
                let sent = d.send(&a[3], &format!("{} {i}", a[6])).unwrap();
                assert!(sent.waiting.is_none(), "{:?}", sent.waiting);
                println!("{}", sent.id);
            }
        }
        "churn" => {
            for i in 0..n {
                let who = [a[6].as_str()];
                if i % 2 == 0 { d.change(&a[3], &who, &[]) } else { d.change(&a[3], &[], &who) }.unwrap();
                assert!(d.send(&a[3], "changed").unwrap().waiting.is_none());
            }
        }
        other => panic!("unknown action {other}"),
    }
}
