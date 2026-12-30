//! The public record of everybody's keys, so that a server cannot show a false one unnoticed.
//!
//! One tree holds the newest device list of every account. Each change makes a new state of that
//! tree, and all states stand in one log that can only grow. A device never sees the whole log. It
//! asks for proofs about its own person and its friends, at places that depend only on numbers:
//! `up` for friends, `down` for oneself. Those two always meet in one place, so whatever a friend
//! was shown at any time, its owner also sees, however briefly it was there.
//!
//! The same tree says which account each ID (`@hana`) belongs to. Otherwise a server could answer a
//! search with an account of its own making, whose key would be in perfect order.

use crate::{DeviceList, Key, sha256, verify};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Default)]
pub struct Digest(pub [u8; 32]);

impl Serialize for Digest {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&crate::hex::encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for Digest {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let bytes = crate::hex::decode(&String::deserialize(d)?).and_then(|b| b.try_into().ok());
        bytes.map(Self).ok_or_else(|| de::Error::custom("not a digest"))
    }
}

/// Nothing is there. No hash comes out as this.
const EMPTY: Digest = Digest([0; 32]);

/// The first byte says what it is, so that nothing can be passed off as something else.
fn hash(kind: u8, parts: &[&[u8]]) -> Digest {
    let mut bytes = vec![kind];
    parts.iter().for_each(|p| bytes.extend_from_slice(p));
    Digest(sha256(&bytes).expect("SHA-256 works").try_into().expect("32 bytes"))
}

// ---- the tree of accounts ----

/// Where an account stands in the tree. Its bits lead there from the top.
pub fn place(account: &str) -> Digest {
    hash(0, &[account.as_bytes()])
}

/// Where an ID stands.
pub fn place_of_name(name: &str) -> Digest {
    hash(5, &[name.as_bytes()])
}

fn bit(place: &Digest, n: usize) -> bool {
    place.0[n / 8] >> (7 - n % 8) & 1 == 1
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Leaf {
    pub place: Digest,
    pub version: u64,
    pub mark: Digest,
}

impl Leaf {
    pub fn of(list: &DeviceList) -> crate::Result<Self> {
        Ok(Self { place: place(&list.account), version: list.version(), mark: Digest(list.mark(list.version())?) })
    }

    /// An ID, and whose it is. `version` grows whenever it goes to another account.
    pub fn of_name(name: &str, account: &str, version: u64) -> Self {
        Self { place: place_of_name(name), version, mark: hash(6, &[account.as_bytes()]) }
    }

    pub fn digest(&self) -> Digest {
        hash(1, &[&self.place.0, &self.version.to_be_bytes(), &self.mark.0])
    }
}

/// What the tree is made of, stored by its digest and never changed.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Node {
    Leaf(Leaf),
    Fork(Digest, Digest),
}

impl Node {
    pub fn digest(&self) -> Digest {
        match self {
            Self::Leaf(l) => l.digest(),
            Self::Fork(l, r) => hash(2, &[&l.0, &r.0]),
        }
    }
}

/// The way from the top to where an account stands or would stand: what branches off, and what is
/// at the end. Every account has exactly one, so it also proves that an account is not there.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug, Default)]
pub struct Walk {
    pub beside: Vec<Digest>,
    pub end: Option<Leaf>,
}

impl Walk {
    /// Goes down from `top`. `load` finds a stored node.
    pub fn next(&mut self, place: &Digest, node: Node) -> Option<Digest> {
        match node {
            Node::Leaf(l) => {
                self.end = Some(l);
                None
            }
            Node::Fork(l, r) => {
                let (on, beside) = if bit(place, self.beside.len()) { (r, l) } else { (l, r) };
                self.beside.push(beside);
                (on != EMPTY).then_some(on)
            }
        }
    }

    /// All forks on the way, from the bottom up.
    fn forks(&self, place: &Digest, end: Digest) -> Vec<Node> {
        let mut now = end;
        let ways = self.beside.iter().enumerate().rev().map(|(n, b)| {
            let fork = if bit(place, n) { Node::Fork(*b, now) } else { Node::Fork(now, *b) };
            now = fork.digest();
            fork
        });
        ways.collect()
    }

