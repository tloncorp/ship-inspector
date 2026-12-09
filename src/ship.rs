//! Talking to a ship over Eyre: login, dbug probes, pokes and subscriptions.

use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::aura;
use crate::noun::{cue, jam, Atom, Noun};
use crate::probe;

/// The agent whose dbug endpoint evaluates probes that are not about one app.
pub const HOST: &str = "hood";

/// Longest URL we will send. Eyre's cost per request grows faster than
/// linearly with the URL, and very long ones can exhaust the ship's memory.
const MAX_URL: usize = 7_000;

pub struct Ship {
    agent: ureq::Agent,
    stream: ureq::Agent,
    /// For goodbyes, which must not hold up quitting.
    brisk: ureq::Agent,
    /// Channels with a subscription on them; none once we have hung up.
    open: Mutex<Option<Vec<String>>>,
    pub base: String,
    cookie: String,
    /// The ship's name, without the sig.
    pub name: String,
    /// The ship's address as a number, for noun requests.
    our: Atom,
}

/// What one probe cost.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cost {
    pub millis: u64,
    pub sent: usize,
    pub received: usize,
}

fn agent(timeout: Option<Duration>, insecure: bool) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(timeout)
        .timeout_connect(Some(Duration::from_secs(10)))
        .max_redirects(0)
        .http_status_as_error(false)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .disable_verification(insecure)
                .build(),
        )
        .build()
        .new_agent()
}

fn failure(err: ureq::Error) -> String {
    match err {
        ureq::Error::Timeout(_) => "the ship did not answer in time".into(),
        other => other.to_string(),
    }
}

