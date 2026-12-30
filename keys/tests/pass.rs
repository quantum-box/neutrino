use keys::{Code, CodeBox, DeviceList, Key, Mailbox, Parcel, ffi::call, hex::decode};
use serde_json::{Value, json};

#[test]
fn only_the_right_one_can_receive_it() {
    let (person, a, b, thief) = (Key::generate().unwrap(), Key::generate().unwrap(), Key::generate().unwrap(), Key::generate().unwrap());
    let list = DeviceList::new("hana", person.public()).with(&person.pair, a.public(), false).unwrap().with(&a.pair, b.public(), false).unwrap();
    for to in [&b] {
        let parcel = a.send("hana", &to.mailbox("hana").unwrap(), "log 1", b"secret").unwrap();
        parcel.verify("hana", &list).unwrap();
        assert_eq!(&to.receive("hana", &parcel).unwrap()[..], b"secret");
        assert!(thief.receive("hana", &parcel).is_err() && to.receive("taro", &parcel).is_err());
        assert!(parcel.verify("taro", &list).is_err());
        // Any change is noticed.
        for (field, text) in [("about", "log 2".to_string()), ("to", hex(thief.public())), ("by", hex(b.public()))] {
            let mut v = serde_json::to_value(&parcel).unwrap();
            v[field] = text.into();
            let changed: Parcel = serde_json::from_value(v).unwrap();
            assert!(changed.verify("hana", &list).is_err(), "{field}");
        }
    }
    // The same key always has the same mailbox.
    assert_eq!(b.mailbox("hana").unwrap().public, b.mailbox("hana").unwrap().public);
    assert_ne!(b.mailbox("hana").unwrap().public, b.mailbox("taro").unwrap().public);
}

#[test]
fn a_stranger_or_a_removed_device_sends_nothing() {
    let (person, a, b, thief) = (Key::generate().unwrap(), Key::generate().unwrap(), Key::generate().unwrap(), Key::generate().unwrap());
    let list = DeviceList::new("hana", person.public()).with(&person.pair, a.public(), false).unwrap().with(&a.pair, b.public(), false).unwrap();
    let to = b.mailbox("hana").unwrap();
    assert!(thief.send("hana", &to, "x", b"s").unwrap().verify("hana", &list).is_err());
    let parcel = a.send("hana", &to, "x", b"s").unwrap();
    assert!(parcel.verify("hana", &list.with(&b.pair, a.public(), true).unwrap()).is_err());
    // The server cannot put its own mailbox in place of someone's.
    let mut v = serde_json::to_value(&to).unwrap();
    v["public"] = hex(&thief.mailbox("hana").unwrap().public).into();
    let swapped: Mailbox = serde_json::from_value(v).unwrap();
    assert!(a.send("hana", &swapped, "x", b"s").is_err());
}

fn hex(b: &[u8]) -> String {
    keys::hex::encode(b)
}

fn ask(v: Value) -> Value {
    let a: Value = serde_json::from_str(&call(&v.to_string())).unwrap();
    assert!(a["error"].is_null(), "{a}");
    a
}

