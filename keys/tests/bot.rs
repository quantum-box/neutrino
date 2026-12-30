use keys::{Bot, DeviceList, Error, Key, Owner, bot_account, check, ffi::call, hex, is_bot};
use serde_json::{Value, json};

fn owner() -> Owner {
    Owner { account: "me".into(), person: Key::generate().unwrap().public().into() }
}

#[test]
fn a_code_gives_back_the_same_bot_and_no_letter_can_change() {
    let (bot, device) = Bot::generate().unwrap();
    let code = bot.show().unwrap();
    let read = Bot::read(&format!(" {}\n{} ", &code[..100], &code[100..])).unwrap();
    assert_eq!(read.list, bot.list);
    assert!(bot.list.is_active(device.public()) && bot.list.entries.len() == 1);
    // All but the last 64 letters are signed. Those are the secret, and a wrong one opens nothing.
    let from = "MUSUBI-BOT:".len();
    for i in from..code.len() {
        let mut bad = code.as_bytes().to_vec();
        bad[i] = if bad[i] == b'0' { b'1' } else { b'0' };
        let bad = String::from_utf8(bad).unwrap();
        let read = Bot::read(&bad);
        if i < code.len() - 64 {
            assert!(matches!(read, Err(Error::BadCode)), "letter {i}");
        } else {
            assert!(bot.meet(&read.unwrap().greet(&owner()).unwrap()).is_err());
        }
    }
    assert!(Bot::read(&code[1..]).is_err() && Bot::read(&code[..code.len() - 2]).is_err());
}

#[test]
fn its_number_belongs_to_one_key() {
    let (bot, device) = Bot::generate().unwrap();
    let id = &bot.list.account;
    let pin = check(id, None, &bot.list).unwrap();
    assert!(is_bot(id) && bot_account(&bot.list.person).unwrap() == *id);
    assert!(!is_bot("11111111-1111-4111-8111-111111111111") && !is_bot("me"));
    // Whoever makes a list for it with another key gets nowhere, whether or not the bot is known.
    let other = Key::generate().unwrap();
    let forged = DeviceList::new(id, other.public()).with(&other.pair, device.public(), false).unwrap();
    assert!(matches!(check(id, None, &forged), Err(Error::BadList)));
    assert!(matches!(check(id, Some(&pin), &forged), Err(Error::BadList)));
    assert!(matches!(forged.verify(), Err(Error::BadList)));
}

#[test]
fn only_whoever_read_the_code_can_become_the_owner() {
    let ((bot, _), (other, _), me) = (Bot::generate().unwrap(), Bot::generate().unwrap(), owner());
    let greeting = Bot::read(&bot.show().unwrap()).unwrap().greet(&me).unwrap();
    assert_eq!(bot.meet(&greeting).unwrap(), me);
    assert!(other.meet(&greeting).is_err());
    for i in 0..greeting.len() {
        let mut bad = greeting.clone();
        bad[i] ^= 1;
        assert!(bot.meet(&bad).is_err());
    }
}

#[test]
fn the_app_gets_what_it_needs_from_the_code() {
    let ((bot, device), me) = (Bot::generate().unwrap(), owner());
    let ask = |code: &str| -> Value { serde_json::from_str(&call(&json!({ "op": "bot", "code": code, "account": me.account, "person": hex::encode(&me.person) }).to_string())).unwrap() };
    let got = ask(&bot.show().unwrap());
    assert_eq!(got["account"], bot.list.account);
    assert_eq!(got["mine"]["active"], json!([hex::encode(device.public())]));
    assert_eq!(bot.meet(&hex::decode(got["greeting"].as_str().unwrap()).unwrap()).unwrap(), me);
    assert_eq!(ask("musubi-bot:00")["error"], "bad_code");
}
