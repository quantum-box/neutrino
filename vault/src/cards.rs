//! Polls and plans. Nothing about them is stored as a result: every device works it out from what
//! people sent, in the order that all devices share, so all of them arrive at the same.
//!
//! - Only whoever made a card can turn it into a plan, change it or cancel it.
//! - The last vote of a person counts, whichever of their devices it came from.
//! - Whoever comes later is told about cards by the person who let them in. That is shown as
//!   what it is, hearsay, and never replaces what this device has seen without a break.

use crate::Result;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const POLL: &str = "poll";
pub const PLAN: &str = "plan";
pub const VOTE: &str = "vote";
/// Turns a poll into a plan, or changes a plan.
pub const SET: &str = "plan_set";
pub const CANCEL: &str = "card_cancel";
/// Tells newcomers about a card from before they came.
pub const AGAIN: &str = "card_again";

/// The last moment of the year 9999. Dates beyond it cannot be shown everywhere.
const END_OF_TIME: i64 = 253_402_300_799_000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub text: String,
    /// In the order of their accounts, so that it looks the same everywhere.
    pub voters: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Card {
    /// The id of the message that made it.
    pub id: String,
    /// Whoever made it.
    pub by: String,
    pub title: String,
    #[serde(default)]
    pub options: Vec<Choice>,
    /// When it takes place, in milliseconds. Until then it is a poll.
    pub at: Option<i64>,
    #[serde(default)]
    pub cancelled: bool,
    /// Known only from this person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub told_by: Option<String>,
    /// Something was said that this device cannot know, so it may have changed or been cancelled.
    #[serde(default)]
    pub unsure: bool,
    /// Its place in the chat.
    #[serde(default)]
    pub seq: i64,
}

#[derive(Deserialize)]
struct Poll {
    title: String,
    options: Vec<String>,
}

#[derive(Deserialize)]
struct Plan {
    title: String,
    at: i64,
}

#[derive(Deserialize)]
struct Vote {
    card: String,
    choice: Option<usize>,
}

#[derive(Deserialize)]
struct Change {
    card: String,
    title: String,
    at: i64,
}

#[derive(Deserialize)]
struct Cancel {
    card: String,
}

#[derive(Serialize, Deserialize)]
struct Told {
    card: Card,
    /// Everything up to this place in the chat is in there.
    upto: i64,
    /// Where the change is that brought them in.
    #[serde(default)]
    came: i64,
}

/// For whom and about which card this is.
pub fn told(text: &str) -> Option<(i64, String)> {
    serde_json::from_str::<Told>(text).ok().map(|t| (t.came, t.card.id))
}

fn title(t: &str) -> bool {
    !t.trim().is_empty() && t.chars().count() <= 500
}

/// Whether others can make sense of it. Measured here, so that nothing goes out in vain.
pub fn is_valid(kind: &str, text: &str) -> bool {
    match kind {
        POLL => serde_json::from_str::<Poll>(text).is_ok_and(|p| title(&p.title) && options(&p.options)),
        PLAN => serde_json::from_str::<Plan>(text).is_ok_and(|p| title(&p.title) && date(p.at)),
        SET => serde_json::from_str::<Change>(text).is_ok_and(|c| title(&c.title) && date(c.at)),
        _ => true,
    }
}

pub(crate) fn date(at: i64) -> bool {
    (0..=END_OF_TIME).contains(&at)
}

fn options(o: &[String]) -> bool {
    (2..=10).contains(&o.len()) && o.iter().all(|o| !o.trim().is_empty() && o.chars().count() <= 200)
}

impl Card {
    pub fn is_open(&self, now: i64) -> bool {
        !self.cancelled && self.at.is_none_or(|at| at >= now)
    }

    fn vote(&mut self, who: &str, choice: Option<usize>) {
        if self.at.is_some() || self.cancelled || choice.is_some_and(|c| c >= self.options.len()) {
            return;
        }
        for o in &mut self.options {
            o.voters.retain(|v| v != who);
        }
        if let Some(c) = choice {
            let voters = &mut self.options[c].voters;
            voters.push(who.into());
            voters.sort();
        }
    }