impl Ship {
    /// Log in with the ship's `+code`.
    pub fn connect(base: &str, code: &str, insecure: bool) -> Result<Ship, String> {
        let base = base.trim().trim_end_matches('/').to_string();
        if !(base.starts_with("http://") || base.starts_with("https://")) {
            return Err("the address must start with http:// or https://".into());
        }
        let agent_ = agent(Some(Duration::from_secs(90)), insecure);
        let response = agent_
            .post(format!("{base}/~/login"))
            .send_form([("password", code.trim())])
            .map_err(failure)?;
        let cookie = response
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|value| value.to_str().ok())
            .filter_map(|value| value.split(';').next())
            .find(|pair| pair.starts_with("urbauth-~"))
            .map(str::to_string);
        let Some(cookie) = cookie else {
            return Err(match response.status().as_u16() {
                400 | 401 | 403 => "the ship rejected that access code".into(),
                status => format!("login failed (HTTP {status}); is this an Urbit ship?"),
            });
        };
        let name = cookie
            .trim_start_matches("urbauth-~")
            .split('=')
            .next()
            .unwrap_or_default()
            .to_string();
        let mut ship = Ship {
            agent: agent_,
            stream: agent(None, insecure),
            brisk: agent(Some(Duration::from_secs(2)), insecure),
            open: Mutex::new(Some(Vec::new())),
            base,
            cookie,
            name,
            our: Atom::from_u64(0),
        };
        // Everything else goes through %dbug, so find out now whether it answers.
        let ask = probe::source("=>  +  our.bowl", &[], &probe::Op::Whole, None)?;
        let (our, _) = ship
            .probe(HOST, &ask)
            .map_err(|err| format!("Logged in, but %dbug did not answer:\n{err}"))?;
        ship.our = our
            .atom()
            .cloned()
            .ok_or("%dbug gave an unexpected answer")?;
        Ok(ship)
    }

    /// Run a probe against `app`'s state and decode the noun it returns.
    pub fn probe(&self, app: &str, source: &str) -> Result<(Noun, Cost), String> {
        let url = format!(
            "{}/~debug/app/{app}/state/{}.json",
            self.base,
            probe::knot(source)
        );
        if url.len() > MAX_URL {
            return Err(format!(
                "this request would be {} bytes long, more than the {MAX_URL} the inspector allows",
                url.len()
            ));
        }
        let started = Instant::now();
        let mut response = self
            .agent
            .get(&url)
            .header("cookie", &self.cookie)
            .call()
            .map_err(failure)?;
        let status = response.status().as_u16();
        if (300..400).contains(&status) || status == 401 || status == 403 {
            return Err("the session has expired; reconnect to the ship".into());
        }
        let body = response.body_mut().read_to_string().map_err(failure)?;
        let cost = Cost {
            millis: started.elapsed().as_millis() as u64,
            sent: url.len(),
            received: body.len(),
        };
        if status == 404 {
            return Err(format!(
                "%dbug has nothing at /~debug/app/{app}; is %{app} running?"
            ));
        }
        if status != 200 {
            // Eyre's error page carries the crash trace in a <code> block.
            let trace = body
                .split_once("<code>")
                .and_then(|(_, rest)| rest.split_once("</code>"))
                .map(|(trace, _)| trace.replace("<br />", "\n"))
                .unwrap_or_else(|| body.clone());
            return Err(format!(
                "The ship could not evaluate this (HTTP {status}):\n{}",
                clip(trace.trim(), 600)
            ));
        }
        let json: Value = serde_json::from_str(&body)
            .map_err(|_| format!("%dbug did not answer with JSON: {}", clip(&body, 200)))?;
        let lines: Vec<&str> = json
            .get("state")
            .and_then(Value::as_array)
            .map(|lines| lines.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        Ok((decode(&lines)?, cost))
    }

    fn channel(&self) -> String {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        format!(
            "{}/~/channel/inspector-{:x}-{:x}-{}",
            self.base,
            nanos,
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        )
    }

    fn put(&self, url: &str, actions: Value) -> Result<(), String> {
        let response = self
            .agent
            .put(url)
            .header("cookie", &self.cookie)
            .header("content-type", "application/json")
            .send(actions.to_string())
            .map_err(failure)?;
        match response.status().as_u16() {
            200..=299 => Ok(()),
            300..=399 | 401 | 403 => Err("the session has expired; reconnect to the ship".into()),
            status => Err(format!("the ship refused the request (HTTP {status})")),
        }
    }

    /// Poke an agent with JSON and wait for it to accept or reject the poke.
    pub fn poke(&self, app: &str, mark: &str, body: Value) -> Result<(), String> {
        let url = self.channel();
        self.put(
            &url,
            json!([{
                "id": 1, "action": "poke", "ship": self.name,
                "app": app, "mark": mark, "json": body
            }]),
        )?;
        let outcome = (|| {
            let response = self
                .agent
                .get(&url)
                .header("cookie", &self.cookie)
                .header("accept", "text/event-stream")
                .call()
                .map_err(failure)?;
            let reader = BufReader::new(response.into_body().into_reader());
            for line in reader.lines() {
                let line = line.map_err(|e| e.to_string())?;
                let Some(data) = line.strip_prefix("data:") else {
                    continue;
                };
                let Ok(event) = serde_json::from_str::<Value>(data.trim()) else {
                    continue;
                };
                if event.get("response").and_then(Value::as_str) == Some("poke") {
                    return match event.get("err").and_then(Value::as_str) {
                        Some(err) => Err(format!("%{app} rejected the poke:\n{}", clip(err, 600))),
                        None => Ok(()),
                    };
                }
            }
            Err("the ship closed the channel before answering the poke".into())
        })();
        let _ = self.put(&url, json!([{"id": 2, "action": "delete"}]));
        outcome
    }

    fn put_nouns(&self, url: &str, requests: Vec<Noun>) -> Result<(), String> {
        self.put_nouns_with(&self.agent, url, requests)
    }

    fn put_nouns_with(
        &self,
        agent: &ureq::Agent,
        url: &str,
        requests: Vec<Noun>,
    ) -> Result<(), String> {
        let body = aura::fmt("uw", &jam(&Noun::list_of(requests)));
        let response = agent
            .put(url)
            .header("cookie", &self.cookie)
            .header("content-type", "application/x-urb-jam")
            .send(body)
            .map_err(failure)?;
        match response.status().as_u16() {
            200..=299 => Ok(()),
            300..=399 | 401 | 403 => Err("the session has expired; reconnect to the ship".into()),
            status => Err(format!("the ship refused the request (HTTP {status})")),
        }
    }

    /// Follow a subscription until `keep` or `feed` returns false or the ship ends it,
    /// handing each fact over as `(mark, noun)`. Blocks; meant for its own thread.
    ///
    /// The channel is opened in Eyre's noun mode, so facts arrive as they are
    /// and the agent's desk needs no JSON conversion for their mark.
    pub fn follow(
        &self,
        app: &str,
        path: &[&str],
        keep: &dyn Fn() -> bool,
        feed: &mut dyn FnMut(String, Noun) -> bool,
    ) -> Result<(), Refusal> {
        let url = self.channel();
        let tag = |text: &str| Noun::cord(text);
        let subscribe = Noun::list_of([
            tag("subscribe"),
            Noun::from_u64(1),
            Noun::Atom(self.our.clone()),
            tag(app),
        ]);
        // The path is the tail of the request tuple, not an item of it.
        let subscribe = splice(subscribe, Noun::list_of(path.iter().map(|knot| tag(knot))));
        {
            // Held across the request, so that hanging up waits for a
            // subscription that is on its way and then ends that one too.
            let mut open = self.open.lock().unwrap();
            let Some(open) = open.as_mut() else {
                return Ok(());
            };
            self.put_nouns(&url, vec![subscribe])
                .map_err(Refusal::broken)?;
            open.push(url.clone());
        }
        let outcome = (|| -> Result<(), Refusal> {
            let response = self
                .stream
                .get(&url)
                .header("cookie", &self.cookie)
                .header("accept", "text/event-stream")
                .header("x-channel-format", "application/x-urb-jam")
                .call()
                .map_err(|err| Refusal::broken(failure(err)))?;
            let reader = BufReader::new(response.into_body().into_reader());
            let mut event_id = None;
            for line in reader.lines() {
                let line = line.map_err(|err| Refusal::broken(err.to_string()))?;
                // Eyre's heartbeat keeps lines coming, so this is checked
                // every few seconds even when the agent is idle.
                if !keep() {
                    return Ok(());
                }
                if let Some(id) = line.strip_prefix("id:") {
                    event_id = id.trim().parse::<u64>().ok();
                    continue;
                }
                let Some(data) = line.strip_prefix("data:") else {
                    continue;
                };
                let Some(event) = aura::uw_parse(data).and_then(|atom| cue(&atom.0).ok()) else {
                    continue;
                };
                // Eyre drops a channel whose events pile up unacknowledged.
                if let Some(id) = event_id.take() {
                    let ack = Noun::cell(tag("ack"), Noun::from_u64(id));
                    self.put_nouns(&url, vec![ack]).map_err(Refusal::broken)?;
                }
                let Some((kind, rest)) = event.tail().and_then(Noun::pair) else {
                    continue;
                };
                match kind.text().as_deref() {
                    Some("watch-ack") if !rest.is_null() => {
                        return Err(Refusal {
                            refused: true,
                            message: format!("%{app} does not offer /{}", path.join("/")),
                        });
                    }
                    Some("fact") => {
                        // [desk mark noun]
                        let Some((mark, noun)) = rest.tail().and_then(Noun::pair) else {
                            continue;
                        };
                        if !feed(mark.text().unwrap_or_default(), noun.clone()) {
                            return Ok(());
                        }
                    }
                    Some("kick") => {
                        return Err(Refusal::broken(format!("%{app} closed the subscription")));
                    }
                    _ => {}
                }
            }
            Err(Refusal::broken("the ship closed the event stream".into()))
        })();
        if self.forget(&url) {
            self.delete(&self.agent, &url);
        }
        outcome
    }

    fn forget(&self, url: &str) -> bool {
        let mut open = self.open.lock().unwrap();
        let Some(open) = open.as_mut() else {
            return false;
        };
        let before = open.len();
        open.retain(|other| other != url);
        open.len() != before
    }

    fn delete(&self, agent: &ureq::Agent, url: &str) {
        let delete = Noun::cell(Noun::cord("delete"), Noun::from_u64(0));
        let _ = self.put_nouns_with(agent, url, vec![delete]);
    }

    /// End every subscription, and take no more. Without this a channel left
    /// behind keeps collecting facts on the ship until Eyre gives up on it.
    pub fn hang_up(&self) {
        let open = self.open.lock().unwrap().take();
        for url in open.unwrap_or_default() {
            self.delete(&self.brisk, &url);
        }
    }
}

