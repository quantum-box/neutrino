use keys::{ffi::call, *};
use serde_json::{Value, json};

fn ask(v: Value) -> Value {
    serde_json::from_str(&call(&v.to_string())).unwrap()
}
fn device() -> (Value, Value) {
    let d = ask(json!({ "op": "device" }));
    (d["secret"].clone(), d["public"].clone())
}
/// A person with one device: (secret, public, mine, recovery).
fn person(account: &str) -> (Value, Value, Value, Value) {
    let (s, p) = device();
    let a = ask(json!({ "op": "person", "account": account, "device": s }));
    (s, p, a["mine"].clone(), a["recovery"].clone())
}

#[test]
fn a_code_survives_handwriting_but_not_a_wrong_letter() {
    for _ in 0..200 {
        let text = Code::generate().unwrap().show().unwrap();
        assert_eq!(text.len(), 34);
        let sloppy = text.to_lowercase().replace('-', " ").replace('0', "o").replace('1', "l");
        assert_eq!(Code::read(&sloppy).unwrap().show().unwrap(), text);
        assert!(matches!(Code::read(&text[1..]), Err(Error::BadCode)));
    }
    let text = Code::generate().unwrap().show().unwrap();
    let missed = (0..28)
        .flat_map(|i| "0123456789ABCDEFGHJKMNPQRSTVWXYZ".chars().map(move |c| (i, c)))
        .filter(|(i, c)| {
            let mut letters: Vec<char> = text.chars().filter(|c| *c != '-').collect();
            let was = std::mem::replace(&mut letters[*i], *c);
            was != *c && Code::read(&letters.iter().collect::<String>()).is_ok()
        })
        .count();
    assert!(missed <= 4, "{missed} of 868 single slips went unnoticed");
}

#[test]
fn the_package_opens_only_with_its_code_for_its_account() {
    let (person, code) = (Key::generate().unwrap(), Code::generate().unwrap());
    let sealed = seal(&code, "a", &person).unwrap();
    assert_eq!(*open(&code, "a", person.public(), &sealed).unwrap().to_bytes(), *person.to_bytes());
    assert!(matches!(open(&Code::generate().unwrap(), "a", person.public(), &sealed), Err(Error::WrongCode)));
    assert!(matches!(open(&code, "b", person.public(), &sealed), Err(Error::WrongCode)));
    let other = Key::generate().unwrap();
    assert!(matches!(open(&code, "a", other.public(), &sealed), Err(Error::WrongPerson)));
    for i in 0..sealed.len() {
        let mut bad = sealed.clone();
        bad[i] ^= 1;
        assert!(open(&code, "a", person.public(), &bad).is_err());
    }
    assert!(open(&code, "a", person.public(), &[]).is_err());
}

#[test]
fn old_split_swapped_and_forged_lists_are_refused() {
    let (s, _, first, _) = person("a");
    let (_, b) = device();
    let grow = |add: &Value| ask(json!({ "op": "change", "account": "a", "pin": first["pin"], "list": first["list"], "device": s, "add": [add] }));
    let (two, other) = (grow(&b), grow(&device().1));
    let see = |pin: &Value, list: &Value| ask(json!({ "op": "check", "account": "a", "pin": pin, "list": list }))["error"].clone();
    assert_eq!(see(&first["pin"], &two["list"]), Value::Null);
    assert_eq!(see(&two["pin"], &first["list"]), "old");
    assert_eq!(see(&two["pin"], &other["list"]), "split");
    assert_eq!(see(&two["pin"], &person("a").2["list"]), "changed");
    assert_eq!(see(&Value::Null, &person("b").2["list"]), "bad_list");
    let mut forged: Value = serde_json::from_str(two["list"].as_str().unwrap()).unwrap();
    forged["entries"][1]["removed"] = json!(true);
    assert_eq!(see(&Value::Null, &json!(forged.to_string())), "bad_list");
}

#[test]
fn only_a_listed_device_signs_for_others_and_a_removed_one_stays_out() {
    let (s, p, first, _) = person("a");
    let (s2, p2) = device();
    let with = |key: &Value, from: &Value, add: Value, remove: Value| {
        ask(json!({ "op": "change", "account": "a", "pin": from["pin"], "list": from["list"], "device": key, "add": add, "remove": remove }))
    };
    assert_eq!(with(&s2, &first, json!([p2]), json!([]))["error"], "not_listed");
    let two = with(&s, &first, json!([p2]), json!([]));
    assert_eq!(two["active"], json!([p, p2]));
    let gone = with(&s2, &two, json!([]), json!([p]));
    assert_eq!((&gone["active"], &gone["removed"]), (&json!([p2]), &json!([p])));
    assert_eq!(with(&s, &gone, json!([p]), json!([]))["error"], "not_listed");
    assert_eq!(with(&s2, &gone, json!([p]), json!([]))["error"], "bad_list");
}

#[test]
fn the_code_brings_a_new_phone_in_and_puts_the_lost_one_out() {
    let (_, lost, first, recovery) = person("a");
    let (s, p) = device();
    let recover = |code: &Value| {
        ask(json!({ "op": "recover", "account": "a", "list": first["list"], "device": s, "code": code, "sealed": recovery["sealed"], "remove": [lost] }))
    };
    assert_eq!(recover(&json!(Code::generate().unwrap().show().unwrap()))["error"], "wrong_code");
    assert_eq!(recover(&json!("0000"))["error"], "bad_code");
    let back = recover(&recovery["code"]);
    assert_eq!((&back["active"], &back["pin"]["person"]), (&json!([p]), &first["pin"]["person"]));
    // Friends who knew the first list accept the new one without a warning.
    assert!(ask(json!({ "op": "check", "account": "a", "pin": first["pin"], "list": back["list"] }))["error"].is_null());

    let mine = |op: &str, code: &Value, sealed: &Value| ask(json!({ "op": op, "account": "a", "list": back["list"], "code": code, "sealed": sealed, "device": s, "n": 1 }));
    let new = mine("new_code", &recovery["code"], &recovery["sealed"]);
    assert_eq!(mine("try_code", &new["code"], &new["sealed"])["code"], new["code"]);
    assert_eq!(mine("try_code", &recovery["code"], &new["sealed"])["error"], "wrong_code");
}

#[test]
fn signing_in_proves_the_device_and_only_for_one_ticket() {
    let key = Key::generate().unwrap();
    let signature = key.sign_in("t1").unwrap();
    assert!(verify_sign_in(key.public(), "t1", &signature).is_ok());
    assert!(verify_sign_in(key.public(), "t2", &signature).is_err());
    assert!(verify_sign_in(Key::generate().unwrap().public(), "t1", &signature).is_err());
}
