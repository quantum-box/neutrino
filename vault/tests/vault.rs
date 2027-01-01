use rusqlite::{Connection, params};
use serde_json::json;
use std::{path::Path, process::{Command, Stdio}, time::Duration};
use vault::{Error, Found, Vault};

const KEY: [u8; 32] = [7; 32];

fn open(path: &Path) -> Vault {
    Vault::open(path, &KEY, &["s".into()], "s").unwrap().0
}

/// The same file as the encryption sees it.
fn inside(path: &Path) -> Connection {
    let db = Connection::open(path).unwrap();
    db.busy_timeout(Duration::from_secs(20)).unwrap();
    db.execute_batch(&format!("PRAGMA key = \"x'{}'\"", "07".repeat(32))).unwrap();
    db
}

/// Puts a message there as if it had been opened.
fn arrive(db: &Connection, from: &str, id: &str, seq: i64, body: &str) {
    db.execute("INSERT INTO opened (room, seq, id, sender, text, missing) VALUES ('r', ?, ?, ?, ?, 0)", params![seq, id, from, body]).unwrap();
}

fn bodies(v: &Vault, limit: i64) -> Vec<String> {
    v.page("r", limit).unwrap().0.iter().map(|m| m["body"].as_str().unwrap().into()).collect()
}

#[test]
fn keeps_everything_encrypted_and_opens_only_with_its_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v.db");
    let v = &mut open(&path);
    arrive(&inside(&path), "hana", "1", 1, "MARKER-message");
    v.queue("x", "r", "MARKER-outgoing", 5).unwrap();
    v.draft("r", "MARKER-draft").unwrap();
    v.keep_home("MARKER-home").unwrap();
    for file in std::fs::read_dir(dir.path()).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        assert!(!bytes.windows(6).any(|w| w == b"MARKER") && !bytes.starts_with(b"SQLite"));
    }
    assert!(Connection::open(&path).unwrap().query_row("SELECT 1 FROM state", [], |_| Ok(())).is_err());
    assert!(matches!(Vault::open(&path, &[8; 32], &["s".into()], "s"), Err(Error::Unreadable)));
    assert_eq!(bodies(&open(&path), 10), ["MARKER-message"], "a wrong key does no harm");
}

#[test]
fn shows_the_newest_page_and_says_whether_there_is_more() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v.db");
    let v = open(&path);
    let db = inside(&path);
    for n in 1..=3 {
        arrive(&db, "hana", &n.to_string(), n, &n.to_string());
    }
    db.execute("INSERT INTO opened (room, seq, id, sender, text, missing, kind) VALUES ('r', 4, 't', 'hana', '旅行', 0, 'title_again')", []).unwrap();
    assert_eq!((bodies(&v, 2), v.page("r", 2).unwrap().1), (vec!["2".into(), "3".into()], true));
    assert_eq!((bodies(&v, 3).len(), v.page("r", 3).unwrap().1), (3, false));
}

#[test]
fn what_i_sent_leaves_the_queue_only_when_my_message_arrives() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v.db");
    let v = &mut open(&path);
    let db = inside(&path);
    db.execute("INSERT INTO me VALUES ('me', '', x'', NULL)", []).unwrap();
    v.draft("r", "おはよう").unwrap();
    v.queue("x", "r", "おはよう", 5).unwrap();
    v.queue("y", "r", "二つ目", 6).unwrap();
    assert_eq!(v.drafts().unwrap(), json!({}));
    // Someone else uses the same id.
    arrive(&db, "hana", "y", 1, "?");
    v.settle().unwrap();
    assert_eq!(v.outgoing().unwrap().len(), 2);
    arrive(&db, "me", "x", 2, "おはよう");
    v.settle().unwrap();
    let left = v.outgoing().unwrap();
    assert_eq!((left.len(), left[0].id.as_str()), (1, "y"));
    // Sent after all, it is a new message in the same place of the queue.
    v.queue("z", "r", "三つ目", 7).unwrap();
    v.hold("y").unwrap();
    v.renew("y", "y2", 9).unwrap();
    let left = v.outgoing().unwrap();
    assert_eq!((left[0].id.as_str(), left[0].held, left[0].created_at, left[1].id.as_str()), ("y2", false, 9, "z"));
}

