//! Real processes sharing one device file, killed without warning.
use e2ee::{device::Device, server::Server};
use std::{collections::HashSet, io::{BufRead, BufReader}, path::Path, process::{Child, ChildStdout, Command, Stdio}, time::Duration};

const R: &str = "room";

fn device(dir: &Path, name: &str) -> Device {
    Device::first(&dir.join(name), Server::open(&dir.join("server")).unwrap(), name).unwrap().0
}

fn pair(dir: &Path) -> (Device, Device) {
    let (mut a, mut b) = (device(dir, "a"), device(dir, "b"));
    b.befriend("a").unwrap();
    a.create_room(R, &["b"]).unwrap();
    a.change(R, &["b"], &[]).unwrap();
    b.sync().unwrap();
    (a, b)
}

type Job = (Child, BufReader<ChildStdout>);

/// Starts a worker, and returns once it has opened the file.
fn run(dir: &Path, name: &str, args: &[&str]) -> Job {
    let mut child = Command::new(env!("CARGO_BIN_EXE_worker"))
        .args([dir.join(name).to_str().unwrap(), dir.join("server").to_str().unwrap(), R])
        .args(args).stdout(Stdio::piped()).spawn().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    out.read_line(&mut String::new()).unwrap();
    (child, out)
}

/// Waits for the workers to get something done, however busy the computer is, and then a little more.
fn progress(d: &Device, what: &str, more: Duration) {
    let count = || d.server.0.query_row(what, [], |r| r.get::<_, i64>(0)).unwrap();
    let (before, start) = (count(), std::time::Instant::now());
    while count() == before {
        assert!(start.elapsed() < Duration::from_secs(20), "nothing happens any more");
        std::thread::sleep(Duration::from_millis(1));
    }
    std::thread::sleep(more);
}

fn kill(jobs: &mut [Job]) {
    for (j, _) in jobs.iter_mut() {
        assert!(j.try_wait().unwrap().is_none(), "a worker stopped by itself");
        j.kill().unwrap();
    }
    for (j, _) in jobs {
        j.wait().unwrap();
    }
}

fn check(a: &mut Device, b: &mut Device) -> Vec<String> {
    a.flush(R).unwrap();
    b.flush(R).unwrap();
    a.sync().unwrap();
    b.sync().unwrap();
    let (x, y) = (a.messages(R).unwrap(), b.messages(R).unwrap());
    assert_eq!(x, y);
    assert!(x.iter().all(|m| m.missing == 0));
    assert!(a.refused(R).unwrap().is_empty() && b.refused(R).unwrap().is_empty(), "{:?} {:?}", a.refused(R), b.refused(R));
    let ids: Vec<_> = x.into_iter().map(|m| m.id).collect();
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
    ids
}

/// Two processes of B receive while two more processes of B send, and A sends too.
#[test]
fn app_and_extension_share_one_file() {
    let dir = tempfile::tempdir().unwrap();
    let (mut a, mut b) = pair(dir.path());
    let mut jobs = vec![
        run(dir.path(), "b", &["receive", "6"]),
        run(dir.path(), "b", &["receive", "6"]),
        run(dir.path(), "b", &["send", "60", "app"]),
        run(dir.path(), "b", &["send", "60", "extension"]),
        run(dir.path(), "a", &["send", "60", "friend"]),
    ];
    for (j, out) in &mut jobs {
        std::io::copy(out, &mut std::io::sink()).unwrap();
        assert!(j.wait().unwrap().success());
    }
    assert_eq!(check(&mut a, &mut b).len(), 180);
}

/// Kills the sender and the receivers at varying moments, again and again.
#[test]
fn killed_at_any_moment() {
    let dir = tempfile::tempdir().unwrap();
    let (mut a, mut b) = pair(dir.path());
    let mut promised = vec![];
    for round in 0..600u64 {
        // On a busy computer, fewer messages get out before each kill. Then it takes more rounds.
        if round >= 120 && promised.len() > 200 {
            break;
        }
        let mut jobs = vec![
            run(dir.path(), "a", &["send", "1000", "a"]),
            run(dir.path(), "b", &["send", "1000", "b"]),
            run(dir.path(), "b", &["receive", "60"]),
        ];
        progress(&a, "SELECT count(*) FROM log", Duration::from_micros(round % 120 * 997));
        kill(&mut jobs);
        for (_, out) in jobs {
            promised.extend(out.split(b'\n').map(|l| l.unwrap()).filter(|l| l.len() == 32).map(|l| String::from_utf8(l).unwrap()));
        }
    }
    let ids: HashSet<_> = check(&mut a, &mut b).into_iter().collect();
    println!("{} sent, {} reported as sent before a kill", ids.len(), promised.len());
    assert!(promised.len() > 200);
    assert!(promised.iter().all(|p| ids.contains(p)));
}

/// The same while people are being added and removed.
#[test]
fn killed_while_the_room_changes() {
    let dir = tempfile::tempdir().unwrap();
    let (mut a, mut b) = pair(dir.path());
    let mut c = device(dir.path(), "c");
    c.befriend("a").unwrap();
    for round in 0..60u64 {
        c.restock().unwrap();
        let mut jobs = [
            run(dir.path(), "a", &["churn", "1000", "c"]),
            run(dir.path(), "b", &["send", "1000", "b"]),
            run(dir.path(), "c", &["receive", "60"]),
        ];
        progress(&a, "SELECT epoch FROM rooms WHERE id = 'room'", Duration::from_micros(round * 1_337));
        kill(&mut jobs);
    }
    check(&mut a, &mut b);
    c.restock().unwrap();
    a.change(R, &["c"], &[]).unwrap();
    assert!(a.send(R, "last").unwrap().waiting.is_none());
    c.sync().unwrap();
    assert_eq!(c.messages(R).unwrap().last().unwrap().text, "last");
    let changes = a.server.0.query_row("SELECT epoch FROM rooms WHERE id = 'room'", [], |r| r.get::<_, i64>(0)).unwrap();
    println!("{changes} changes to the room");
    assert!(changes > 60);
}