    pub fn top(&self, place: &Digest) -> Option<Digest> {
        if self.beside.len() > 256 {
            return None;
        }
        let end = self.end.as_ref().map_or(EMPTY, Leaf::digest);
        Some(self.forks(place, end).last().map_or(end, Node::digest))
    }

    pub fn found(&self, place: &Digest) -> Option<&Leaf> {
        self.end.as_ref().filter(|l| l.place == *place)
    }

    /// Puts a leaf where this leads. Returns the new nodes. The last one is the new top.
    pub fn put(mut self, leaf: Leaf) -> Vec<Node> {
        if let Some(other) = self.end.take().filter(|o| o.place != leaf.place) {
            // Both go down together for as long as they are alike.
            while bit(&other.place, self.beside.len()) == bit(&leaf.place, self.beside.len()) {
                self.beside.push(EMPTY);
            }
            self.beside.push(other.digest());
        }
        let mut new = vec![Node::Leaf(leaf.clone())];
        new.extend(self.forks(&leaf.place, leaf.digest()));
        new
    }
}

// ---- the log of all states, as in RFC 9162 ----

/// One state: the top of the tree after the change with this number, and when that was.
pub fn state(n: u64, map: &Digest, at: i64) -> Digest {
    hash(3, &[&n.to_be_bytes(), &map.0, &at.to_be_bytes()])
}

pub fn pair(left: &Digest, right: &Digest) -> Digest {
    hash(4, &[&left.0, &right.0])
}

/// The largest power of two below `n`.
fn half(n: u64) -> u64 {
    1 << (63 - (n - 1).leading_zeros())
}

/// Finds a complete part of the log: its height, and which one of that height.
pub type Part<'a> = &'a mut dyn FnMut(u32, u64) -> Digest;

/// The digest of `size` states from `from` on, counted from 0.
pub fn total(from: u64, size: u64, part: Part) -> Digest {
    if size.is_power_of_two() {
        return part(size.trailing_zeros(), from / size);
    }
    let k = half(size);
    pair(&total(from, k, part), &total(from + k, size - k, part))
}

/// Shows that state `n`, counted from 1, is in the log of `size`.
pub fn inclusion(n: u64, size: u64, part: Part) -> Vec<Digest> {
    let (mut from, mut size, mut way) = (0, size, vec![]);
    while size > 1 {
        let k = half(size);
        if n - 1 < from + k {
            way.push(total(from + k, size - k, part));
            size = k;
        } else {
            way.push(total(from, k, part));
            (from, size) = (from + k, size - k);
        }
    }
    way.reverse();
    way
}

fn included(n: u64, size: u64, state: Digest, way: &[Digest]) -> Option<Digest> {
    if size == 1 {
        return way.is_empty().then_some(state);
    }
    let (beside, way) = way.split_last()?;
    let k = half(size);
    if n <= k { Some(pair(&included(n, k, state, way)?, beside)) } else { Some(pair(beside, &included(n - k, size - k, state, way)?)) }
}

/// Shows that the log of `old` is how the log of `size` began.
pub fn consistency(old: u64, size: u64, part: Part) -> Vec<Digest> {
    fn go(from: u64, old: u64, size: u64, known: bool, part: Part) -> Vec<Digest> {
        if old == size {
            return if known { vec![] } else { vec![total(from, size, part)] };
        }
        let k = half(size);
        if old <= k {
            let mut way = go(from, old, k, known, part);
            way.push(total(from + k, size - k, part));
            way
        } else {
            let mut way = go(from + k, old - k, size - k, false, part);
            way.push(total(from, k, part));
            way
        }
    }
    go(0, old, size, true, part)
}

/// Both digests, as they follow from `way`. `known` is the older one.
fn grown(old: u64, size: u64, known: Option<Digest>, way: &[Digest]) -> Option<(Digest, Digest)> {
    if old == size {
        return match (known, way) {
            (Some(d), []) | (None, &[d]) => Some((d, d)),
            _ => None,
        };
    }
    let (beside, way) = way.split_last()?;
    let k = half(size);
    if old <= k {
        let (o, n) = grown(old, k, known, way)?;
        Some((o, pair(&n, beside)))
    } else {
        let (o, n) = grown(old - k, size - k, None, way)?;
        Some((pair(beside, &o), pair(beside, &n)))
    }
}