#[test]
fn a_sticker_waits_like_a_text_and_leaves_the_draft_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (path, broken) = (dir.path().join("v.db"), dir.path().join("v.broken"));
    let kinds = |v: &Vault| v.outgoing().unwrap().into_iter().map(|o| (o.id, o.kind, o.held)).collect::<Vec<_>>();
    let row = |id: &str, kind: &str, held| (id.to_string(), kind.to_string(), held);
    let mut v = open(&path);
    v.queue("x", "r", "まだ", 5).unwrap();
    // A file from before there were stickers.
    drop(v);
    inside(&path).execute_batch("ALTER TABLE outgoing DROP COLUMN kind").unwrap();
    std::fs::copy(&path, &broken).unwrap();
    let mut v = open(&path);
    v.draft("r", "書きかけ").unwrap();
    v.queue_as("y", "r", "sticker", r#"{"id":"thanks"}"#, 6).unwrap();
    assert_eq!(v.drafts().unwrap(), json!({ "r": "書きかけ" }));
    for (kind, body) in [("sticker", "thanks"), ("sticker", r#"{"id":"../x"}"#), ("sticker", r#"{"id":""}"#), ("vote", "{}")] {
        assert!(v.queue_as("z", "r", kind, body, 7).is_err(), "{kind} {body}");
    }
    v.hold("y").unwrap();
    v.renew("y", "y2", 8).unwrap();
    assert_eq!(kinds(&v), [row("x", "", false), row("y2", "sticker", false)]);
    drop(v);
    // Taken over from a damaged file, also from an old one.
    let mut new = open(&dir.path().join("a.db"));
    new.salvage(&path, &KEY).unwrap();
    assert_eq!(kinds(&new), [row("x", "", true), row("y2", "sticker", true)]);
    let mut new = open(&dir.path().join("b.db"));
    new.salvage(&broken, &KEY).unwrap();
    assert_eq!(kinds(&new), [row("x", "", true)]);
}

#[test]
fn a_file_from_a_backup_is_noticed_and_sends_nothing_by_itself() {
    let dir = tempfile::tempdir().unwrap();
    let (path, copy) = (dir.path().join("v.db"), dir.path().join("copy"));
    let at = |known: &[&str], next: &str| Vault::open(&path, &KEY, &known.iter().map(|s| s.to_string()).collect::<Vec<_>>(), next).unwrap();
    let anew = || inside(&path).query_row("SELECT anew FROM state", [], |r| r.get::<_, bool>(0)).unwrap();
    let (mut v, found) = at(&[], "1");
    assert_eq!(found, Found::New);
    v.queue("x", "r", "今から行く", 5).unwrap();
    drop(v);
    std::fs::copy(&path, &copy).unwrap();
    // Killed after remembering the new stamp, before or after the file has it.
    assert_eq!(at(&["1", "2"], "2").1, Found::Same);
    let (v, found) = at(&["1", "2"], "3");
    assert_eq!(found, Found::Same);
    v.discard("x").unwrap();
    assert!(!anew());
    drop(v);
    std::fs::copy(&copy, &path).unwrap();
    let (v, found) = at(&["3"], "4");
    assert_eq!(found, Found::Restored);
    assert!(v.outgoing().unwrap()[0].held);
    drop(v);
    // Its keys may not be used again, even if the app is killed before it could throw them away.
    assert_eq!(at(&["4"], "5").1, Found::Same);
    assert!(anew());
}

/// Runs only as the child of the next test.
#[test]
#[ignore]
fn child() {
    let mut v = open(Path::new(&std::env::var("VAULT").unwrap()));
    for n in std::env::var("FROM").unwrap().parse::<i64>().unwrap().. {
        v.draft("r", "書きかけ").unwrap();
        // The draft goes and the message is stored, both or neither.
        v.queue(&format!("q{n}"), "r", "い", n).unwrap();
        println!("queued {n}");
    }
}

#[test]
fn killed_at_any_moment_nothing_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v.db");
    let mut promised = 0;
    for round in 0..60 {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "child", "--nocapture"]).env("VAULT", &path).env("FROM", (round * 1_000_000).to_string())
            .stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(30 + round * 3));
        child.kill().unwrap();
        let said = child.wait_with_output().unwrap().stdout;
        promised += String::from_utf8_lossy(&said).lines().filter(|l| l.starts_with("queued ")).count();
        assert!(open(&path).outgoing().unwrap().len() >= promised);
    }
    assert!(promised > 60, "killed too early to mean anything: {promised}");
}

