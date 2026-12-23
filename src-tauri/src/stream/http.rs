//! Asking a source something, and reading its answer without trusting it.
//!
//! An address can carry the listener's own credentials, and `ureq` puts the
//! address into the text of its errors. So nothing here prints an address or an
//! error whole: a failure is logged by its kind.

use std::collections::HashMap;
use std::hash::Hash;
use std::io::Read;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::Value;

use super::Refusal;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

/// Connections kept open: a page of pictures is many small requests.
const IDLE_CONNECTIONS: usize = 4;

/// Longest wait assumed when a source says to slow down and not for how long.
const DEFAULT_PAUSE: Duration = Duration::from_secs(30);

pub(super) const MAX_LABEL_CHARS: usize = 300;

/// One source's end of the line.
pub(crate) struct Web {
    /// As it reads inside a sentence: `the Internet Archive`.
    name: &'static str,
    agent: ureq::Agent,
    /// Until when the source has asked to be left alone.
    paused_until: Mutex<Option<Instant>>,
}

impl Web {
    pub fn new(name: &'static str, https_only: bool) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout(REQUEST_TIMEOUT)
            .https_only(https_only)
            .max_idle_connections_per_host(IDLE_CONNECTIONS)
            .build();
        Self { name, agent, paused_until: Mutex::new(None) }
    }

    /// The name at the start of a sentence.
    fn capitalised(&self) -> String {
        let mut rest = self.name.chars();
        rest.next().map(|first| first.to_ascii_uppercase()).into_iter().chain(rest).collect()
    }

    /// Send nothing for `wait`. Returns what to tell the listener.
    pub fn rest(&self, wait: Duration) -> Refusal {
        *self.paused_until.lock() = Instant::now().checked_add(wait);
        self.pause_message(wait)
    }

    /// Why nothing is sent just now, if that is so.
    pub fn resting(&self) -> Option<Refusal> {
        let left = self.paused_until.lock().map(|t| t.saturating_duration_since(Instant::now()));
        left.filter(|left| !left.is_zero()).map(|left| self.pause_message(left))
    }

    fn pause_message(&self, wait: Duration) -> Refusal {
        let seconds = wait.as_secs_f64().ceil().max(1.0);
        let name = self.capitalised();
        Refusal::passing(format!("{name} asked for a pause. Try again in {seconds} s"))
    }

    pub fn get(&self, url: &str, max: u64) -> Result<Vec<u8>, Refusal> {
        self.fetch(url, max).map(|(bytes, _)| bytes)
    }

    /// One bounded GET, unless the source has asked for a rest. The address
    /// comes back too, as it was after any redirects.
    pub fn fetch(&self, url: &str, max: u64) -> Result<(Vec<u8>, String), Refusal> {
        if let Some(resting) = self.resting() {
            return Err(resting);
        }
        let response = self.agent.get(url).set("User-Agent", &super::user_agent()).call().map_err(
            |e| match e {
                // A 503 with no time on it is one machine being busy, and there
                // are many: no reason to leave all of them alone.
                ureq::Error::Status(code, response)
                    if code == 429 || (code == 503 && response.header("Retry-After").is_some()) =>
                {
                    let wait = response.header("Retry-After").and_then(|v| v.trim().parse().ok());
                    self.rest(wait.map_or(DEFAULT_PAUSE, Duration::from_secs))
                }
                ureq::Error::Status(503, _) => {
                    Refusal::passing(format!("{} is busy. Try again", self.capitalised()))
                }
                ureq::Error::Status(404, _) => self.gone(),
                ureq::Error::Status(code, _) => Refusal {
                    reason: format!("{} answered with error {code}", self.capitalised()),
                    passing: code >= 500,
                },
                ureq::Error::Transport(e) => {
                    tracing::debug!(kind = ?e.kind(), source = self.name, "request failed");
                    Refusal::passing(format!("No connection to {}", self.name))
                }
            },
        )?;
        let from = response.get_url().to_string();
        let mut bytes = Vec::new();
        response
            .into_reader()
            .take(max + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Refusal::passing(format!("{} stopped answering", self.capitalised())))?;
        if bytes.len() as u64 > max {
            return Err(format!("{} sent more than expected", self.capitalised()).into());
        }
        Ok((bytes, from))
    }

