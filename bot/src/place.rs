//! The bot's folder: its keys, what it knows of its owner, and its encrypted file of messages.

use crate::Stop;
use e2ee::device::new_id;
use keys::{Bot, DeviceList, Key, Owner, hex};
use serde::{Deserialize, Serialize};
use std::{fs::{self, File, OpenOptions}, io::Write, os::unix::fs::{DirBuilderExt, OpenOptionsExt}, path::{Path, PathBuf}};
use vault::{Error, Found, Vault};

#[derive(Serialize, Deserialize)]
pub struct Kept {
    /// The key of its only device.
    device: String,
    pub list: DeviceList,
    /// Until it has an owner.
    pub code: Option<String>,
    pub owner: Option<Owner>,
    vault_key: String,
    /// The marks that the file may have. An older copy of it has another one.
    stamps: Vec<String>,
    file: String,
    /// The file has been used, so an empty one means that the old one is gone.
    begun: bool,
}

pub struct Place {
    folder: PathBuf,
    pub kept: Kept,
    /// Held as long as the program runs, so that no second one uses the same keys.
    _lock: File,
}

fn random() -> Result<String, Stop> {
    let mut b = [0; 32];
    getrandom::fill(&mut b).map_err(|_| Stop::new("乱数を作れませんでした"))?;
    Ok(hex::encode(&b))
}

impl Place {
    pub fn open(folder: &Path) -> Result<Self, Stop> {
        let cannot = |e: std::io::Error| Stop::new(format!("{} を使えません: {e}", folder.display()));
        fs::DirBuilder::new().recursive(true).mode(0o700).create(folder).map_err(cannot)?;
        let lock = OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(folder.join("lock")).map_err(cannot)?;
        if lock.try_lock().is_err() {
            return Err(Stop::new("このボットは、すでに動いています"));
        }
        let kept = match fs::read(folder.join("key.json")) {
            Ok(text) => serde_json::from_slice(&text).map_err(|_| Stop::new("key.json が壊れています。アプリでこのボットを削除し、フォルダーを空にしてから、もう一度始めてください"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let failed = |_| Stop::new("鍵を作れませんでした");
                let (bot, device) = Bot::generate().map_err(failed)?;
                Kept { device: hex::encode(&device.to_bytes()), code: Some(bot.show().map_err(failed)?.to_string()), list: bot.list, owner: None, vault_key: random()?, stamps: vec![], file: "messages.db".into(), begun: false }
            }
            Err(e) => return Err(cannot(e)),
        };
        let place = Self { folder: folder.into(), kept, _lock: lock };
        place.save()?;
        Ok(place)
    }

    pub fn device(&self) -> Result<Key, Stop> {
        hex::decode(&self.kept.device).and_then(|b| Key::from_bytes(&b).ok()).ok_or(Stop::new("key.json が壊れています"))
    }

    pub fn file(&self) -> PathBuf {
        self.folder.join(&self.kept.file)
    }

    pub fn vault_key(&self) -> Result<[u8; 32], Stop> {
        hex::decode(&self.kept.vault_key).and_then(|k| k.try_into().ok()).ok_or(Stop::new("key.json が壊れています"))
    }

    /// Whole or not at all, also if the power fails.
    pub fn save(&self) -> Result<(), Stop> {
        let write = || -> std::io::Result<()> {
            let new = self.folder.join("key.new");
            let mut f = OpenOptions::new().create(true).truncate(true).write(true).mode(0o600).open(&new)?;
            f.write_all(&serde_json::to_vec_pretty(&self.kept)?)?;
            f.sync_all()?;
            fs::rename(&new, self.folder.join("key.json"))?;
            File::open(&self.folder)?.sync_all()
        };
        write().map_err(|e| Stop::new(format!("鍵を保存できませんでした: {e}")))
    }

    /// Opens the file of messages. Its home is how far the program has been told, or no number if
    /// that is not known any more, because the file was lost, damaged or replaced by an old copy.
    pub fn vault(&mut self) -> Result<Vault, Stop> {
        let key = self.vault_key()?;
        for _ in 0..2 {
            // Both marks are kept while the file changes from one to the other.
            let known = self.kept.stamps.clone();
            let next = if known.len() > 1 { known[known.len() - 1].clone() } else { new_id() };
            self.kept.stamps.retain(|s| *s != next);
            self.kept.stamps.push(next.clone());
            self.save()?;
            match Vault::open(&self.file(), &key, &known, &next) {
                Ok((vault, found)) => {
                    self.kept.stamps = vec![next];
                    if self.kept.begun && found != Found::Same || vault.home()?.is_none() {
                        vault.keep_home(if self.kept.begun { "lost" } else { "0" })?;
                    }
                    self.kept.begun = true;
                    self.save()?;
                    return Ok(vault);
                }
                Err(Error::Unreadable) => self.leave_file(),
                Err(e) => return Err(e.into()),
            }
        }
        Err(Stop::new("メッセージのファイルを作れませんでした"))
    }

    fn leave_file(&mut self) {
        eprintln!("メッセージのファイルが壊れていたため、新しく作ります: {}", self.kept.file);
        self.kept.file = format!("messages-{}.db", new_id());
    }

    /// Damage that only showed later. The next start begins a new file, or else every start would
    /// end in the same way.
    pub fn replace_if_damaged(&mut self) -> Result<bool, Stop> {
        let is_damaged = Vault::is_damaged(&self.file(), &self.vault_key()?);
        if is_damaged {
            self.leave_file();
            self.save()?;
        }
        Ok(is_damaged)
    }
}