#[test]
fn a_damaged_file_gives_back_what_it_can() {
    let dir = tempfile::tempdir().unwrap();
    let (path, broken) = (dir.path().join("v.db"), dir.path().join("v.broken"));
    let v = &mut open(&path);
    let db = inside(&path);
    db.execute_batch("BEGIN").unwrap();
    for n in 1..=400 {
        arrive(&db, "hana", &n.to_string(), n, &"あ".repeat(40));
    }
    db.execute("INSERT INTO rooms (id, cursor, epoch, record) VALUES ('r', 400, 7, '{}')", []).unwrap();
    db.execute_batch("COMMIT").unwrap();
    v.queue("x", "r", "まだ", 5).unwrap();
    v.draft("r", "書きかけ").unwrap();
    let good = std::fs::read(&path).unwrap();
    let (mut kept, mut texts, mut rooms) = (0, 0, 0);
    let pages = good.len() / 4096;
    for page in 0..pages {
        let mut bad = good.clone();
        bad[page * 4096 + 100] ^= 1;
        std::fs::write(&broken, bad).unwrap();
        let fresh = dir.path().join(format!("new{page}.db"));
        let mut v = open(&fresh);
        v.salvage(&broken, &KEY).unwrap();
        texts += v.outgoing().unwrap().iter().filter(|o| o.held && o.body == "まだ").count();
        kept += usize::from(!bodies(&v, 1000).is_empty());
        // It is remembered how far the room had come, but it has to be entered anew.
        rooms += inside(&fresh).query_row("SELECT count(*) FROM rooms WHERE cursor IS NULL AND before = 400 AND epoch = 7", [], |r| r.get::<_, i64>(0)).unwrap() as usize;
    }
    // Only a few pages belong to the queue or lead to everything else. The names of all tables take
    // several of them, and more with every table.
    assert!(texts >= pages - 5 && rooms >= pages - 5 && kept >= pages / 2, "{texts}, {rooms} and {kept} of {pages}");
}