    /// Somebody's description of a card has to make sense like any other.
    fn makes_sense(&self) -> bool {
        let texts: Vec<String> = self.options.iter().map(|o| o.text.clone()).collect();
        let mut voters: Vec<&String> = self.options.iter().flat_map(|o| &o.voters).collect();
        let all = voters.len();
        voters.sort();
        voters.dedup();
        title(&self.title) && voters.len() == all && self.at.is_none_or(date) && if self.at.is_some() { texts.is_empty() || options(&texts) } else { options(&texts) }
    }
}

/// All cards of a room by the place where they are shown, as of now. Whatever makes no sense is
/// left out, and every device leaves out the same.
pub fn all(db: &Connection, room: &str) -> Result<BTreeMap<i64, Card>> {
    let mut q = db.prepare_cached(
        "SELECT seq, id, sender, kind, text FROM opened WHERE room = ?1 AND (kind IN ('added', 'gap', 'poll', 'plan', 'vote', 'plan_set', 'card_cancel', 'card_again')
         OR kind = 'people' AND EXISTS(SELECT 1 FROM json_each(text, '$.out') o JOIN me ON o.value = me.account)) ORDER BY seq",
    )?;
    type Row = (i64, String, String, String, String);
    let rows = q.query_map(params![room], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<rusqlite::Result<Vec<Row>>>()?;
    let mut cards: HashMap<String, Card> = HashMap::new();
    // Who let this person in, and which cards may have changed while they were away.
    let mut host = None;
    let mut stale: HashSet<String> = HashSet::new();
    // Those among them that nobody who knows has told about since. A cancellation is final, so
    // it still counts for these after their maker has changed them.
    let mut untold: HashSet<String> = HashSet::new();
    // Where I came in last, and where the last thing is that I could not read.
    let (mut entered, mut blind) = (0, 0);
    for (seq, id, sender, kind, text) in &rows {
        let new = |title: String, options: Vec<String>, at| Card {
            id: id.clone(), by: sender.clone(), title, options: options.into_iter().map(|text| Choice { text, voters: vec![] }).collect(),
            at, cancelled: false, told_by: None, unsure: false, seq: *seq,
        };
        match kind.as_str() {
            "added" => {
                (host, entered) = (Some(sender), *seq);
                stale.extend(cards.keys().cloned());
                untold.extend(cards.keys().cloned());
            }
            // Something could not be read, or I was taken out.
            "gap" | "people" => {
                blind = *seq;
                stale.extend(cards.keys().cloned());
                untold.extend(cards.keys().cloned());
            }
            POLL => {
                if let Ok(p) = serde_json::from_str::<Poll>(text)
                    && title(&p.title) && options(&p.options)
                {
                    cards.insert(id.clone(), new(p.title, p.options, None));
                }
            }
            PLAN => {
                if let Ok(p) = serde_json::from_str::<Plan>(text)
                    && title(&p.title) && date(p.at)
                {
                    cards.insert(id.clone(), new(p.title, vec![], Some(p.at)));
                }
            }
            AGAIN => {
                let Ok(told) = serde_json::from_str::<Told>(text) else { continue };
                let (known, mut card) = (cards.get(&told.card.id), told.card);
                // One from before I came leaves out what happened until then, and I cannot add it.
                if host != Some(sender) || told.upto < entered || (known.is_some() && !stale.contains(&card.id) && !(card.cancelled && untold.contains(&card.id))) {
                    continue;
                }
                if card.cancelled {
                    // Newcomers need not hear of it at all.
                    if let Some(known) = cards.get_mut(&card.id) {
                        (known.cancelled, known.told_by) = (true, Some(sender.clone()));
                        stale.remove(&card.id);
                    }
                    continue;
                }
                if !card.makes_sense() {
                    continue;
                }
                // Whose it is stays as this device saw it, and so does its place.
                card.unsure = false;
                (card.by, card.seq) = known.map_or((card.by, *seq), |k| (k.by.clone(), k.seq));
                card.told_by = Some(sender.clone());
                // Votes and changes that crossed with it.
                for (_, _, sender, kind, text) in rows.iter().filter(|r| r.0 > told.upto && r.0 < *seq) {
                    apply(&mut card, sender, kind, text);
                }
                if told.upto < blind {
                    // It says nothing about what I could not read.
                    stale.insert(card.id.clone());
                    untold.insert(card.id.clone());
                } else {
                    stale.remove(&card.id);
                    untold.remove(&card.id);
                }
                cards.insert(card.id.clone(), card);
            }
            _ => {
                if let Ok(about) = serde_json::from_str::<Cancel>(text)
                    && let Some(card) = cards.get_mut(&about.card)
                {
                    apply(card, sender, kind, text);
                    if kind != VOTE && *sender == card.by {
                        stale.remove(&about.card);
                    }
                }
            }
        }
    }
    Ok(cards.into_values().map(|c| (c.seq, Card { unsure: !c.cancelled && stale.contains(&c.id), ..c })).collect())
}

