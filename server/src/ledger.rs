//! Keeps the public record of everybody's keys, and proves to devices what it says.
//! What it consists of and how devices check it is in `keys::ledger`.

use std::collections::{BTreeMap, HashMap};

use axum::{extract::State as Ctx, http::StatusCode, Json};
use keys::{
    ledger::{consistency, down, inclusion, pair, place, place_of_name, state, total, up, Answer, Digest, Head, Leaf, Node, Question, Shown, Stand, Walk},
    DeviceList, Key,
};
use crate::db::{self, Conn, Db};

use crate::{
    accounts::{read_list, Me},
    api::{bad, Api, ApiError},
    envelopes::has_to_do_with,
    clock, now_ms,
    State,
};

/// The newest state is never older than this, so that a device can tell when it is shown an old one.
const BEAT: i64 = 3_600_000;
const MOST_PEOPLE: usize = 200;
const MOST_HEARD: usize = 50;
/// Proofs cost far more to make than to ask for.
const ASKS_PER_MINUTE: u32 = 120;
pub const ASKS_AT_ONCE: usize = 2;
/// One for each device of a person, more or less.
const WAITING_PER_PERSON: u32 = 4;
const LONGEST_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// A place in the queue, given back also when the asking device hangs up.
struct Place(State, String);

impl Place {
    fn take(state: &State, who: &str) -> Option<Self> {
        let mut all = state.ledger_waiting.lock().unwrap();
        let count = all.entry(who.into()).or_default();
        (*count < WAITING_PER_PERSON).then(|| {
            *count += 1;
            Self(state.clone(), who.into())
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut all = self.0.ledger_waiting.lock().unwrap();
        if let Some(count) = all.get_mut(&self.1) {
            *count -= 1;
            if *count == 0 {
                all.remove(&self.1);
            }
        }
    }
}

fn broken() -> db::Error {
    db::Error::Unexpected("the ledger is damaged")
}

fn digest(bytes: Vec<u8>) -> db::Result<Digest> {
    bytes.try_into().map(Digest).map_err(|_| broken())
}

/// Makes the server's key, and enters whatever is missing from the record: from before there was
/// one, or because an older version of this server wrote to the same database.
pub async fn fill(db: &Db) -> db::Result<()> {
    let mut tx = db.write().await?;
    let secret = Key::generate().map_err(|_| broken())?.to_bytes().to_vec();
    db::query("INSERT OR IGNORE INTO ledger_key (one, secret) VALUES (1, ?)").bind(secret).execute(&mut *tx).await?;
    let lists: Vec<(String, String)> = db::query_as("SELECT user_id, list FROM lists ORDER BY user_id").fetch_all(&mut *tx).await?;
    for (user, text) in lists {
        enter(&mut tx, &read_list(&text, &user).map_err(|_| broken())?).await?;
    }
    tx.commit().await
}

async fn newest(tx: &mut Conn) -> db::Result<Option<(u64, Digest, i64)>> {
    let row: Option<(i64, Vec<u8>, i64)> = db::query_as("SELECT n, map, at FROM ledger_states ORDER BY n DESC LIMIT 1").fetch_optional(tx).await?;
    row.map(|(n, map, at)| Ok((n as u64, digest(map)?, at))).transpose()
}

/// `nodes`: those that were loaded before. Most ways begin alike.
async fn walk(tx: &mut Conn, nodes: &mut HashMap<Digest, Node>, map: Digest, place: &Digest) -> db::Result<Walk> {
    let mut walk = Walk::default();
    let mut at = (map != Digest::default()).then_some(map);
    while let Some(d) = at {
        let node = match nodes.get(&d) {
            Some(node) => node.clone(),
            None => {
                let (a, version, b): (Vec<u8>, Option<i64>, Vec<u8>) =
                    db::query_as("SELECT a, version, b FROM ledger_nodes WHERE digest = ?").bind(d.0.to_vec()).fetch_optional(&mut *tx).await?.ok_or_else(broken)?;
                let (a, b) = (digest(a)?, digest(b)?);
                let node = version.map_or(Node::Fork(a, b), |v| Node::Leaf(Leaf { place: a, version: v as u64, mark: b }));
                nodes.insert(d, node.clone());
                node
            }
        };
        at = walk.next(place, node);
    }
    Ok(walk)
}

/// Part of the transaction that stores the list, which must be from `State::write`: nobody may ever
/// be shown a list that is not in the record. The account must be there too, because its ID goes in
/// together with the list. All of that is one change, or none if it is in there already.
pub async fn enter(tx: &mut Conn, list: &DeviceList) -> db::Result<()> {
    let before = newest(tx).await?.map_or(Digest::default(), |s| s.1);
    let mut map = put(tx, before, Leaf::of(list).map_err(|_| broken())?).await?;
    // Nobody can look for a bot, or for an account that has ended.
    let name: Option<String> =
        db::query_scalar("SELECT handle FROM users WHERE id = ? AND kind = 'human' AND handle NOT LIKE '~%'").bind(&list.account).fetch_optional(&mut *tx).await?;
    if let Some(name) = name {
        db::query("INSERT OR IGNORE INTO ledger_ids (name, user_id) VALUES (?, ?)").bind(&name).bind(&list.account).execute(&mut *tx).await?;
        let had = walk(tx, &mut HashMap::new(), map, &place_of_name(&name)).await?;
        let version = had.found(&place_of_name(&name)).map_or(0, |l| l.version);
        if had.found(&place_of_name(&name)) != Some(&Leaf::of_name(&name, &list.account, version)) {
            map = put(tx, map, Leaf::of_name(&name, &list.account, version + 1)).await?;
        }
    }
    if map == before { Ok(()) } else { append(tx, map).await }
}

/// Returns the new top.
async fn put(tx: &mut Conn, map: Digest, leaf: Leaf) -> db::Result<Digest> {
    let new = walk(tx, &mut HashMap::new(), map, &leaf.place).await?.put(leaf);
    let top = new.last().ok_or_else(broken)?.digest();
    for node in new {
        let (a, version, b) = match &node {
            Node::Fork(l, r) => (l.0, None, r.0),
            Node::Leaf(l) => (l.place.0, Some(l.version as i64), l.mark.0),
        };
        db::query("INSERT OR IGNORE INTO ledger_nodes (digest, a, version, b) VALUES (?, ?, ?, ?)")
            .bind(node.digest().0.to_vec())
            .bind(a.to_vec())
            .bind(version)
            .bind(b.to_vec())
            .execute(&mut *tx)
            .await?;
    }
    Ok(top)
}

async fn append(tx: &mut Conn, map: Digest) -> db::Result<()> {
    // The time is what the clock says, even if that was set back: one wrong moment must not stay.
    let last = newest(tx).await?.map_or(0, |s| s.0);
    let (n, at) = (last + 1, now_ms());
    db::query("INSERT INTO ledger_states (n, map, at) VALUES (?, ?, ?)").bind(n as i64).bind(map.0.to_vec()).bind(at).execute(&mut *tx).await?;
    let (mut height, mut i, mut now) = (0i64, last, state(n, &map, at));
    loop {
        db::query("INSERT INTO ledger_parts (height, i, digest) VALUES (?, ?, ?)").bind(height).bind(i as i64).bind(now.0.to_vec()).execute(&mut *tx).await?;
        if i % 2 == 0 {
            return Ok(());
        }
        let left: Vec<u8> = db::query_scalar("SELECT digest FROM ledger_parts WHERE height = ? AND i = ?").bind(height).bind(i as i64 - 1).fetch_one(&mut *tx).await?;
        now = pair(&digest(left)?, &now);
        (height, i) = (height + 1, i / 2);
    }
}

/// Says again how things stand if nothing has changed for a while.
pub async fn beat(db: &Db, wait: i64) -> db::Result<()> {
    let due = |s: Option<(u64, Digest, i64)>| s.filter(|s| now_ms() - s.2 >= wait || s.2 > now_ms());
    if due(newest(&mut *db.acquire().await?).await?).is_none() {
        return Ok(());
    }
    // Looks again when it is its turn, because someone else may be doing the same.
    let mut tx = db.write().await?;
    if let Some((_, map, _)) = due(newest(&mut tx).await?) {
        append(&mut tx, map).await?;
    }
    tx.commit().await
}

/// Runs something that puts parts of the log together. Which ones it needs depends only on numbers,
/// so it runs once to find out and once more with them.
async fn with_parts<T>(tx: &mut Conn, known: &mut HashMap<(u32, u64), Digest>, f: impl Fn(&mut dyn FnMut(u32, u64) -> Digest) -> T) -> db::Result<T> {
    let mut needed = vec![];
    f(&mut |height, i| {
        needed.push((height, i));
        Digest::default()
    });
    for (height, i) in needed {
        if !known.contains_key(&(height, i)) {
            let part: Vec<u8> = db::query_scalar("SELECT digest FROM ledger_parts WHERE height = ? AND i = ?").bind(height).bind(i as i64).fetch_one(&mut *tx).await?;
            known.insert((height, i), digest(part)?);
        }
    }
    Ok(f(&mut |height, i| known[&(height, i)]))
}

async fn stand(tx: &mut Conn, parts: &mut HashMap<(u32, u64), Digest>, stands: &mut BTreeMap<u64, Stand>, s: u64, n: u64) -> db::Result<()> {
    if !stands.contains_key(&s) {
        let (map, at): (Vec<u8>, i64) = db::query_as("SELECT map, at FROM ledger_states WHERE n = ?").bind(s as i64).fetch_one(&mut *tx).await?;
        let way = with_parts(tx, parts, |p| inclusion(s, n, p)).await?;
        stands.insert(s, Stand { map: digest(map)?, at, way });
    }
    Ok(())
}

/// Proves how the record stands and what it says about the asking person and others. Whoever they
/// have nothing to do with is left out of the answer.
pub async fn ask(Ctx(state): Ctx<State>, me: Me, Json(q): Json<Question>) -> Api<Answer> {
    if q.people.len() > MOST_PEOPLE || q.names.len() > MOST_PEOPLE || q.heard.len() > MOST_HEARD {
        return Err(bad("一度に確かめられる数を超えています"));
    }
    {
        let minute = now_ms() / 60_000;
        let mut asks = state.ledger_asks.lock().unwrap();
        asks.retain(|_, (at, _)| *at == minute);
        let (_, count) = asks.entry(me.0.id.clone()).or_insert((minute, 0));
        *count += 1;
        if *count > ASKS_PER_MINUTE {
            return Err(ApiError(StatusCode::TOO_MANY_REQUESTS, "確認が多すぎます。1分ほど待ってからお試しください"));
        }
    }
    let busy = |status| ApiError(status, "確認が混み合っています。少し待ってからお試しください");
    let _place = Place::take(&state, &me.0.id).ok_or_else(|| busy(StatusCode::TOO_MANY_REQUESTS))?;
    let turn = clock::within(LONGEST_WAIT, state.ledger_turn.acquire()).await;
    let _turn = turn.ok_or_else(|| busy(StatusCode::SERVICE_UNAVAILABLE))?.expect("never closed");
    beat(&state.db, BEAT).await?;
    // Everything from one moment.
    let mut tx = state.db.acquire().await?;
    let (n, ..) = newest(&mut tx).await?.ok_or_else(broken)?;
    let mut parts = HashMap::new();
    let mut ways = BTreeMap::new();
    // One that is missing from the answer was never a state here.
    for m in q.heard.iter().chain([&q.from]).filter(|m| (1..=n).contains(*m)) {
        ways.insert(*m, with_parts(&mut tx, &mut parts, |p| consistency(*m, n, p)).await?);
    }
    let mut stands: BTreeMap<u64, Stand> = BTreeMap::new();
    // The newest one says when it was made, whatever was asked.
    stand(&mut tx, &mut parts, &mut stands, n, n).await?;
    let mut nodes = HashMap::new();
    let mut people = BTreeMap::new();
    let asked = q.people.iter().map(|(p, from)| (p.clone(), up(*from, n))).chain(q.own.then(|| (me.0.id.clone(), down(n))));
    for (who, states) in asked {
        if !has_to_do_with(&mut tx, &me.0.id, &who).await? {
            continue;
        }
        let text: Option<String> = db::query_scalar("SELECT list FROM lists WHERE user_id = ?").bind(&who).fetch_optional(&mut *tx).await?;
        let Some(text) = text else { continue };
        let mut walks = BTreeMap::new();
        for s in states {
            stand(&mut tx, &mut parts, &mut stands, s, n).await?;
            walks.insert(s, walk(&mut tx, &mut nodes, stands[&s].map, &place(&who)).await?);
        }
        people.insert(who, Shown { list: serde_json::from_str(&text).map_err(|_| ApiError::from(broken()))?, walks });
    }
    let mut names = BTreeMap::new();
    let asked = q.names.iter().map(|(name, from)| (name.clone(), up(*from, n))).chain(q.own_name.iter().map(|name| (name.clone(), down(n))));
    for (name, states) in asked {
        // Also those who had it before: whoever knew them may see that it has moved on.
        let owners: Vec<String> = db::query_scalar("SELECT user_id FROM ledger_ids WHERE name = ?").bind(&name).fetch_all(&mut *tx).await?;
        let mut known = false;
        for owner in owners {
            known = known || has_to_do_with(&mut tx, &me.0.id, &owner).await?;
        }
        if !known {
            continue;
        }
        let mut walks = BTreeMap::new();
        for s in states {
            stand(&mut tx, &mut parts, &mut stands, s, n).await?;
            walks.insert(s, walk(&mut tx, &mut nodes, stands[&s].map, &place_of_name(&name)).await?);
        }
        names.insert(name, walks);
    }
    let secret: Vec<u8> = db::query_scalar("SELECT secret FROM ledger_key").fetch_one(&mut *tx).await?;
    let log = with_parts(&mut tx, &mut parts, |p| total(0, n, p)).await?;
    let head = Key::from_bytes(&secret).and_then(|k| Head::sign(n, log, &k)).map_err(|_| ApiError::from(broken()))?;
    Ok(Json(Answer { head, ways, stands, people, names }))
}