/// Why a subscription ended.
pub struct Refusal {
    /// The agent turned the subscription down, as opposed to it breaking later.
    pub refused: bool,
    pub message: String,
}

impl Refusal {
    fn broken(message: String) -> Refusal {
        Refusal {
            refused: false,
            message,
        }
    }
}

/// Replace the terminator of a list with `tail`.
pub fn splice(list: Noun, tail: Noun) -> Noun {
    let items: Vec<Noun> = list.list().into_iter().cloned().collect();
    items
        .into_iter()
        .rev()
        .fold(tail, |tail, item| Noun::cell(item, tail))
}

fn clip(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// Decode a probe's answer: the jam of a noun, printed by `+sell` as a list of
/// 128-bit hex atoms, least significant first. Anything else is the ship
/// telling us what went wrong.
pub fn decode(lines: &[&str]) -> Result<Noun, String> {
    let first = lines
        .iter()
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    if first == "~" {
        return Ok(Noun::Atom(Atom::from_u64(0)));
    }
    if !first.starts_with("~[") {
        let message = lines.join("\n");
        return Err(if message.trim().is_empty() {
            "the ship returned nothing".into()
        } else {
            clip(message.trim(), 2_000)
        });
    }
    let mut bytes = Vec::new();
    for token in lines.iter().flat_map(|line| line.split_whitespace()) {
        let token = token.trim_start_matches("~[").trim_end_matches(']');
        let Some(digits) = token.strip_prefix("0x") else {
            continue;
        };
        let mut chunk = [0u8; 16];
        let mut nibbles = digits.bytes().rev().filter(|b| *b != b'.');
        for byte in chunk.iter_mut() {
            let Some(low) = nibbles.next() else { break };
            let high = nibbles.next().unwrap_or(b'0');
            let value = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
            match (value(high), value(low)) {
                (Some(high), Some(low)) => *byte = high << 4 | low,
                _ => return Err(format!("could not read the ship's answer near {token}")),
            }
        }
        bytes.extend_from_slice(&chunk);
    }
    cue(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_chunked_jam() {
        // (jam [1 2 3]) = 0x34.4871
        let noun = decode(&["~[0x34.4871]"]).unwrap();
        let (a, rest) = noun.pair().unwrap();
        assert_eq!(a.as_u64(), Some(1));
        assert_eq!(rest.pair().and_then(|p| p.0.as_u64()), Some(2));
    }

    #[test]
    fn decodes_across_lines_and_chunks() {
        // (rip 7 (jam ['abcdefghijklmnopqrstuvwxyz' 0 'abcdefghijklmnopqrstuvwxyz' 7]))
        let noun = decode(&[
            "~[",
            "  0x736b.635b.534b.433b.332b.231b.130c.f801",
            "  0xf8.9367.d3cb.c3bb.b3ab.a39b.938b.837b",
            "]",
        ])
        .unwrap();
        let items = noun.list();
        assert_eq!(
            items[0].text().as_deref(),
            Some("abcdefghijklmnopqrstuvwxyz")
        );
        assert_eq!(items[1].as_u64(), Some(0));
        assert_eq!(
            items[2].text().as_deref(),
            Some("abcdefghijklmnopqrstuvwxyz")
        );
        assert_eq!(
            noun.tail()
                .and_then(Noun::tail)
                .and_then(Noun::tail)
                .and_then(Noun::as_u64),
            Some(7)
        );
    }

    #[test]
    fn anything_else_is_an_error() {
        assert_eq!(decode(&["syntax error"]).unwrap_err(), "syntax error");
        assert!(decode(&[]).is_err());
    }
}
