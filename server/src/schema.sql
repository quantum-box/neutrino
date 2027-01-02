CREATE TABLE IF NOT EXISTS users (
  id TEXT PRIMARY KEY,
  handle TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('human', 'bot')),
  owner_id TEXT REFERENCES users(id),
  created_at INTEGER NOT NULL DEFAULT 0,
  -- When that was. Envelopes from before then cannot be opened and do not count as unread.
  restarted_at INTEGER NOT NULL DEFAULT 0,
  -- The account is over: deleted, or begun anew as successor. Others keep what it sent them.
  closed_at INTEGER NOT NULL DEFAULT 0,
  successor TEXT,
  -- Asked to be deleted, which happens then unless they change their mind.
  leaves_at INTEGER NOT NULL DEFAULT 0
);
-- How a person proves who they are. This alone lets no device in.
CREATE TABLE IF NOT EXISTS logins (
  kind TEXT NOT NULL CHECK (kind IN ('phone', 'apple', 'google', 'tachyon')),
  subject TEXT NOT NULL,
  user_id TEXT NOT NULL REFERENCES users(id),
  PRIMARY KEY (kind, subject),
  UNIQUE (user_id, kind)
);
CREATE TABLE IF NOT EXISTS phone_codes (
  -- Known only to whoever asked for the code, so that others cannot use its guesses up.
  request TEXT PRIMARY KEY,
  phone TEXT NOT NULL,
  hash TEXT NOT NULL,
  tries INTEGER NOT NULL,
  expires_at INTEGER NOT NULL
);
-- When codes were sent, for the limits. Kept for a day.
CREATE TABLE IF NOT EXISTS sms (phone TEXT NOT NULL, sent_at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS sms_sent ON sms(sent_at);
CREATE TABLE IF NOT EXISTS nonces (hash TEXT PRIMARY KEY, expires_at INTEGER NOT NULL);
-- Sign-ins that are going on in a browser, at Tachyon. challenge: the hash of a secret that the app keeps.
CREATE TABLE IF NOT EXISTS member_turns (turn TEXT PRIMARY KEY, verifier TEXT NOT NULL, challenge TEXT NOT NULL, expires_at INTEGER NOT NULL);
-- What came of them, until the app fetches it.
CREATE TABLE IF NOT EXISTS member_answers (code TEXT PRIMARY KEY, challenge TEXT NOT NULL, subject TEXT NOT NULL, expires_at INTEGER NOT NULL);
-- When Tachyon was last asked who left.
CREATE TABLE IF NOT EXISTS member_look (one INTEGER PRIMARY KEY CHECK (one = 1), at INTEGER NOT NULL);
-- Proof of a phone number, or an account at Apple, Google or Tachyon, good for one sign-in.
CREATE TABLE IF NOT EXISTS tickets (
  hash TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  subject TEXT NOT NULL,
  account TEXT NOT NULL,
  expires_at INTEGER NOT NULL
);
-- The devices a person has approved, signed by them. Only grows, except when they start over.
CREATE TABLE IF NOT EXISTS lists (user_id TEXT PRIMARY KEY REFERENCES users(id), list TEXT NOT NULL);
-- The public record of all lists: see keys/src/ledger.rs. Nothing in it may ever be changed or taken
-- back, also not by putting an old copy of this database in place: every device would notice.
CREATE TABLE IF NOT EXISTS ledger_key (one INTEGER PRIMARY KEY CHECK (one = 1), secret BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS ledger_nodes (
  digest BLOB PRIMARY KEY,
  -- Two of them make a fork, otherwise it is a leaf: place, version, mark.
  a BLOB NOT NULL,
  version INTEGER,
  b BLOB NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS ledger_states (n INTEGER PRIMARY KEY, map BLOB NOT NULL, at INTEGER NOT NULL);
-- The complete parts of the log, by height.
-- Everybody who ever had an ID, so that those who knew them by it can still look at what became of it.
CREATE TABLE IF NOT EXISTS ledger_ids (name TEXT NOT NULL, user_id TEXT NOT NULL, PRIMARY KEY (name, user_id)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS ledger_parts (height INTEGER NOT NULL, i INTEGER NOT NULL, digest BLOB NOT NULL, PRIMARY KEY (height, i)) WITHOUT ROWID;
-- The person's key, sealed with a code that the server never sees.
CREATE TABLE IF NOT EXISTS recovery (
  user_id TEXT PRIMARY KEY REFERENCES users(id),
  sealed TEXT NOT NULL,
  -- Where whoever has the code can be sent something, and the hash by which the code finds the account.
  box TEXT,
  find TEXT
);
CREATE INDEX IF NOT EXISTS recovery_find ON recovery(find);
-- Where each device can be sent something, signed by it.
CREATE TABLE IF NOT EXISTS mailboxes (device TEXT PRIMARY KEY, mailbox TEXT NOT NULL);
-- A person's own sealed copy of their conversations. Only one log is current. gen only grows.
CREATE TABLE IF NOT EXISTS history_logs (
  id TEXT PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id),
  gen INTEGER NOT NULL,
  current INTEGER NOT NULL,
  -- Which device writes it, until it is the current one.
  device TEXT NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS history_current ON history_logs(user_id) WHERE current = 1;
CREATE TABLE IF NOT EXISTS history_chunks (log TEXT NOT NULL REFERENCES history_logs(id), n INTEGER NOT NULL, bytes BLOB NOT NULL, PRIMARY KEY (log, n));
-- The key of a log, sealed for one device or for the recovery code.
CREATE TABLE IF NOT EXISTS history_parcels (log TEXT NOT NULL REFERENCES history_logs(id), recipient TEXT NOT NULL, parcel TEXT NOT NULL, PRIMARY KEY (log, recipient));
-- Everyone who signed in. active follows the list; the others are waiting to be let in.
CREATE TABLE IF NOT EXISTS devices (
  key TEXT PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id),
  name TEXT NOT NULL,
  -- How it signed in. While it waits, it loses its place once that no longer leads here.
  login_kind TEXT NOT NULL,
  login_subject TEXT NOT NULL,
  active INTEGER NOT NULL,
  added_at INTEGER NOT NULL,
  seen_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS devices_user ON devices(user_id);
-- Someone who lost everything wants to begin again under a new key.
CREATE TABLE IF NOT EXISTS restarts (
  user_id TEXT PRIMARY KEY REFERENCES users(id),
  device TEXT NOT NULL,
  -- The number that the new account will have, chosen by the device.
  account TEXT NOT NULL,
  list TEXT NOT NULL,
  sealed TEXT NOT NULL,
  box TEXT NOT NULL,
  ready_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS sessions (
  token_hash TEXT PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id),
  device TEXT
);
CREATE INDEX IF NOT EXISTS sessions_device ON sessions(device);
-- What a new bot is told about its owner, sealed with a secret that only the two know.
CREATE TABLE IF NOT EXISTS bots (user_id TEXT PRIMARY KEY REFERENCES users(id), greeting TEXT NOT NULL);
-- One row per direction. 'pending' means user_id asked friend_id.
CREATE TABLE IF NOT EXISTS friends (
  user_id TEXT NOT NULL REFERENCES users(id),
  friend_id TEXT NOT NULL REFERENCES users(id),
  status TEXT NOT NULL CHECK (status IN ('pending', 'accepted')),
  PRIMARY KEY (user_id, friend_id)
);
-- Whoever holds a code can become a friend of user_id at once, until it expires.
CREATE TABLE IF NOT EXISTS invites (
  code TEXT PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id),
  expires_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS invites_user ON invites(user_id);
-- user_id turned friend_id away, so an invite alone no longer lets them in.
CREATE TABLE IF NOT EXISTS removals (
  user_id TEXT NOT NULL REFERENCES users(id),
  friend_id TEXT NOT NULL REFERENCES users(id),
  PRIMARY KEY (user_id, friend_id)
);
-- friend_id came in through user_id's invite, and user_id has not seen that yet.
CREATE TABLE IF NOT EXISTS joined (
  user_id TEXT NOT NULL REFERENCES users(id),
  friend_id TEXT NOT NULL REFERENCES users(id),
  PRIMARY KEY (user_id, friend_id)
);
CREATE TABLE IF NOT EXISTS rooms (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL CHECK (kind IN ('direct', 'group', 'secretary')),
  title TEXT NOT NULL DEFAULT '',
  direct_key TEXT UNIQUE,
  created_at INTEGER NOT NULL,
  -- For encrypted rooms: the device that makes the keys, how often they have changed, and the
  -- public facts with which an approved device comes back in.
  maker TEXT,
  epoch INTEGER NOT NULL DEFAULT 0,
  info BLOB,
  info_epoch INTEGER
);
-- What people send and every change of a room's keys, sealed. n counts within the room.
CREATE TABLE IF NOT EXISTS envelopes (
  room_id TEXT NOT NULL REFERENCES rooms(id),
  n INTEGER NOT NULL,
  id TEXT NOT NULL,
  sender_id TEXT NOT NULL,
  device TEXT NOT NULL,
  bytes BLOB NOT NULL,
  notify INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (room_id, n),
  UNIQUE (room_id, id)
);
-- To count the messages of a day.
CREATE INDEX IF NOT EXISTS envelopes_sent ON envelopes(created_at) WHERE notify = 1;
-- Photos, which are sealed. This only says whose they are and who may have them. What is in them lies
-- elsewhere: see files.rs.
CREATE TABLE IF NOT EXISTS files (
  id TEXT PRIMARY KEY,
  room_id TEXT NOT NULL REFERENCES rooms(id),
  user_id TEXT NOT NULL REFERENCES users(id),
  size INTEGER NOT NULL,
  at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS files_user ON files(user_id, at);
-- What someone chose to show us from a chat. messages: JSON, only the ones they picked.
CREATE TABLE IF NOT EXISTS reports (
  -- The order in which they came.
  n INTEGER PRIMARY KEY AUTOINCREMENT,
  id TEXT NOT NULL UNIQUE,
  reporter TEXT NOT NULL,
  reported TEXT NOT NULL,
  room_id TEXT,
  reason TEXT NOT NULL,
  messages TEXT NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS reports_reporter ON reports(reporter, created_at);
CREATE INDEX IF NOT EXISTS reports_reported ON reports(reported);
-- What we did about a report. Only grows. subject: the account that the person used by then.
CREATE TABLE IF NOT EXISTS report_actions (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  report_id TEXT NOT NULL REFERENCES reports(id),
  subject TEXT NOT NULL REFERENCES users(id),
  operator TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('dismiss', 'suspend', 'lift')),
  -- Of a suspension. NULL: until it is lifted.
  until INTEGER,
  note TEXT NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS report_actions_report ON report_actions(report_id);
CREATE INDEX IF NOT EXISTS report_actions_subject ON report_actions(subject);
-- Who may not reach others now, and until when. NULL: until it is lifted.
CREATE TABLE IF NOT EXISTS suspensions (user_id TEXT PRIMARY KEY REFERENCES users(id), until INTEGER);
-- Those who answer reports. They have nothing to do with the users of the app.
CREATE TABLE IF NOT EXISTS operators (name TEXT PRIMARY KEY, key_hash TEXT NOT NULL UNIQUE);
CREATE TABLE IF NOT EXISTS operator_sessions (hash TEXT PRIMARY KEY, operator TEXT NOT NULL, expires_at INTEGER NOT NULL);
-- Sign-ins of operators at the company that have begun. The secret half of a turn is in the browser.
CREATE TABLE IF NOT EXISTS desk_turns (turn TEXT PRIMARY KEY, verifier TEXT NOT NULL, expires_at INTEGER NOT NULL);
-- Whose phones hear that a report came.
CREATE TABLE IF NOT EXISTS operator_notices (operator TEXT PRIMARY KEY, user_id TEXT NOT NULL REFERENCES users(id));
-- Whoever was removed may still read up to that.
CREATE TABLE IF NOT EXISTS exits (
  room_id TEXT NOT NULL REFERENCES rooms(id),
  user_id TEXT NOT NULL REFERENCES users(id),
  n INTEGER NOT NULL,
  PRIMARY KEY (room_id, user_id)
);
CREATE INDEX IF NOT EXISTS exits_user ON exits(user_id);
CREATE TABLE IF NOT EXISTS welcomes (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  device TEXT NOT NULL,
  room_id TEXT NOT NULL,
  n INTEGER NOT NULL,
  bytes BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS welcomes_device ON welcomes(device);
-- One-time keys with which others add a device while it is offline.
CREATE TABLE IF NOT EXISTS packages (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  user_id TEXT NOT NULL REFERENCES users(id),
  device TEXT NOT NULL,
  bytes BLOB NOT NULL,
  expires INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS packages_device ON packages(device);
CREATE TABLE IF NOT EXISTS members (
  room_id TEXT NOT NULL REFERENCES rooms(id),
  user_id TEXT NOT NULL REFERENCES users(id),
  last_read INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (room_id, user_id)
);
CREATE INDEX IF NOT EXISTS members_user ON members(user_id);
-- Where Apple or Google reaches a device, and the key with which it opens what comes that way.
CREATE TABLE IF NOT EXISTS pushes (
  device TEXT PRIMARY KEY,
  service TEXT NOT NULL,
  token TEXT NOT NULL UNIQUE,
  key TEXT NOT NULL,
  at INTEGER NOT NULL
);
-- Where Apple reaches the same device for a call, which has a way of its own.
CREATE TABLE IF NOT EXISTS call_pushes (device TEXT PRIMARY KEY, token TEXT NOT NULL UNIQUE, at INTEGER NOT NULL);
-- Chats about which a person wants no notice.
CREATE TABLE IF NOT EXISTS muted (user_id TEXT NOT NULL, room_id TEXT NOT NULL, PRIMARY KEY (user_id, room_id));
-- How often each person has asked the AI, today and in the last minute they did.
CREATE TABLE IF NOT EXISTS asked (user_id TEXT PRIMARY KEY, day INTEGER NOT NULL, minute INTEGER NOT NULL, in_minute INTEGER NOT NULL, in_day INTEGER NOT NULL);
-- How many stickers each person has had drawn on that day.
CREATE TABLE IF NOT EXISTS painted (user_id TEXT PRIMARY KEY, day INTEGER NOT NULL, n INTEGER NOT NULL);
-- Stickers that are drawn while the app is closed. What is asked for and what came of it lies in files.rs, sealed
-- with a key that the device made. key is that one for as long as something is still to be drawn, and then empty.
CREATE TABLE IF NOT EXISTS sets (id TEXT PRIMARY KEY, user_id TEXT NOT NULL, device TEXT NOT NULL, key TEXT NOT NULL, day INTEGER NOT NULL, at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS set_pieces (
  set_id TEXT NOT NULL REFERENCES sets(id),
  n INTEGER NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('waiting', 'done', 'refused', 'failed')),
  tries INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (set_id, n)
);
CREATE INDEX IF NOT EXISTS set_waiting ON set_pieces(set_id) WHERE state = 'waiting';
-- Counts for each day, never who was counted: see figures.rs. day: since 1970, in Japan. sent: what Field was told last.
CREATE TABLE IF NOT EXISTS figures (day INTEGER NOT NULL, name TEXT NOT NULL, n INTEGER NOT NULL, ready_at INTEGER NOT NULL, sent INTEGER, PRIMARY KEY (day, name)) WITHOUT ROWID;
-- When they were last counted.
CREATE TABLE IF NOT EXISTS figures_look (one INTEGER PRIMARY KEY CHECK (one = 1), at INTEGER NOT NULL);