/// Long texts fill pages of their own. Whichever page is bad, the file opens or says that it is
/// damaged, never shows a garbled text, and one bad text does not cost the others.
#[test]
fn one_bad_page_costs_one_long_text() {
    let dir = tempfile::tempdir().unwrap();
    let (path, broken) = (dir.path().join("v.db"), dir.path().join("v.broken"));
    let long = |n: usize| if n % 2 == 0 { "漢".repeat(3000) + &n.to_string() } else { "x".repeat(4900) + &n.to_string() };
    let v = &mut open(&path);
    for n in 1..=20 {
        arrive(&inside(&path), "hana", &n.to_string(), n, &long(n as usize));
    }
    for n in 0..5 {
        v.queue(&format!("q{n}"), "r", &long(n), 5).unwrap();
        v.draft(&format!("d{n}"), &long(n)).unwrap();
    }
    let good = std::fs::read(&path).unwrap();
    let pages = good.len() / 4096;
    let (mut most_queued, mut most_drafts, mut most_messages) = (0, 0, 0);
    for page in 0..pages {
        let mut bad = good.clone();
        bad[page * 4096 + 1000] ^= 1;
        std::fs::write(&broken, &bad).unwrap();
        // As the app does: open, read everything, write.
        if let Ok((v, _)) = Vault::open(&broken, &KEY, &["one".into()], "one") {
            let used = (|| {
                for o in v.outgoing()? {
                    assert!((0..5).any(|n| o.body == long(n)));
                }
                for (_, text) in v.drafts()?.as_object().unwrap() {
                    assert!((0..5).any(|n| *text == long(n)));
                }
                for m in v.page("r", 100)?.0 {
                    assert!((1..=20).any(|n| m["body"] == long(n)));
                }
                v.draft("d0", "新しい")
            })();
            assert!(matches!(used, Ok(()) | Err(vault::Error::Unreadable)), "page {page}: {used:?}");
        }
        std::fs::write(&broken, bad).unwrap();
        let mut v = open(&dir.path().join(format!("new{page}.db")));
        v.salvage(&broken, &KEY).unwrap();
        let queued = v.outgoing().unwrap();
        assert!(queued.iter().all(|o| o.held && (0..5).any(|n| o.id == format!("q{n}") && o.body == long(n))));
        assert!(queued.is_sorted_by(|a, b| a.id < b.id));
        most_queued += usize::from(queued.len() >= 4);
        most_drafts += usize::from(v.drafts().unwrap().as_object().unwrap().len() >= 4);
        let left = v.page("r", 100).unwrap().0.len();
        most_messages += usize::from(left >= 16);
    }
    // Up to four messages begin on the same page and go together. Only the first page and the one
    // that leads to a table cost everything in it, and so do those with the names of the tables.
    assert!(most_queued >= pages - 6 && most_drafts >= pages - 6 && most_messages >= pages - 5, "{most_queued} {most_drafts} {most_messages} of {pages}");
}

/// Those that the person has made stay in the file, also when it has to be rescued.
#[test]
fn stickers_of_my_own_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = (dir.path().join("old.db"), dir.path().join("new.db"));
    let png = |n: u8| [b"\x89PNG\r\n\x1a\n", &[n; 40][..]].concat();
    let v = open(&old);
    v.keep_sticker("a", "ねむい", &png(1), Some(&png(2)), 5).unwrap();
    v.keep_sticker("b", "", &png(3), None, 5).unwrap();
    for (title, picture, plain) in [("あ".repeat(21), png(1), None), ("a\nb".into(), png(1), None), ("".into(), b"\xff\xd8\xff".to_vec(), None), ("".into(), png(1), Some(vec![1])), ("".into(), png(1).repeat(60_000), None)] {
        assert!(v.keep_sticker("c", &title, &picture, plain.as_deref(), 6).is_err());
    }
    let look = |v: &Vault| {
        let names: Vec<_> = v.stickers().unwrap().into_iter().map(|k| (k.id, k.title)).collect();
        let picture = |id, plain| v.sticker(id, plain).unwrap().map(|p| p.to_vec());
        (names, picture("a", false), picture("a", true), picture("b", true), picture("c", false))
    };
    let all = (vec![("b".into(), "".into()), ("a".into(), "ねむい".into())], Some(png(1)), Some(png(2)), Some(png(3)), None);
    assert_eq!(look(&v), all);
    drop(v);
    let mut v = open(&new);
    v.salvage(&old, &KEY).unwrap();
    assert_eq!(look(&v), all);
    v.drop_sticker("b").unwrap();
    assert_eq!(v.sticker_work("set").unwrap(), None);
    v.keep_sticker_work("set", Some("one")).unwrap();
    v.keep_sticker_work("set", Some("two")).unwrap();
    v.keep_sticker_work("talk", Some("three")).unwrap();
    assert_eq!(v.sticker_work("set").unwrap().as_deref(), Some("two"));
    v.keep_sticker_work("set", None).unwrap();
    assert_eq!(v.sticker_work("set").unwrap(), None);
    assert_eq!(v.sticker_work("talk").unwrap().as_deref(), Some("three"));
    assert!(v.keep_sticker_work("other", Some("x")).is_err());
    assert_eq!(v.stickers().unwrap().len(), 1);
}