/// The state of the whole log, signed by the server. Two that do not fit together prove that it
/// tells people different things.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Head {
    pub n: u64,
    pub log: Digest,
    #[serde(with = "crate::hex")]
    pub key: Vec<u8>,
    #[serde(with = "crate::hex")]
    pub signature: Vec<u8>,
}

impl Head {
    fn bytes(n: u64, log: &Digest) -> Vec<u8> {
        serde_json::to_vec(&("ledger-head-v1", n, log)).expect("plain data")
    }

    pub fn sign(n: u64, log: Digest, key: &Key) -> crate::Result<Self> {
        use openmls_traits::signatures::Signer;
        let signature = key.pair.sign(&Self::bytes(n, &log)).map_err(|_| crate::Error::Crypto)?;
        Ok(Self { n, log, key: key.public().into(), signature })
    }

    pub fn is_signed(&self) -> bool {
        (1..1 << 48).contains(&self.n) && verify(&self.key, &Self::bytes(self.n, &self.log), &self.signature).is_ok()
    }

    /// Whether `newer` goes on from this one, which `way` has to show.
    pub fn leads_to(&self, newer: &Self, way: &[Digest]) -> bool {
        self.key == newer.key && self.n <= newer.n && grown(self.n, newer.n, Some(self.log), way) == Some((self.log, newer.log))
    }
}

// ---- who looks where ----

/// Where to look for a friend who was last looked up in state `from`, now that there are `n`.
/// 0 for somebody new.
pub fn up(from: u64, n: u64) -> Vec<u64> {
    let mut all = vec![];
    let mut at = from;
    while at > 0 && at <= n {
        all.push(at);
        at += at & at.wrapping_neg();
    }
    if all.last() != Some(&n) {
        all.push(n);
    }
    all
}

/// Where to look for oneself.
pub fn down(n: u64) -> Vec<u64> {
    let mut all = vec![];
    let mut at = n;
    while at > 0 {
        all.push(at);
        at &= at - 1;
    }
    all.reverse();
    all
}

// ---- question and answer ----

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Question {
    /// The newest state this device knows, or 0.
    pub from: u64,
    /// States that others have told it of.
    pub heard: Vec<u64>,
    /// Whether to look for its own person.
    pub own: bool,
    /// Friends, and in which state each was last looked up.
    pub people: BTreeMap<String, u64>,
    /// The same for the IDs by which they are known.
    #[serde(default)]
    pub names: BTreeMap<String, u64>,
    /// This person's own ID, to be looked for like their own list.
    #[serde(default)]
    pub own_name: Option<String>,
}

