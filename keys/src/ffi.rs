//! One function for the app: a request in JSON goes in, an answer in JSON comes out.

use crate::{Bot, Code, CodeBox, DeviceList, Error, Key, Owner, Parcel, Pin, Result, check, fingerprint, hex, open, seal};
use serde::Deserialize;
use serde_json::{Value, json};
use std::ffi::{CStr, CString, c_char};
use zeroize::Zeroizing;

#[derive(Deserialize)]
#[serde(transparent)]
struct Hex(#[serde(with = "hex")] Vec<u8>);

/// My own list, as the server gave it, and what this device remembers of it.
#[derive(Deserialize)]
struct Mine {
    account: String,
    pin: Option<Pin>,
    list: String,
}

impl Mine {
    fn list(&self) -> Result<DeviceList> {
        let list = serde_json::from_str(&self.list)?;
        check(&self.account, self.pin.as_ref(), &list)?;
        Ok(list)
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Ask {
    /// A new device's key.
    Device,
    /// A new person whose first device this is.
    Person { account: String, device: Hex },
    SignIn { device: Hex, ticket: String },
    Check(Mine),
    /// Signs for another device, or takes devices off the list.
    Change { #[serde(flatten)] mine: Mine, device: Hex, #[serde(default)] add: Vec<Hex>, #[serde(default)] remove: Vec<Hex> },
    /// What finds the account by its code.
    Finder { code: String },
    /// Puts this device on the list with the recovery code, taking others off. `parcel` is what was
    /// sent to the code, passed on to this device.
    Recover { #[serde(flatten)] mine: Mine, device: Hex, code: String, sealed: Hex, #[serde(default)] remove: Vec<Hex>, parcel: Option<Parcel> },
    /// The same for a device that is on the list already, but was never handed the key of the history.
    PassOn { #[serde(flatten)] mine: Mine, device: Hex, code: String, parcel: Parcel },
    /// Seals the person's key with a new code. The old one then opens nothing on the server.
    /// `n` is the number of the box so far.
    NewCode { #[serde(flatten)] mine: Mine, code: String, sealed: Hex, device: Hex, n: i64 },
    /// A box for a code that was made before there were any.
    Box { #[serde(flatten)] mine: Mine, code: String, sealed: Hex, device: Hex },
    /// Signs for signing in with another number from now on.
    SwapLogin { #[serde(flatten)] mine: Mine, code: String, sealed: Hex, ticket: String },
    /// Makes the person `account` with this key the owner of the bot that shows this code.
    Bot { code: String, account: String, person: Hex },
    /// Whether this code opens my package.
    TryCode { #[serde(flatten)] mine: Mine, code: String, sealed: Hex },
}

fn known(account: &str, list: &DeviceList) -> Result<Value> {
    let pin = check(account, None, list)?;
    Ok(json!({
        "list": serde_json::to_string(list)?,
        "pin": pin,
        "fingerprint": hex::encode(&fingerprint(account, &list.person)?),
        "active": list.active().map(hex::encode).collect::<Vec<_>>(),
        "removed": list.entries.iter().filter(|e| e.removed).map(|e| hex::encode(&e.device)).collect::<Vec<_>>(),
    }))
}

fn sealed(account: &str, person: &Key, device: &Key, n: i64) -> Result<Value> {
    let code = Code::generate()?;
    let place = CodeBox::new(account, n, &code, device, person)?;
    Ok(json!({ "code": code.show()?, "sealed": hex::encode(&seal(&code, account, person)?), "box": serde_json::to_string(&place)? }))
}

fn change(mut list: DeviceList, key: &Key, add: &[Hex], remove: &[Hex]) -> Result<DeviceList> {
    for d in add.iter().filter(|d| !list.is_active(&d.0)).map(|d| &d.0).collect::<Vec<_>>() {
        list = list.with(&key.pair, d, false)?;
    }
    for d in remove {
        // Already gone, perhaps because another device was quicker.
        if list.is_active(&d.0) {
            list = list.with(&key.pair, &d.0, true)?;
        }
    }
    list.verify()?;
    Ok(list)
}

/// Seals for this device what was left for the code, if it comes from a device that counts.
fn pass_on(account: &str, list: &DeviceList, device: &Key, code: &Code, p: &Parcel) -> Result<Parcel> {
    let secret = code.receive(account, p).map_err(|_| Error::WrongCode)?;
    let mut about: Value = serde_json::from_str(&p.about)?;
    let version = about["version"].as_u64().ok_or(Error::NothingLeft)?;
    if p.is_signed(account).is_err() || !list.vouches(&p.by, version) || list.mark(version).is_ok_and(|m| about["mark"] != hex::encode(&m)) || list.version() < version {
        return Err(Error::NothingLeft);
    }
    // What is read with it is not as good as what another device vouches for.
    about["by_code"] = true.into();
    device.send(account, &device.mailbox(account)?, &about.to_string(), &secret)
}

fn answer(ask: Ask) -> Result<Value> {
    match ask {
        Ask::Device => {
            let key = Key::generate()?;
            Ok(json!({ "secret": hex::encode(&key.to_bytes()), "public": hex::encode(key.public()) }))
        }
        Ask::Person { account, device } => {
            let (person, device) = (Key::generate()?, Key::from_bytes(&device.0)?);
            let list = DeviceList::new(&account, person.public()).with(&person.pair, device.public(), false)?;
            Ok(json!({ "mine": known(&account, &list)?, "recovery": sealed(&account, &person, &device, 1)? }))
        }
        Ask::SignIn { device, ticket } => {
            let device = Key::from_bytes(&device.0)?;
            Ok(json!({ "public": hex::encode(device.public()), "signature": hex::encode(&device.sign_in(&ticket)?) }))
        }
        Ask::Check(mine) => known(&mine.account, &mine.list()?),
        Ask::Change { mine, device, add, remove } => {
            let (list, key) = (mine.list()?, Key::from_bytes(&device.0)?);
            if !list.is_active(key.public()) {
                return Err(Error::NotListed);
            }
            known(&mine.account, &change(list, &key, &add, &remove)?)
        }
        Ask::Finder { code } => Ok(json!({ "finder": Code::read(&code)?.finder()? })),
        Ask::Recover { mine, device, code, sealed, remove, parcel } => {
            let (list, device, code) = (mine.list()?, Key::from_bytes(&device.0)?, Code::read(&code)?);
            let person = open(&code, &mine.account, &list.person, &sealed.0)?;
            // It may be for an older code or not be there yet. Then the conversations come from another device.
            let passed = parcel.and_then(|p| pass_on(&mine.account, &list, &device, &code, &p).ok());
            let list = change(list, &person, &[Hex(device.public().into())], &remove)?;
            let mut done = known(&mine.account, &list)?;
            done["parcel"] = json!(passed);
            Ok(done)
        }
        Ask::PassOn { mine, device, code, parcel } => {
            let (list, device) = (mine.list()?, Key::from_bytes(&device.0)?);
            Ok(json!({ "parcel": pass_on(&mine.account, &list, &device, &Code::read(&code)?, &parcel)? }))
        }
        Ask::Box { mine, code, sealed, device } => {
            let (list, code) = (mine.list()?, Code::read(&code)?);
            let person = open(&code, &mine.account, &list.person, &sealed.0)?;
            Ok(json!({ "box": serde_json::to_string(&CodeBox::new(&mine.account, 1, &code, &Key::from_bytes(&device.0)?, &person)?)? }))
        }
        Ask::NewCode { mine, code, sealed: old, device, n } => {
            let person = open(&Code::read(&code)?, &mine.account, &mine.list()?.person, &old.0)?;
            let mut new = sealed(&mine.account, &person, &Key::from_bytes(&device.0)?, n.checked_add(1).ok_or(Error::Crypto)?)?;
            let signature = person.sign_swap(&mine.account, &hex::encode(&old.0), new["sealed"].as_str().unwrap_or_default())?;
            new["signature"] = hex::encode(&signature).into();
            new["old"] = hex::encode(&old.0).into();
            Ok(new)
        }
        Ask::SwapLogin { mine, code, sealed, ticket } => {
            let person = open(&Code::read(&code)?, &mine.account, &mine.list()?.person, &sealed.0)?;
            Ok(json!({ "signature": hex::encode(&person.sign_login(&mine.account, &ticket)?) }))
        }
        Ask::Bot { code, account, person } => {
            let bot = Bot::read(&code)?;
            let greeting = bot.greet(&Owner { account, person: person.0 })?;
            Ok(json!({ "account": bot.list.account, "mine": known(&bot.list.account, &bot.list)?, "greeting": hex::encode(&greeting) }))
        }
        Ask::TryCode { mine, code, sealed } => {
            let code = Code::read(&code)?;
            open(&code, &mine.account, &mine.list()?.person, &sealed.0)?;
            Ok(json!({ "code": code.show()? }))
        }
    }
}

/// The word the app acts on. The text is only for the log.
fn word(e: &Error) -> &'static str {
    match e {
        Error::Changed(_) => "changed",
        Error::Old(_) => "old",
        Error::Split(_) => "split",
        Error::BadCode => "bad_code",
        Error::WrongCode => "wrong_code",
        Error::NothingLeft => "nothing_left",
        Error::NotListed => "not_listed",
        Error::BadList | Error::WrongPerson | Error::Json(_) => "bad_list",
        Error::Crypto => "crypto",
    }
}

pub fn call(request: &str) -> String {
    match serde_json::from_str(request).map_err(Error::from).and_then(answer) {
        Ok(v) => v,
        Err(e) => json!({ "error": word(&e), "text": e.to_string() }),
    }
    .to_string()
}

/// # Safety
/// `request` must be a valid C string. The answer must be given to `keys_free` once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn keys_call(request: *const c_char) -> *mut c_char {
    let request = unsafe { CStr::from_ptr(request) }.to_str().unwrap_or_default();
    CString::new(call(request)).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// Wipes the answer, which may hold secrets, and gives its memory back.
/// # Safety
/// `p` must come from `keys_call` and not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn keys_free(p: *mut c_char) {
    if !p.is_null() {
        drop(Zeroizing::new(unsafe { CString::from_raw(p) }.into_bytes()));
    }
}
