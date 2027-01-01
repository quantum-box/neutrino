use serde_json::{Value, json};
use vault::photos::{MOST, Photo, open, seal};

fn jpeg(len: usize) -> Vec<u8> {
    [&[0xff, 0xd8, 0xff][..], &vec![7; len - 3]].concat()
}

#[test]
fn only_the_photo_that_was_sent_opens() {
    let data = jpeg(100_000);
    let (photo, sealed) = seal(&data, 1600, 1200).unwrap();
    assert_eq!(open(&photo, &sealed).unwrap()[..], data);
    assert!(!sealed.windows(16).any(|w| w == [7; 16]), "nothing of it is readable");

    let (other, others) = seal(&data, 1600, 1200).unwrap();
    assert!(other.file != photo.file && other.key != photo.key);
    assert!(open(&photo, &others).is_err());
    // The file of another photo, passed off as this one with a hash that fits.
    assert!(open(&Photo { hash: other.hash.clone(), key: other.key.clone(), ..photo.clone() }, &others).is_err());
    let mut changed = sealed.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert!(open(&photo, &changed).is_err());
    assert!(open(&photo, &sealed[..sealed.len() - 1]).is_err() && open(&photo, &[]).is_err());
}

#[test]
fn the_size_says_little_and_has_a_limit() {
    let size = |len| seal(&jpeg(len), 1, 1).unwrap().1.len();
    assert_eq!(size(10), size(60_000));
    assert!(size(60_000) < size(70_000));
    assert!(size(MOST) <= 4 << 20);
    assert!(seal(&jpeg(MOST + 1), 1, 1).is_err());
    assert!(seal(b"GIF89a", 1, 1).is_err());
}

#[test]
fn a_message_that_nobody_could_show_is_no_photo() {
    let good = serde_json::to_value(seal(&jpeg(10), 3, 4).unwrap().0).unwrap();
    let read = |change: Value| {
        let mut v = good.clone();
        v.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        Photo::read(&v.to_string())
    };
    assert!(read(json!({})).is_some());
    for bad in [
        json!({ "file": "../../../../../../../../etc/pass" }), json!({ "file": "ABCDEF0123456789ABCDEF0123456789" }), json!({ "file": "" }),
        json!({ "key": "00" }), json!({ "hash": "" }), json!({ "w": 0 }), json!({ "h": 1_000_000 }), json!({ "w": 1.5 }),
    ] {
        assert!(read(bad.clone()).is_none(), "{bad}");
    }
}

#[test]
fn the_app_gets_the_same_back() {
    let call = |v: Value| serde_json::from_str::<Value>(&vault::ffi::call(&v.to_string())).unwrap();
    let sealed = call(json!({ "path": "", "op": "seal_photo", "jpeg": "/9j/AAEC", "w": 3, "h": 4 }));
    let opened = call(json!({ "path": "", "op": "open_photo", "photo": sealed["photo"], "sealed": sealed["sealed"] }));
    assert_eq!(opened, json!({ "jpeg": "/9j/AAEC" }));
    assert!(call(json!({ "path": "", "op": "open_photo", "photo": sealed["photo"], "sealed": "AAAA" }))["error"].is_string());
    // A sticker goes the same way.
    let sealed = call(json!({ "path": "", "op": "seal_photo", "jpeg": "iVBORw0KGgo=", "w": 3, "h": 4 }));
    assert_eq!(call(json!({ "path": "", "op": "open_photo", "photo": sealed["photo"], "sealed": sealed["sealed"] })), json!({ "jpeg": "iVBORw0KGgo=" }));
}