    pub fn gone(&self) -> Refusal {
        format!("This is no longer at {}", self.name).into()
    }

    /// Read an answer. A parser's complaint can quote what it read, so only
    /// where it stopped is logged.
    pub fn read(&self, answer: &[u8]) -> Result<Value, String> {
        serde_json::from_slice(answer).map_err(|e| {
            tracing::warn!(source = self.name, at = e.column(), "unreadable answer");
            format!("{} sent an answer that could not be read", self.capitalised())
        })
    }
}

/// Answers kept for a while, so looking twice asks once.
pub(super) struct Memory<K, V> {
    life: Duration,
    room: usize,
    held: Mutex<HashMap<K, (Instant, V)>>,
}

impl<K: Eq + Hash + Clone, V: Clone> Memory<K, V> {
    pub fn new(life: Duration, room: usize) -> Self {
        Self { life, room, held: Mutex::new(HashMap::new()) }
    }

    pub fn get(&self, key: &K) -> Option<V> {
        let held = self.held.lock();
        held.get(key).filter(|(at, _)| at.elapsed() < self.life).map(|(_, value)| value.clone())
    }

    pub fn put(&self, key: K, value: V) {
        let mut held = self.held.lock();
        if held.len() >= self.room && !held.contains_key(&key) {
            let oldest = held.iter().min_by_key(|(_, (at, _))| *at).map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                held.remove(&oldest);
            }
        }
        held.insert(key, (Instant::now(), value));
    }

    pub fn forget(&self, key: &K) {
        self.held.lock().remove(key);
    }

    pub fn clear(&self) {
        self.held.lock().clear();
    }
}

/// Every value of a field. A source may write one as a string and several as a
/// list, and a number as either.
pub(super) fn texts(from: &Value, name: &str) -> Vec<String> {
    let one = |value: &Value| match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    };
    match from.get(name) {
        Some(Value::Array(list)) => list.iter().filter_map(one).collect(),
        Some(value) => one(value).into_iter().collect(),
        None => Vec::new(),
    }
}

pub(super) fn text(from: &Value, name: &str) -> Option<String> {
    let all = texts(from, name);
    (!all.is_empty()).then(|| all.join(", "))
}

pub(super) fn flag(from: &Value, name: &str) -> bool {
    match from.get(name) {
        Some(Value::Bool(set)) => *set,
        _ => text(from, name).as_deref() == Some("true"),
    }
}

pub(super) fn label(from: &Value, name: &str) -> Option<String> {
    bounded(text(from, name), MAX_LABEL_CHARS)
}

/// The rows of a list, or none when it is something else.
pub(crate) fn rows<'a>(from: &'a Value, name: &str) -> &'a [Value] {
    from.get(name).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// A stranger's text on one line and at a length the screen can take. `None`
/// when nothing is left of it.
pub(crate) fn bounded(text: Option<String>, max: usize) -> Option<String> {
    let text = text?;
    let words = text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty());
    let mut out = String::new();
    let mut length = 0;
    for word in words {
        if length > 0 {
            out.push(' ');
            length += 1;
        }
        for c in word.chars() {
            if length >= max {
                out.push('…');
                return Some(out);
            }
            out.push(c);
            length += 1;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The day of a date field, `2016-04-23`, without anything after it.
pub(super) fn date(from: &Value, name: &str) -> String {
    let date = text(from, name).unwrap_or_default();
    date.chars().take(10).take_while(|c| c.is_ascii_digit() || *c == '-').collect()
}

/// `528.58`, `08:48` or `01:12:01` in seconds; 0 for anything else.
pub(super) fn seconds(length: &str) -> f64 {
    let mut total = 0.0;
    for part in length.split(':') {
        let Ok(part) = part.trim().parse::<f64>() else { return 0.0 };
        total = total * 60.0 + part;
    }
    if total.is_finite() && total > 0.0 {
        total
    } else {
        0.0
    }
}

/// Whether a licence lets anyone listen: Creative Commons in any form, which is
/// also how a public-domain dedication is written.
pub(super) fn is_free_license(url: &str) -> bool {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"));
    let host = rest.and_then(|rest| rest.split('/').next()).unwrap_or_default();
    matches!(host, "creativecommons.org" | "www.creativecommons.org") && url.len() < 200
}