#[test]
fn a_new_code_opens_what_comes_later_and_the_old_one_does_not() {
    let device = ask(json!({ "op": "device" }));
    let made = ask(json!({ "op": "person", "account": "hana", "device": device["secret"] }));
    let (list, rec) = (&made["mine"]["list"], &made["recovery"]);
    let new = ask(json!({ "op": "new_code", "account": "hana", "list": list, "code": rec["code"], "sealed": rec["sealed"], "device": device["secret"], "n": 1 }));
    let key = Key::from_bytes(&decode(device["secret"].as_str().unwrap()).unwrap()).unwrap();
    let listed: DeviceList = serde_json::from_str(list.as_str().unwrap()).unwrap();
    let boxes: Vec<CodeBox> = [&rec["box"], &new["box"]].iter().map(|b| serde_json::from_str(b.as_str().unwrap()).unwrap()).collect();
    assert_eq!((boxes[0].n, boxes[1].n), (1, 2));
    let codes: Vec<Code> = [&rec["code"], &new["code"]].iter().map(|c| Code::read(c.as_str().unwrap()).unwrap()).collect();
    for i in 0..2 {
        boxes[i].verify("hana", &listed).unwrap();
        assert!(boxes[i].verify("taro", &listed).is_err());
        let parcel = key.send_to_code("hana", &boxes[i], "log", b"secret").unwrap();
        assert_eq!(&codes[i].receive("hana", &parcel).unwrap()[..], b"secret");
        assert!(codes[1 - i].receive("hana", &parcel).is_err());
        let found = ask(json!({ "op": "finder", "code": codes[i].show().unwrap() }))["finder"].as_str().unwrap().to_string();
        use sha2::Digest;
        assert_eq!(boxes[i].find, hex(&sha2::Sha256::digest(found.as_bytes())));
    }
    // A stranger's device cannot make one for this person, even with its own person key.
    let other = ask(json!({ "op": "person", "account": "hana", "device": ask(json!({ "op": "device" }))["secret"] }));
    let forged: CodeBox = serde_json::from_str(other["recovery"]["box"].as_str().unwrap()).unwrap();
    assert!(forged.verify("hana", &listed).is_err());

    // The code passes the secret on to a new phone.
    let about = json!({ "version": listed.version(), "mark": keys::hex::encode(&listed.mark(listed.version()).unwrap()) }).to_string();
    let parcel = key.send_to_code("hana", &boxes[1], &about, b"secret").unwrap();
    let phone = ask(json!({ "op": "device" }));
    let back = ask(json!({ "op": "recover", "account": "hana", "list": list, "device": phone["secret"], "code": new["code"], "sealed": new["sealed"], "parcel": parcel }));
    let passed: Parcel = serde_json::from_value(back["parcel"].clone()).unwrap();
    let phone = Key::from_bytes(&decode(phone["secret"].as_str().unwrap()).unwrap()).unwrap();
    let list: DeviceList = serde_json::from_str(back["list"].as_str().unwrap()).unwrap();
    passed.verify("hana", &list).unwrap();
    assert_eq!(&phone.receive("hana", &passed).unwrap()[..], b"secret");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&passed.about).unwrap()["by_code"], true, "it says which way it came");
}

/// What was left for the code counts only if it comes from a device that nobody has taken off.
#[test]
fn the_code_takes_nothing_from_a_device_that_was_thrown_out() {
    use keys::hex;
    use serde_json::{Value, json};
    let ask = |v: Value| -> Value { serde_json::from_str(&keys::ffi::call(&v.to_string())).unwrap() };
    let device = || { let d = ask(json!({ "op": "device" })); (d["secret"].clone(), d["public"].clone()) };
    let ((phone, _), (pad, pad_public), (new, _)) = (device(), device(), device());
    let made = ask(json!({ "op": "person", "account": "a", "device": phone }));
    let grown = ask(json!({ "op": "change", "account": "a", "list": made["mine"]["list"], "device": phone, "add": [pad_public] }));
    let code_box: CodeBox = serde_json::from_str(made["recovery"]["box"].as_str().unwrap()).unwrap();
    let key = Key::from_bytes(&hex::decode(pad.as_str().unwrap()).unwrap()).unwrap();
    let parcel = |list: &DeviceList| {
        let about = json!({ "log": "x", "version": 2, "mark": hex::encode(&list.mark(2).unwrap()) }).to_string();
        serde_json::to_value(key.send_to_code("a", &code_box, &about, &[1; 32]).unwrap()).unwrap()
    };
    let back = |list: &Value| ask(json!({ "op": "recover", "account": "a", "list": list, "device": new, "code": made["recovery"]["code"], "sealed": made["recovery"]["sealed"], "parcel": parcel(&serde_json::from_str(list.as_str().unwrap()).unwrap()) }));
    assert!(!back(&grown["list"])["parcel"].is_null());
    let left = ask(json!({ "op": "change", "account": "a", "list": grown["list"], "device": pad, "remove": [pad_public] }));
    assert!(!back(&left["list"])["parcel"].is_null(), "it logged out by itself");
    let thrown = ask(json!({ "op": "change", "account": "a", "list": grown["list"], "device": phone, "remove": [pad_public] }));
    let done = back(&thrown["list"]);
    assert!(done["parcel"].is_null() && done["error"].is_null(), "{done}");
    // The same for a device that is on the list already.
    let p = parcel(&serde_json::from_str(grown["list"].as_str().unwrap()).unwrap());
    let pass = |list: &Value| ask(json!({ "op": "pass_on", "account": "a", "list": list, "device": phone, "code": made["recovery"]["code"], "parcel": p }));
    assert!(!pass(&grown["list"])["parcel"].is_null());
    assert_eq!(pass(&thrown["list"])["error"], "nothing_left", "the code itself is right");
    // The server says how many codes there were. It cannot make the next number small or negative.
    let last = ask(json!({ "op": "new_code", "account": "a", "list": grown["list"], "code": made["recovery"]["code"], "sealed": made["recovery"]["sealed"], "device": phone, "n": i64::MAX }));
    assert_eq!(last["error"], "crypto");
}