/// Whether what a change is about is known to be cancelled.
pub fn is_cancelled(db: &Connection, room: &str, change: &str) -> Result<bool> {
    let Ok(c) = serde_json::from_str::<Cancel>(change) else { return Ok(false) };
    Ok(all(db, room)?.into_values().any(|k| k.id == c.card && k.cancelled))
}

fn apply(card: &mut Card, sender: &str, kind: &str, text: &str) {
    match kind {
        VOTE => {
            if let Ok(v) = serde_json::from_str::<Vote>(text)
                && v.card == card.id
            {
                card.vote(sender, v.choice);
            }
        }
        SET => {
            if let Ok(c) = serde_json::from_str::<Change>(text)
                && c.card == card.id && sender == card.by && !card.cancelled && title(&c.title) && date(c.at)
            {
                (card.title, card.at) = (c.title, Some(c.at));
            }
        }
        CANCEL => {
            if let Ok(c) = serde_json::from_str::<Cancel>(text)
                && c.card == card.id && sender == card.by
            {
                card.cancelled = true;
            }
        }
        _ => {}
    }
}

/// What the people this person let in last still need to hear.
/// Someone who was here before also needs to hear what was cancelled meanwhile, but newcomers must
/// not learn from it, so only the id of that goes out.
pub fn to_tell(db: &Connection, room: &str, me: &str, now: i64) -> Result<Vec<String>> {
    let (came, upto): (Option<i64>, i64) = db.query_row(
        "SELECT MAX(seq) FILTER (WHERE kind = 'people' AND sender = ?2 AND text NOT LIKE '{\"in\":[]%'), coalesce(MAX(seq), 0) FROM opened WHERE room = ?1",
        params![room, me], |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let Some(came) = came else { return Ok(vec![]) };
    let mut said = db.prepare_cached("SELECT text FROM opened WHERE room = ?1 AND kind = 'card_again' AND sender = ?2 AND seq > ?3")?;
    let said = said.query_map(params![room, me, came], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let said: HashSet<_> = said.iter().filter_map(|t| told(t)).collect();
    let mut tell = vec![];
    let worth = |c: &Card| c.seq < came && !c.unsure && (c.cancelled || c.is_open(now));
    for mut card in all(db, room)?.into_values().rev().filter(worth).take(50) {
        if said.contains(&(came, card.id.clone())) {
            continue;
        }
        (card.told_by, card.seq) = (None, 0);
        if card.cancelled {
            card = Card { title: String::new(), options: vec![], at: None, by: String::new(), ..card };
        }
        tell.push(serde_json::to_string(&Told { card, upto, came })?);
    }
    tell.reverse();
    Ok(tell)
}
