//! The room where a person's devices keep what they asked the AI, what it said, and the tasks that
//! came of it. Nobody else is ever in there. As with cards, no result is stored: every device works
//! out the same from what was said, in the order that all of them share.

use crate::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// What the AI said to one request.
pub const ANSWER: &str = "answer";
/// The person ticks a task off, or takes that back. Taking a proposal is the same as taking back.
pub const DONE: &str = "task_done";
/// Said in a chat with others: its last messages were shown to the AI.
pub const SHOWN: &str = "shown";

const LONGEST: usize = 5000;

#[derive(Deserialize)]
struct Answer {
    /// The id of the request.
    to: String,
    text: String,
    #[serde(default)]
    draft: Option<String>,
    #[serde(default)]
    tasks: Vec<New>,
    /// Tasks that are finished, by id.
    #[serde(default)]
    done: Vec<String>,
    /// It needs to see a chat first. The person picks one, and a second answer follows.
    #[serde(default)]
    wants_chat: bool,
    #[serde(default)]
    used: Option<Used>,
    /// It was not shown a chat, but its own words about one, from right before.
    #[serde(default)]
    heard: bool,
}

#[derive(Deserialize)]
struct New {
    title: String,
    due_at: Option<i64>,
}

/// The chat it was shown.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Used {
    pub room: String,
    pub count: i64,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub due_at: Option<i64>,
}

/// What has become of a task by now.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// It came of a chat that others wrote in, so it counts only once the person takes it.
    Proposed,
    Open,
    Done,
}

/// A task as one answer shows it.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Made {
    #[serde(flatten)]
    pub task: Task,
    pub state: State,
}

/// An answer as it is shown.
#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Said {
    pub to: String,
    pub text: String,
    pub draft: Option<String>,
    pub tasks: Vec<Made>,
    /// What it ticked off.
    pub done: Vec<Made>,
    pub wants_chat: bool,
    pub used: Option<Used>,
    pub heard: bool,
}

#[derive(Default)]
pub struct Desk {
    /// By their place in the room. An answer that is not in here came second and does not count.
    pub answers: BTreeMap<i64, Said>,
    /// What is still to be done, the next one first.
    pub tasks: Vec<Task>,
}

#[derive(Deserialize)]
struct Tick {
    task: String,
    done: bool,
}

#[derive(Deserialize)]
struct Shown {
    count: i64,
}

fn text(t: &str, most: usize) -> bool {
    !t.trim().is_empty() && t.chars().count() <= most
}

impl Answer {
    fn makes_sense(&self) -> bool {
        text(&self.text, LONGEST) && self.draft.as_ref().is_none_or(|d| text(d, LONGEST)) && self.tasks.len() <= 10
            && self.tasks.iter().all(|t| text(&t.title, 200) && t.due_at.is_none_or(crate::cards::date))
    }
}

pub fn is_valid(kind: &str, said: &str) -> bool {
    match kind {
        ANSWER => serde_json::from_str::<Answer>(said).is_ok_and(|a| a.makes_sense()),
        DONE => serde_json::from_str::<Tick>(said).is_ok(),
        SHOWN => serde_json::from_str::<Shown>(said).is_ok_and(|s| s.count > 0),
        _ => true,
    }
}

/// Only what this person's own devices said counts, in whatever room it is.
pub fn read(db: &Connection, room: &str) -> Result<Desk> {
    let me: Option<String> = db.query_row("SELECT account FROM me", [], |r| r.get(0)).optional()?;
    let mut query = db.prepare_cached("SELECT seq, id, kind, text FROM opened WHERE room = ? AND sender = ? AND kind IN ('answer', 'task_done') ORDER BY seq")?;
    let rows = query.query_map(params![room, me], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)))?;
    let mut answers = BTreeMap::new();
    let (mut all, mut done): (Vec<Task>, HashSet<String>) = Default::default();
    // Nobody has decided about these yet.
    let mut proposed: HashSet<String> = HashSet::new();
    // Two devices may have asked about the same request. The first answer is the one.
    let (mut asked, mut settled): (HashSet<String>, HashSet<String>) = Default::default();
    for row in rows {
        let (seq, id, kind, said) = row?;
        if kind == DONE {
            if let Ok(t) = serde_json::from_str::<Tick>(&said) {
                proposed.remove(&t.task);
                if t.done { done.insert(t.task) } else { done.remove(&t.task) };
            }
            continue;
        }
        let Some(a) = serde_json::from_str::<Answer>(&said).ok().filter(Answer::makes_sense) else { continue };
        if settled.contains(&a.to) || (a.wants_chat && asked.contains(&a.to)) {
            continue;
        }
        if a.wants_chat { asked.insert(a.to.clone()) } else { settled.insert(a.to.clone()) };
        // The state is only known at the end.
        let made = |task: Task| Made { task, state: State::Open };
        // Others had a say in this, so it changes nothing by itself.
        let outside = a.used.is_some() || a.heard;
        let ticked: Vec<Made> = all.iter().filter(|t| !outside && a.done.contains(&t.id) && !done.contains(&t.id) && !proposed.contains(&t.id)).cloned().map(made).collect();
        done.extend(ticked.iter().map(|m| m.task.id.clone()));
        let tasks: Vec<Task> = a.tasks.into_iter().enumerate().map(|(n, t)| Task { id: format!("{id}:{n}"), title: t.title, due_at: t.due_at }).collect();
        if outside {
            proposed.extend(tasks.iter().map(|t| t.id.clone()));
        }
        all.extend(tasks.iter().cloned());
        answers.insert(seq, Said { to: a.to, text: a.text, draft: a.draft, tasks: tasks.into_iter().map(made).collect(), done: ticked, wants_chat: a.wants_chat, used: a.used, heard: a.heard });
    }
    for said in answers.values_mut() {
        for m in said.tasks.iter_mut().chain(&mut said.done) {
            m.state = if proposed.contains(&m.task.id) { State::Proposed } else if done.contains(&m.task.id) { State::Done } else { State::Open };
        }
    }
    all.retain(|t| !done.contains(&t.id) && !proposed.contains(&t.id));
    all.sort_by_key(|t| t.due_at.unwrap_or(i64::MAX));
    Ok(Desk { answers, tasks: all })
}