/// A state, and that it is in the log.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Stand {
    pub map: Digest,
    pub at: i64,
    pub way: Vec<Digest>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Shown {
    pub list: DeviceList,
    pub walks: BTreeMap<u64, Walk>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Answer {
    pub head: Head,
    /// Between `head` and each state that was asked about, `from` included.
    pub ways: BTreeMap<u64, Vec<Digest>>,
    pub stands: BTreeMap<u64, Stand>,
    pub people: BTreeMap<String, Shown>,
    #[serde(default)]
    pub names: BTreeMap<String, BTreeMap<u64, Walk>>,
}

#[derive(PartialEq, Eq, Debug, Clone, Copy)]
pub enum Fault {
    /// Nothing is proven either way. An honest server that is in trouble can cause this.
    Unproven,
    /// The record itself shows something else than it should.
    False,
    /// An ID belongs to somebody else by now, in good order. Whether that was right, only its owner can tell.
    Moved,
}

impl Answer {
    /// When the newest state was made.
    pub fn at(&self) -> Option<i64> {
        self.map(self.head.n).map(|s| s.at)
    }

    fn map(&self, n: u64) -> Option<&Stand> {
        let stand = self.stands.get(&n)?;
        (n > 0 && n <= self.head.n && included(n, self.head.n, state(n, &stand.map, stand.at), &stand.way) == Some(self.head.log)).then_some(stand)
    }

    /// What the record says about an account in each of these states. Proven, or nothing.
    fn look(&self, account: &str, states: &[u64]) -> Result<Vec<Option<&Leaf>>, Fault> {
        self.walked(place(account), &self.people.get(account).ok_or(Fault::Unproven)?.walks, states)
    }

    fn walked<'a>(&self, place: Digest, walks: &'a BTreeMap<u64, Walk>, states: &[u64]) -> Result<Vec<Option<&'a Leaf>>, Fault> {
        let one = |n: &u64| {
            let (walk, stand) = (walks.get(n)?, self.map(*n)?);
            (walk.top(&place) == Some(stand.map)).then(|| walk.found(&place))
        };
        states.iter().map(|n| one(n).ok_or(Fault::Unproven)).collect()
    }

    /// Whether `list` was there in all these states: longer each time, and never another one.
    fn grows(list: &DeviceList, least: u64, found: &[Option<&Leaf>]) -> bool {
        let mut least = least;
        found.iter().all(|leaf| match leaf {
            None => least == 0,
            Some(l) => {
                let fits = l.version >= least.max(1) && list.mark(l.version).is_ok_and(|m| m == l.mark.0);
                least = l.version;
                fits
            }
        })
    }

    /// `seen`: the version of the friend's list when it was last looked up, in state `from`.
    /// `list` must have been checked against what this device knows of them.
    pub fn check_friend(&self, list: &DeviceList, from: u64, seen: u64) -> Result<(), Fault> {
        let found = self.look(&list.account, &up(from, self.head.n))?;
        let newest = found.last().and_then(|l| l.map(|l| l.version));
        // The list came with the answer, so the record has to be as far as that.
        if Self::grows(list, seen.max(1), &found) && newest == Some(list.version()) { Ok(()) } else { Err(Fault::False) }
    }

    /// Whether the newest state has exactly this list. Together with another key from before, that
    /// proves that somebody's key was replaced, which never happens to an account.
    pub fn has_now(&self, list: &DeviceList) -> bool {
        let found = self.look(&list.account, &[self.head.n]);
        matches!((found.as_deref(), Leaf::of(list)), (Ok([Some(l)]), Ok(leaf)) if **l == leaf)
    }

    /// `mine`: a list of this person that this device vouches for. Everything that the record ever
    /// showed under this account has to be part of it. Returns the digests of whatever is not, or of
    /// nothing if the record is behind. An error means that nothing is proven either way.
    pub fn check_own(&self, mine: &DeviceList) -> Result<Vec<Digest>, Fault> {
        let found = self.look(&mine.account, &down(self.head.n))?;
        let fits = |l: &Leaf| l.version > 0 && mine.mark(l.version).is_ok_and(|m| m == l.mark.0);
        let mut odd: Vec<Digest> = found.iter().flatten().filter(|l| !fits(l)).map(|l| l.digest()).collect();
        let (newest, mut least) = (found.last().copied().flatten(), 0);
        let back = found.iter().any(|l| {
            let version = l.map_or(0, |l| l.version);
            version < std::mem::replace(&mut least, version)
        });
        if odd.is_empty() && (back || newest.is_none_or(|l| l.version != mine.version())) {
            odd.push(newest.map_or(EMPTY, Leaf::digest));
        }
        odd.dedup();
        Ok(odd)
    }

    /// Whose ID this is. `seen`: which version of it was last found to be this account's, in state
    /// `from`, or 0. Returns that version. An ID may move on, because people begin anew, but then its
    /// version grows: one that was only lent out and then put back is `False`.
    pub fn check_name(&self, name: &str, account: &str, from: u64, seen: u64) -> Result<u64, Fault> {
        let states = up(from, self.head.n);
        let found = self.walked(place_of_name(name), self.names.get(name).ok_or(Fault::Unproven)?, &states)?;
        let theirs = Leaf::of_name(name, account, seen);
        let mut before = (seen > 0).then_some(&theirs);
        for leaf in &found {
            if before.is_some_and(|b| leaf.is_none_or(|l| l.version < b.version || l.version == b.version && l != b)) {
                return Err(Fault::False);
            }
            before = *leaf;
        }
        let newest = before.ok_or(Fault::Unproven)?;
        if *newest != Leaf::of_name(name, account, newest.version) {
            return Err(Fault::Moved);
        }
        // It was theirs, and is theirs, so nobody can have had it in between.
        if seen > 0 && found.iter().any(|l| *l != Some(newest)) || seen > 0 && newest.version != seen {
            return Err(Fault::False);
        }
        Ok(newest.version)
    }

    /// The same for one's own ID. `since`: the version under which one has had it, or 0 if this device
    /// has not looked yet. Returns that version and the digests of whatever contradicts it.
    pub fn check_own_name(&self, name: &str, account: &str, since: u64) -> Result<(u64, Vec<Digest>), Fault> {
        let found = self.walked(place_of_name(name), self.names.get(name).ok_or(Fault::Unproven)?, &down(self.head.n))?;
        let is_mine = |l: &Leaf| *l == Leaf::of_name(name, account, l.version);
        let since = if since > 0 { since } else { found.iter().flatten().find(|l| is_mine(l)).map_or(0, |l| l.version) };
        // Whoever had it before me is none of my business.
        let mut odd: Vec<Digest> = found.iter().flatten().filter(|l| l.version >= since && !(is_mine(l) && l.version == since)).map(|l| l.digest()).collect();
        let newest = found.last().copied().flatten();
        if odd.is_empty() && !newest.is_some_and(is_mine) {
            odd.push(newest.map_or(EMPTY, Leaf::digest));
        }
        odd.dedup();
        Ok((since, odd))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// The server's side in memory.
    struct Book {
        key: Key,
        nodes: HashMap<Digest, Node>,
        states: Vec<(Digest, i64)>,
        lists: BTreeMap<String, DeviceList>,
    }

    impl Book {
        fn new() -> Self {
            Self { key: Key::generate().unwrap(), nodes: HashMap::new(), states: vec![], lists: BTreeMap::new() }
        }

        fn walk(&self, map: Digest, account: &str) -> Walk {
            self.walk_to(map, place(account))
        }

        fn walk_to(&self, map: Digest, place: Digest) -> Walk {
            let (mut walk, mut at) = (Walk::default(), (map != EMPTY).then_some(map));
            while let Some(d) = at {
                at = walk.next(&place, self.nodes[&d].clone());
            }
            walk
        }

        fn put_leaf(&mut self, leaf: Leaf) {
            let map = self.states.last().map_or(EMPTY, |s| s.0);
            let new = self.walk_to(map, leaf.place).put(leaf);
            self.states.push((new.last().unwrap().digest(), 0));
            self.nodes.extend(new.into_iter().map(|n| (n.digest(), n)));
        }

        fn put(&mut self, list: &DeviceList) {
            self.put_leaf(Leaf::of(list).unwrap());
            self.lists.insert(list.account.clone(), list.clone());
        }

        fn part(&self) -> impl FnMut(u32, u64) -> Digest + '_ {
            fn part(s: &[(Digest, i64)], level: u32, i: u64) -> Digest {
                match level {
                    0 => state(i + 1, &s[i as usize].0, s[i as usize].1),
                    l => pair(&part(s, l - 1, 2 * i), &part(s, l - 1, 2 * i + 1)),
                }
            }
            |level, i| part(&self.states, level, i)
        }

        fn answer(&self, me: &str, q: &Question, n: u64) -> Answer {
            let mut stands = BTreeMap::new();
            let mut people = BTreeMap::new();
            for (who, states) in q.people.iter().map(|(p, from)| (p.as_str(), up(*from, n))).chain(q.own.then(|| (me, down(n)))) {
                for s in &states {
                    stands.insert(*s, Stand { map: self.states[*s as usize - 1].0, at: 0, way: inclusion(*s, n, &mut self.part()) });
                }
                people.insert(who.into(), Shown { list: self.lists[who].clone(), walks: states.iter().map(|s| (*s, self.walk(self.states[*s as usize - 1].0, who))).collect() });
            }
            let ways = q.heard.iter().chain([&q.from]).filter(|m| **m > 0 && **m <= n).map(|m| (*m, consistency(*m, n, &mut self.part()))).collect();
            let mut names = BTreeMap::new();
            for (name, states) in q.names.iter().map(|(p, from)| (p.clone(), up(*from, n))).chain(q.own_name.iter().map(|m| (m.clone(), down(n)))) {
                for s in &states {
                    stands.insert(*s, Stand { map: self.states[*s as usize - 1].0, at: 0, way: inclusion(*s, n, &mut self.part()) });
                }
                let walks = states.iter().map(|s| (*s, self.walk_to(self.states[*s as usize - 1].0, place_of_name(&name)))).collect();
                names.insert(name, walks);
            }
            Answer { head: Head::sign(n, total(0, n, &mut self.part()), &self.key).unwrap(), ways, stands, people, names }
        }
    }

    fn list(account: &str) -> (Key, DeviceList) {
        let (person, device) = (Key::generate().unwrap(), Key::generate().unwrap());
        let list = DeviceList::new(account, person.public()).with(&person.pair, device.public(), false).unwrap();
        (person, list)
    }

    #[test]
    fn whatever_a_friend_saw_its_owner_sees_too() {
        for n in 1..=300u64 {
            let down = down(n);
            for i in 1..=n {
                let both = up(i, n).into_iter().filter(|p| down.contains(p) && *p != n).count() + 1;
                let mut at = i;
                let mut meet = 0;
                while at <= n {
                    meet += down.contains(&at) as u32;
                    at += at & at.wrapping_neg();
                }
                assert!(meet == 1 && both >= 1, "{i} {n}");
            }
        }
    }

    #[test]
    fn proofs_hold_for_every_size_and_break_with_any_change() {
        let mut book = Book::new();
        for i in 0..40 {
            book.put(&list(&format!("person {i}")).1);
        }
        for n in 1..=40u64 {
            let new = book.answer("", &Question::default(), n).head;
            assert!(new.is_signed());
            for m in 1..=n {
                let old = book.answer("", &Question::default(), m).head;
                let way = consistency(m, n, &mut book.part());
                assert!(old.leads_to(&new, &way), "{m} {n}");
                assert!(m == n || !new.leads_to(&old, &way));
                for i in 0..way.len() {
                    let mut bad = way.clone();
                    bad[i].0[0] ^= 1;
                    assert!(!old.leads_to(&new, &bad));
                    assert!(!old.leads_to(&new, &way[..i]));
                }
                let mut forged = old.clone();
                forged.log.0[5] ^= 1;
                assert!(!forged.is_signed() && !forged.leads_to(&new, &way));

                let s = state(m, &book.states[m as usize - 1].0, 0);
                let way = inclusion(m, n, &mut book.part());
                assert_eq!(included(m, n, s, &way), Some(new.log));
                assert!((1..=n).all(|o| o == m || included(o, n, s, &way) != Some(new.log)));
            }
        }
    }

    #[test]
    fn everybody_is_found_and_strangers_are_shown_to_be_missing() {
        let mut book = Book::new();
        let people: Vec<_> = (0..30).map(|i| list(&format!("person {i}")).1).collect();
        for (i, p) in people.iter().enumerate() {
            book.put(p);
            let map = book.states.last().unwrap().0;
            for (j, q) in people.iter().enumerate() {
                let walk = book.walk(map, &q.account);
                assert_eq!(walk.top(&place(&q.account)), Some(map));
                assert_eq!(walk.found(&place(&q.account)).is_some(), j <= i);
                let hidden = Walk { end: None, ..walk.clone() };
                assert!(walk.end.is_none() || hidden.top(&place(&q.account)) != Some(map));
            }
        }
    }

    #[test]
    fn a_false_key_is_noticed_however_briefly_it_was_there() {
        // Before and after it, others change their lists, so that it falls on every kind of number.
        for before in 0..9 {
            for after in 0..9 {
                let mut book = Book::new();
                let (person, one) = list("hana");
                book.put(&one);
                (0..before).for_each(|i| book.put(&list(&format!("before {i}")).1));
                let fake = list("hana").1;
                book.put(&fake);
                let i = book.states.len() as u64;
                let ask = |from| Question { people: [("hana".into(), from)].into(), own: true, ..Default::default() };
                // The friend has no way to know that this is not her.
                assert_eq!(book.answer("", &Question { own: false, ..ask(0) }, i).check_friend(&fake, 0, 0), Ok(()));
                // Right away it is as if nothing had been.
                book.put(&one);
                (0..after).for_each(|i| book.put(&list(&format!("after {i}")).1));
                let n = book.states.len() as u64;
                let mut answer = book.answer("hana", &ask(i), n);
                let owner = answer.check_own(&one);
                answer = book.answer("", &Question { own: false, ..ask(i) }, n);
                let friend = answer.check_friend(&fake, i, 1);
                assert!(owner.is_ok_and(|odd| !odd.is_empty()) || friend == Err(Fault::False));
                assert_eq!(friend, Err(Fault::False), "it is not there any more");
                // Nor does a newer list of hers explain it.
                let more = one.with(&person.pair, Key::generate().unwrap().public(), false).unwrap();
                book.put(&more);
                let seen = book.answer("hana", &ask(0), n + 1);
                assert!(seen.check_friend(&more, 0, 0) == Ok(()));
            }
        }
    }

    #[test]
    fn an_id_cannot_lead_to_somebody_else_unnoticed() {
        for before in 0..9 {
            for after in 0..9 {
                let mut book = Book::new();
                let others = |book: &mut Book, n: i32| (0..n).for_each(|_| book.put(&list("other").1));
                // Somebody had it before her.
                book.put_leaf(Leaf::of_name("hana", "old", 1));
                book.put_leaf(Leaf::of_name("hana", "x", 2));
                let ask = |from| Question { names: [("hana".into(), from)].into(), ..Default::default() };
                let own = Question { own_name: Some("hana".into()), ..Default::default() };
                let first = book.answer("", &own, 2);
                assert_eq!(first.check_own_name("hana", "x", 0), Ok((2, vec![])));
                assert_eq!(book.answer("", &ask(0), 2).check_name("hana", "x", 0, 0), Ok(2));
                assert_eq!(book.answer("", &ask(0), 2).check_name("hana", "false", 0, 0), Err(Fault::Moved));
                others(&mut book, before);
                book.put_leaf(Leaf::of_name("hana", "false", 3));
                let i = book.states.len() as u64;
                assert_eq!(book.answer("", &ask(0), i).check_name("hana", "false", 0, 0), Ok(3));
                assert_eq!(book.answer("", &ask(2), i).check_name("hana", "x", 2, 2), Err(Fault::Moved));
                // It is hers again, under a higher number or under the old one.
                for version in [4, 2] {
                    let states = book.states.clone();
                    book.put_leaf(Leaf::of_name("hana", "x", version));
                    others(&mut book, after);
                    let n = book.states.len() as u64;
                    let (_, odd) = book.answer("", &own, n).check_own_name("hana", "x", 2).unwrap();
                    let friend = book.answer("", &ask(i), n).check_name("hana", "false", i, 3);
                    assert_eq!(friend, Err(if version == 2 { Fault::False } else { Fault::Moved }));
                    assert!((!odd.is_empty() || down(n).iter().all(|d| !up(i, n).contains(d) || *d > i)));
                    assert!(version == 2 || !odd.is_empty());
                    book.states = states;
                }
            }
        }
    }

    #[test]
    fn an_honest_record_raises_no_doubt() {
        let mut book = Book::new();
        let (person, mut mine) = list("me");
        let mut looked: (u64, u64) = (0, 0);
        for i in 0..60 {
            if i % 7 == 3 {
                if i > 3 {
                    mine = mine.with(&person.pair, Key::generate().unwrap().public(), false).unwrap();
                }
                book.put(&mine);
            } else {
                book.put(&list(&format!("person {i}")).1);
            }
            let n = book.states.len() as u64;
            if i >= 3 && i % 4 != 1 {
                let q = Question { own: true, ..Default::default() };
                assert_eq!(book.answer("me", &q, n).check_own(&mine), Ok(vec![]));
                let q = Question { people: [("me".into(), looked.0)].into(), ..Default::default() };
                assert_eq!(book.answer("", &q, n).check_friend(&mine, looked.0, looked.1), Ok(()));
                looked = (n, mine.version());
            }
        }
        // Leaving something out proves nothing, and is not mistaken for proof either.
        let mut short = book.answer("me", &Question { own: true, ..Default::default() }, 60);
        short.people.get_mut("me").unwrap().walks.pop_first();
        assert_eq!(short.check_own(&mine), Err(Fault::Unproven));
    }
}
