//! Questions about the rows of a list, a map or a set that the ship answers
//! by going through them itself: which rows pass some tests, and what occurs
//! at a field and how often.
//!
//! These are for the assistant, which would otherwise page through a listing
//! 120 rows at a time. Nothing it writes becomes Hoon. A field is named the
//! way the columns name it and is turned here, against the type, into the
//! axes it can sit at. A value is read the way a typed key is (see `key`) and
//! reaches the ship as atoms. The ship is asked about a bounded run of rows at
//! a time, so no one request keeps it long, and a question that is not
//! finished in the time allowed says where to take it up again.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use crate::key::Key;
use crate::noun::Atom;
use crate::probe::{Aim, How, Opener, Run, Test, Trail};

/// A first name that makes a field a field of the row's key.
pub const KEY: &str = "@key";
/// Rows the ship goes through per request: where each is at hand, and where
/// each has to be fetched by a scry. A row at hand costs the ship some 5 to
/// 20 microseconds, against a third of a second to read the request at all.
const STEP: u32 = 8_000;
const LINKED_STEP: u32 = 400;
/// How long one question may go on asking before it reports what it has.
const PATIENCE: Duration = Duration::from_secs(20);
/// The most rows a search gives back.
pub const FOUND_MOST: usize = 200;
/// Cells of a key, and of each field shown with a row that was found.
const SHOWN_BUDGET: u32 = 16;
/// Distinct values a tally lists.
const TALLY_ROWS: usize = 60;
/// Ways a field may be reached through the cases of unions.
const WAYS: usize = 12;
const BAD: &str = "unexpected answer from the ship";

/// One thing asked of a field: `at` names it, from the row down.
pub struct TestAsk {
    pub at: Vec<String>,
    pub how: How,
    pub text: String,
    pub want: bool,
}

pub struct FindAsk {
    pub tests: Vec<TestAsk>,
    /// Further fields to give with each row found.
    pub show: Vec<Vec<String>>,
    /// Where an earlier search stopped, as it said.
    pub after: Option<String>,
    pub limit: usize,
}

/// The rows to go through, and how to read them.
struct Listing {
    spec: Arc<RootSpec>,
    steps: Vec<Step>,
    list: bool,
    paired: bool,
    open: Option<Opener>,
    /// The type of a row's key. The rows of a list have none.
    key: Option<(Arc<Cape>, Arc<Wine>)>,
    value: (Arc<Cape>, Arc<Wine>),
    total: Option<u64>,
}

/// A way into a type: the trail so far, and the type it has come to.
#[derive(Clone)]
struct Way {
    trail: Trail,
    wine: Arc<Wine>,
}

/// A field of the rows, compiled: where it is, and how to print it.
struct Sight {
    label: String,
    aim: Aim,
    cape: Arc<Cape>,
    /// The type found there, or a plain noun where the cases of a union
    /// disagree about it.
    wine: Arc<Wine>,
}

/// Why a question stopped asking.
enum End {
    /// There are no more rows.
    Done,
    /// It has as many rows as were asked for.
    Full,
    Late,
}

/// What is under a type's faces and names.
fn bare(cape: &Cape, wine: &Arc<Wine>) -> Arc<Wine> {
    let mut wine = wine.clone();
    for _ in 0..32 {
        let next = match &*wine {
            Wine::Face(_, inner) | Wine::Name(inner) => inner.clone(),
            Wine::Stop(n) => match cape.stops.get(n) {
                Some(inner) => inner.clone(),
                None => break,
            },
            _ => break,
        };
        wine = next;
    }
    wine
}

/// Whether a union is a map or a set written out by hand.
fn is_tree(cape: &Cape, wine: &Arc<Wine>) -> bool {
    matches!(&*cape.see(wine, &P::Cut).wine, Wine::Tree(_))
}

/// The atom that marks one case of a union, with its aura and where it sits.
fn pear(cape: &Cape, case: &Arc<Wine>) -> Option<(Axis, String, Atom)> {
    match &*bare(cape, case) {
        Wine::Pear(aura, atom) => Some((Axis::default(), aura.clone(), atom.clone())),
        Wine::Plot(parts) => match &*bare(cape, parts.first()?) {
            Wine::Pear(aura, atom) => Some((Axis::default().head(), aura.clone(), atom.clone())),
            _ => None,
        },
        _ => None,
    }
}

fn mark(cape: &Cape, case: &Arc<Wine>) -> Option<(Axis, Option<Atom>)> {
    pear(cape, case).map(|(axis, _, atom)| (axis, Some(atom)))
}

/// Take a way through units and the cases of a union, to every type a field
/// could be looked for in. A case that is marked is entered only by rows that
/// bear its mark; a unit is entered only where it is not null.
fn open(cape: &Cape, mut way: Way, depth: usize, out: &mut Vec<Way>) {
    for _ in 0..32 {
        let wine = bare(cape, &way.wine);
        match &*wine {
            Wine::Unit(inner) => {
                way.trail.push((Axis::default().tail(), None));
                way.wine = inner.clone();
            }
            Wine::Bcwt(cases) if !is_tree(cape, &wine) => {
                if depth == 0 {
                    return;
                }
                for case in cases {
                    let mut one = way.clone();
                    one.trail.extend(mark(cape, case));
                    one.wine = case.clone();
                    open(cape, one, depth - 1, out);
                }
                return;
            }
            _ => {
                way.wine = wine;
                break;
            }
        }
    }
    if out.len() < WAYS {
        out.push(way);
    }
}

fn fields_of(cape: &Cape, wine: &Arc<Wine>) -> Vec<Field> {
    if !matches!(&**wine, Wine::Plot(_)) {
        return Vec::new();
    }
    cape.fields(&Seen {
        wine: wine.clone(),
        value: P::Cut,
        axis: Axis::default(),
        face: None,
    })
}

/// The field called `name` in a tuple. A tuple that has no name of its own
/// is looked into, as its fields read as fields of the tuple it is in.
fn field(cape: &Cape, wine: &Arc<Wine>, name: &str, depth: usize) -> Option<(Axis, Arc<Wine>)> {
    let fields = fields_of(cape, wine);
    if let Some(found) = fields.iter().find(|f| f.name.as_deref() == Some(name)) {
        return Some((found.axis.clone(), found.wine.clone()));
    }
    if depth == 0 {
        return None;
    }
    fields.iter().filter(|f| f.name.is_none()).find_map(|f| {
        let (axis, wine) = field(cape, &bare(cape, &f.wine), name, depth - 1)?;
        Some((f.axis.clone().join(&axis), wine))
    })
}

/// The names `field` would find in a tuple.
fn names_in(cape: &Cape, wine: &Arc<Wine>, depth: usize, out: &mut Vec<String>) {
    for f in fields_of(cape, wine) {
        match f.name {
            Some(name) => out.push(name),
            None if depth > 0 => names_in(cape, &bare(cape, &f.wine), depth - 1, out),
            None => {}
        }
    }
}

/// A trail with its plain steps run together.
fn tidy(trail: Trail) -> Trail {
    let mut out: Trail = Vec::new();
    for (axis, want) in trail {
        match (out.last_mut(), &want) {
            (Some((before, None)), None) => *before = before.clone().join(&axis),
            _ if want.is_none() && axis.is_root() => {}
            _ => out.push((axis, want)),
        }
    }
    out
}

/// Every way to the field at `names` under a type.
fn compile(cape: &Cape, wine: &Arc<Wine>, names: &[String]) -> Result<Vec<Way>, String> {
    let mut ways = vec![Way {
        trail: Vec::new(),
        wine: wine.clone(),
    }];
    for (at, name) in names.iter().enumerate() {
        let mut next = Vec::new();
        let mut known = Vec::new();
        for way in ways {
            let mut opened = Vec::new();
            open(cape, way, 3, &mut opened);
            for mut way in opened {
                match field(cape, &way.wine, name, 3) {
                    Some((axis, wine)) if next.len() < WAYS => {
                        way.trail.push((axis, None));
                        way.wine = wine;
                        next.push(way);
                    }
                    Some(_) => {}
                    None => names_in(cape, &way.wine, 3, &mut known),
                }
            }
        }
        if next.is_empty() {
            let under = match at {
                0 => "a row".to_string(),
                _ => names[..at].join(" › "),
            };
            known.sort();
            known.dedup();
            return Err(if known.is_empty() {
                format!(
                    "There is no field \"{name}\" under {under}: nothing there has named \
                     fields. A field path cannot go into a list, a map or a set."
                )
            } else {
                format!(
                    "There is no field \"{name}\" under {under}. The fields there are: {}.",
                    known.join(", ")
                )
            });
        }
        ways = next;
    }
    Ok(ways)
}

/// Whether a type is that of a flag.
fn flag(cape: &Cape, wine: &Wine) -> bool {
    let loob =
        |wine: &Arc<Wine>| matches!(&*bare(cape, wine), Wine::Pear(a, _) if aura::root(a) == "f");
    match wine {
        Wine::Mato(a) => aura::root(a) == "f",
        Wine::Bcwt(cases) => cases.iter().all(loob),
        _ => false,
    }
}

/// Whether text may be looked for in what a type holds.
fn textual(cape: &Cape, wine: &Arc<Wine>) -> bool {
    match &*bare(cape, wine) {
        Wine::Mato(a) | Wine::Pear(a, _) => aura::is_text(a),
        Wine::Bcwt(cases) => cases.iter().all(|case| textual(cape, case)),
        Wine::Noun => true,
        _ => false,
    }
}

const WRITTEN: &str = "Write a value as the inspector prints it: %tag, 'some text', ~sampel, \
    1.024, 0x1f, ~2026.12.9, ~h2, %.y, ~, [%a 1]";

/// A value as the model wrote it, read against the type of the field it is
/// for. What comes of it is atoms and the text of literals, never Hoon.
fn read(cape: &Cape, wine: &Arc<Wine>, text: &str) -> Result<Key, String> {
    let wine = bare(cape, wine);
    let text = text.trim();
    if flag(cape, &wine) {
        return match text {
            "%.y" | "&" | "true" | "yes" => Ok(Key::Atom(Atom::from_u64(0))),
            "%.n" | "|" | "false" | "no" => Ok(Key::Atom(Atom::from_u64(1))),
            _ => Err(format!(
                "That field is a flag: write %.y or %.n, not {text}."
            )),
        };
    }
    // A tag may be written bare. Anything that opens as a literal is one.
    let literal = text.starts_with(|c: char| c.is_ascii_digit() || "~.-[".contains(c));
    let hint = match &*wine {
        Wine::Pear(..) | Wine::Bcwt(_) if literal => Hint::None,
        Wine::Pear(..) | Wine::Bcwt(_) => Hint::Text,
        _ => key_hint(cape, &wine),
    };
    let key =
        key::read(text, hint).map_err(|err| format!("{text} is not a value: {err}. {WRITTEN}."))?;
    readable(&key).map_err(|part| format!("{part} is not a value. {WRITTEN}."))?;
    // The ship compares atoms and knows nothing of what they stand for, so
    // a date tested against a duration or a word is caught here.
    if let Wine::Mato(aura) = &*wine {
        let fits = match &key {
            _ if aura::is_text(aura) || aura.is_empty() => true,
            Key::Atom(atom) => atom.is_zero(),
            Key::Literal(text) => {
                literal_aura(text).is_none_or(|found| family(found) == family(aura))
            }
            Key::Cell(..) => false,
        };
        if !fits {
            return Err(format!(
                "{text} is not a value of that field, which is a @{aura}. {WRITTEN}."
            ));
        }
    }
    Ok(key)
}

/// The aura a literal is written in, as far as its opening tells.
fn literal_aura(text: &str) -> Option<&'static str> {
    let digit = |text: &str| text.starts_with(|c: char| c.is_ascii_digit());
    if let Some(rest) = text.strip_prefix('~') {
        let duration = rest.strip_prefix(['d', 'h', 'm', 's']).is_some_and(digit);
        return Some(match (digit(rest), duration) {
            (true, _) => "da",
            (_, true) => "dr",
            _ => "p",
        });
    }
    let unsigned = ["0x", "0v", "0w", "0b", "0i", "0c"];
    (digit(text) && !unsigned.iter().any(|open| text.starts_with(open))).then_some("ud")
}

/// What kind of thing an aura is of, as far as a literal can be held to it.
fn family(aura: &str) -> &str {
    match aura.as_bytes().first() {
        Some(b'd') => &aura[..aura.len().min(2)],
        Some(_) => &aura[..1],
        None => "",
    }
}

/// Whether the ship will be able to read each literal: one it cannot read
/// takes the whole request down.
fn readable(key: &Key) -> Result<(), String> {
    match key {
        Key::Atom(_) => Ok(()),
        Key::Literal(text) => {
            let opens = text.starts_with(|c: char| c.is_ascii_digit() || "~.-".contains(c));
            let plain = text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "~.-".contains(c));
            if opens && plain {
                Ok(())
            } else {
                Err(text.clone())
            }
        }
        Key::Cell(head, tail) => readable(head).and_then(|()| readable(tail)),
    }
}

/// Where an earlier search said it stopped: so many rows in.
fn resume(after: Option<&str>) -> Result<u64, String> {
    let Some(after) = after.map(str::trim) else {
        return Ok(0);
    };
    after.parse().map_err(|_| {
        format!(
            "\"{after}\" is not where a search stopped. Leave `after` out to start from the \
             first row."
        )
    })
}

/// Let go of a long list a link at a time. Dropped whole, each link would
/// wait on the stack for the one after it.
fn release(mut list: Noun) {
    while let Noun::Cell(cell) = list {
        match Arc::try_unwrap(cell) {
            Ok((_, tail)) => list = tail,
            Err(_) => break,
        }
    }
}

fn clip(text: String, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text;
    }
    let mut short: String = text.chars().take(limit).collect();
    short.push('…');
    short
}

/// How a tag reads, going by the case of a union it marks.
fn tag_text(cape: &Cape, wine: &Arc<Wine>, tag: &Atom) -> String {
    if let Wine::Bcwt(cases) = &*bare(cape, wine) {
        let marked = cases.iter().filter_map(|case| pear(cape, case));
        if let Some((_, aura, _)) = marked.into_iter().find(|(_, _, atom)| atom == tag) {
            return aura::fmt(&aura, tag);
        }
    }
    if tag.is_zero() {
        "~".into()
    } else if aura::looks_like_text(&tag.0) {
        format!("%{}", tag.text())
    } else {
        aura::fmt_untyped(tag)
    }
}

impl Listing {
    /// Compile the field at `names`.
    fn sight(&self, names: &[String]) -> Result<Sight, String> {
        let (on_key, rest) = match names.split_first() {
            Some((first, rest)) if first == KEY => (true, rest),
            _ => (false, names),
        };
        let (cape, wine) = match (on_key, &self.key) {
            (false, _) => self.value.clone(),
            (true, Some(key)) => key.clone(),
            (true, None) => {
                return Err(format!(
                    "The rows of a list have no keys, so {KEY} names nothing here."
                ))
            }
        };
        let ways = compile(&cape, &wine, rest)?;
        let same = ways.iter().all(|way| way.wine == ways[0].wine);
        let wine = match same {
            true => ways[0].wine.clone(),
            false => Arc::new(Wine::Noun),
        };
        let label = match (on_key, rest.is_empty()) {
            (true, true) => "key".to_string(),
            (false, true) => "value".to_string(),
            _ => names.join("."),
        };
        Ok(Sight {
            label,
            aim: Aim {
                on_key,
                trails: ways.into_iter().map(|way| tidy(way.trail)).collect(),
            },
            cape,
            wine,
        })
    }

    fn test(&self, ask: &TestAsk) -> Result<(Test, Sight), String> {
        let sight = self.sight(&ask.at)?;
        let (cape, wine) = (&sight.cape, bare(&sight.cape, &sight.wine));
        let label = &sight.label;
        let sketch = || clip(cape.describe(&wine, 2), 60);
        let (how, arg) = match ask.how {
            How::Has => {
                if !textual(cape, &wine) {
                    return Err(format!(
                        "`has` looks for text inside a cord, a term or a knot, and {label} is \
                         {}. Use `is` with the whole value.",
                        sketch()
                    ));
                }
                let text = ask.text.trim();
                let inner = text
                    .strip_prefix('\'')
                    .and_then(|rest| rest.strip_suffix('\''))
                    .unwrap_or(text);
                if inner.is_empty() || inner.len() > 200 {
                    return Err("`has` needs between 1 and 200 bytes of text.".into());
                }
                (How::Has, Key::Atom(Atom::from_str(inner)))
            }
            How::Min | How::Max => {
                if !matches!(&*wine, Wine::Mato(_) | Wine::Noun) {
                    return Err(format!(
                        "`min` and `max` compare atoms such as numbers and dates, and {label} \
                         is {}.",
                        sketch()
                    ));
                }
                let arg = read(cape, &wine, &ask.text)?;
                if matches!(arg, Key::Cell(..)) {
                    return Err("`min` and `max` take one atom.".into());
                }
                (ask.how, arg)
            }
            How::Is | How::Head => {
                let arg = read(cape, &wine, &ask.text)?;
                // An atom asked of something that may be a cell is asked of
                // its head, as a tally counts it: a tag alone stands for
                // every value that bears it. Null is only ever null.
                let atomic = matches!(&*wine, Wine::Mato(_) | Wine::Pear(..));
                let null = matches!(&arg, Key::Atom(atom) if atom.is_zero());
                let how = match arg {
                    Key::Cell(..) => How::Is,
                    _ if atomic || null => How::Is,
                    _ => How::Head,
                };
                (how, arg)
            }
        };
        let test = Test {
            aim: sight.aim.clone(),
            how,
            arg,
            want: ask.want,
        };
        Ok((test, sight))
    }

    /// The rows from `offset` on that one request goes through.
    fn run(&self, offset: u64) -> Run {
        let step = match self.open {
            Some(_) => LINKED_STEP,
            None => STEP,
        };
        Run {
            list: self.list,
            offset,
            step,
        }
    }

    /// The name a row goes by in a listing: its key, or in a list its place.
    fn name(&self, place: u64, key: &P) -> String {
        match &self.key {
            None => place.to_string(),
            Some((cape, wine)) => clip(render_key(cape, wine, key, 120), 120),
        }
    }

    /// How much of the listing was gone through, in words.
    fn extent(&self, seen: u64, whole: bool) -> String {
        match (whole, self.total) {
            (true, _) => format!("all {}", plural(seen, "row")),
            (false, Some(total)) => format!("{} of {}", grouped(seen), plural(total, "row")),
            (false, None) => plural(seen, "row"),
        }
    }
}

impl Model {
    /// Ask the ship one question and wait for its answer.
    fn fetch(
        &mut self,
        spec: &RootSpec,
        steps: &[Step],
        op: &Op,
        stop: &AtomicBool,
    ) -> Result<Noun, String> {
        let source = probe::source(&spec.expr, steps, op, None)
            .map_err(|err| format!("{err}. Ask with fewer tests, or show fewer fields."))?;
        let wire = Wire::Probe {
            host: spec.host.clone(),
            source,
        };
        self.enqueue(self.place, JobKind::Raw, None, Ok(wire));
        let ticket = self.ticket;
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            if let Some(answer) = self.answers.remove(&ticket) {
                return answer;
            }
            if stop.load(Ordering::Relaxed) {
                return Err("stopped".into());
            }
            if !self.online() {
                return Err("The ship is no longer connected.".into());
            }
            if Instant::now() > deadline {
                return Err("The ship took too long to answer.".into());
            }
            self.pump_wait(Duration::from_millis(100));
        }
    }

    /// The selected value as rows to go through.
    fn listing(&mut self, stop: &AtomicBool) -> Result<Listing, String> {
        let id = self.selected();
        let title = self.location().join(" › ");
        let Some(body) = self.value(id).map(ValueNode::body) else {
            return Err(format!(
                "{title} has no rows of a list, a map or a set to go through."
            ));
        };
        let cape = body.root.cape.clone();
        let spec = body.root.spec.clone();
        let (list, paired, key, value) = match body.kind {
            Kind::List => (true, false, None, cape.item(&body.seen)),
            Kind::Map | Kind::Set => {
                let node = cape.item(&body.seen);
                match cape.entry(&node) {
                    Some((key, value)) => (false, true, Some(key), value),
                    None => (false, false, Some(node.clone()), node),
                }
            }
            kind => {
                return Err(format!(
                    "{title} is not a list, a map or a set (it is: {}), so it has no rows to \
                     go through. Give the path of the listing itself.",
                    kind.label().to_lowercase()
                ))
            }
        };
        let open = match (&spec.family, body.depth) {
            (Family::Peers, 0) => Some(Opener::Peers),
            (Family::Chums, 0) => Some(Opener::Chums),
            _ => None,
        };
        let total = body.count.or(match &self.nodes[id].kids {
            Kids::Loaded { total, .. } => *total,
            _ => None,
        });
        let mut listing = Listing {
            spec,
            steps: body.base(),
            list,
            paired,
            open,
            key: key.map(|key| (cape.clone(), key)),
            value: (cape, value),
            total,
        };
        if open.is_some() {
            // Each row stands for a scry of its own. What those hold is
            // learned from the first.
            let link = self
                .children(id)
                .iter()
                .find_map(|&row| self.value(row)?.link.clone());
            let Some(link) = link else {
                return Err(format!("{title} has no rows."));
            };
            let noun = self.fetch(&link, &[], &Op::Root { budget: 1 }, stop)?;
            let cape = noun
                .pair()
                .and_then(|(_mug, rest)| rest.pair())
                .and_then(|(_type, rest)| rest.pair())
                .map(|(cape, _value)| cape)
                .ok_or(BAD)?;
            let cape = Arc::new(Cape::from_noun(cape)?);
            listing.value = (cape.clone(), cape.top.clone());
        }
        Ok(listing)
    }

    /// What `find` and `tally` could be asked of the selected listing, said
    /// to the assistant wherever it reads one: a listing shows a preview of
    /// each row, which says little of what a search could tell apart. Nothing
    /// where the selection is not a listing.
    pub fn rows_hint(&mut self, stop: &AtomicBool) -> Option<String> {
        self.answers.clear();
        let listing = self.listing(stop).ok()?;
        let (cape, wine) = &listing.value;
        let mut cases = Vec::new();
        let whole = Way {
            trail: Vec::new(),
            wine: wine.clone(),
        };
        open(cape, whole, 3, &mut cases);
        let mut names = Vec::new();
        for case in &cases {
            names_in(cape, &case.wine, 3, &mut names);
        }
        names.sort();
        names.dedup();
        let rows = match listing.total {
            Some(total) => format!("all {total} rows"),
            None => "every row".to_string(),
        };
        let mut hint =
            format!("`find` and `tally` go through {rows} here in one call, given this path.");
        if listing.open.is_some() {
            hint.push_str(" Each row stands for a record that this listing does not show.");
        }
        match names.is_empty() {
            true => hint.push_str(&format!(
                " A row holds {}.",
                clip(cape.describe(&bare(cape, wine), 2), 80)
            )),
            false => hint.push_str(&format!(
                " The fields of a row: {}.",
                clip(names.join(", "), 500)
            )),
        }
        if let Some((cape, wine)) = &listing.key {
            let wine = bare(cape, wine);
            hint.push_str(&format!(
                " {KEY} is a row's key, {}.",
                clip(cape.describe(&wine, 2), 60)
            ));
            if matches!(&*wine, Wine::Path) {
                hint.push_str(
                    " Counted, paths go by their first part; `is` with %mar finds those under /mar.",
                );
            }
        }
        Some(hint)
    }

    /// The rows of the selected listing that pass every test, as text for
    /// the assistant.
    pub fn find_rows(&mut self, ask: &FindAsk, stop: &AtomicBool) -> Result<String, String> {
        self.answers.clear();
        let listing = self.listing(stop)?;
        let mut tests = Vec::new();
        let mut shows: Vec<Sight> = Vec::new();
        for ask in &ask.tests {
            let (test, sight) = listing.test(ask)?;
            tests.push(test);
            shows.push(sight);
        }
        for names in &ask.show {
            shows.push(listing.sight(names)?);
        }
        // A field is shown once, however often it was named.
        let mut seen = Vec::new();
        shows.retain(|sight| {
            let new = !seen.contains(&sight.label);
            seen.push(sight.label.clone());
            // A row's key is its name already.
            new && sight.label != "key"
        });
        let limit = ask.limit.clamp(1, FOUND_MOST);
        let from = resume(ask.after.as_deref())?;
        let fresh = from == 0;
        let began = Instant::now();
        let mut seen = 0;
        let mut now;
        let mut rows: Vec<String> = Vec::new();
        let end = loop {
            let run = listing.run(from + seen);
            let op = Op::Search {
                run,
                paired: listing.paired,
                open: listing.open,
                tests: tests.clone(),
                shows: shows.iter().map(|sight| sight.aim.clone()).collect(),
                limit: (limit - rows.len()) as u32,
                budget: SHOWN_BUDGET,
            };
            let noun = self.fetch(&listing.spec, &listing.steps, &op, stop)?;
            let (time, rest) = noun.pair().ok_or(BAD)?;
            let (count, found) = rest.pair().ok_or(BAD)?;
            let count = count.as_u64().ok_or(BAD)?;
            now = time.atom().and_then(aura::da);
            // The ship lists what it found last first.
            for hit in found.list().into_iter().rev() {
                let (place, rest) = hit.pair().ok_or(BAD)?;
                let (key, shown) = rest.pair().ok_or(BAD)?;
                let place = run.offset + place.as_u64().ok_or(BAD)?;
                let mut row = listing.name(place, &P::from_noun(key));
                for (sight, part) in shows.iter().zip(shown.list()) {
                    let value = match part.pair() {
                        Some((_, part)) => {
                            // The label is the field's name already.
                            let wine = bare(&sight.cape, &sight.wine);
                            sight.cape.render(&wine, &P::from_noun(part), 200)
                        }
                        None => "(none)".to_string(),
                    };
                    let gap = if row.contains('\t') { ' ' } else { '\t' };
                    row.push_str(&format!("{gap}{}={value}", sight.label));
                }
                rows.push(row);
            }
            seen += count;
            if rows.len() >= limit {
                break End::Full;
            }
            if count < run.step as u64 {
                break End::Done;
            }
            if began.elapsed() > PATIENCE {
                break End::Late;
            }
        };
        let whole = fresh && matches!(end, End::Done);
        let mut out = format!("Location: {}\n", self.location().join(" › "));
        out.push_str(&format!(
            "{} found in {}{}.",
            plural(rows.len() as u64, "row"),
            listing.extent(seen, whole),
            if fresh {
                ""
            } else {
                " after where the last search stopped"
            },
        ));
        let again = format!(
            "To go on, call find again with the same arguments and \"after\": \"{}\".",
            from + seen
        );
        match end {
            End::Done if fresh => {}
            End::Done => out.push_str(" That was the last of the rows."),
            End::Full if listing.total == Some(from + seen) => {}
            End::Full => out.push_str(&format!(
                " It stopped at the {limit} asked for; later rows were not looked at. {again}"
            )),
            End::Late => out.push_str(&format!(
                " It stopped for time; later rows were not looked at. {again}"
            )),
        }
        out.push('\n');
        if let Some(now) = now {
            out.push_str(&format!("The ship's time: {now}\n"));
        }
        for row in rows {
            out.push_str(&row);
            out.push('\n');
        }
        Ok(out)
    }

    /// What the rows of the selected listing hold at one field, and how
    /// many rows hold each thing, as text for the assistant.
    pub fn tally_rows(&mut self, by: &[String], stop: &AtomicBool) -> Result<String, String> {
        self.answers.clear();
        let listing = self.listing(stop)?;
        let sight = listing.sight(by)?;
        let began = Instant::now();
        let mut seen = 0;
        let mut counts: HashMap<(u64, Atom), u64> = HashMap::new();
        let end = loop {
            let run = listing.run(seen);
            let op = Op::Census {
                run,
                paired: listing.paired,
                open: listing.open,
                aim: sight.aim.clone(),
            };
            let noun = self.fetch(&listing.spec, &listing.steps, &op, stop)?;
            let gists = noun.list();
            for gist in &gists {
                let (kind, what) = gist.pair().ok_or(BAD)?;
                let kind = kind.as_u64().ok_or(BAD)?;
                let what = what.atom().ok_or(BAD)?.clone();
                *counts.entry((kind, what)).or_default() += 1;
            }
            let count = gists.len();
            release(noun);
            seen += count as u64;
            if count < run.step as usize {
                break End::Done;
            }
            if began.elapsed() > PATIENCE {
                break End::Late;
            }
        };
        let mut counts: Vec<(String, u64)> = counts
            .into_iter()
            .map(|((kind, what), count)| {
                let text = match kind {
                    0 => {
                        let wine = bare(&sight.cape, &sight.wine);
                        sight.cape.render(&wine, &P::Atom(what), 80)
                    }
                    // A cell goes by its head, and is shown as one.
                    1 => match &*bare(&sight.cape, &sight.wine) {
                        Wine::Path => format!("/{}/…", what.text()),
                        _ => format!("[{} …]", tag_text(&sight.cape, &sight.wine, &what)),
                    },
                    2 => "(a cell with no tag)".to_string(),
                    3 => "(rows without this field)".to_string(),
                    4 => "(an atom of more than 64 bytes)".to_string(),
                    _ => "(a cell headed by a long atom)".to_string(),
                };
                (text, count)
            })
            .collect();
        counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let mut out = format!("Location: {}\n", self.location().join(" › "));
        let what = match sight.label.as_str() {
            "value" => "The rows",
            "key" => "The rows' keys",
            label => label,
        };
        out.push_str(&format!(
            "{what}, counted over {}: {}. Each is given with the number of rows that hold it.",
            listing.extent(seen, matches!(end, End::Done)),
            plural(counts.len() as u64, "different value"),
        ));
        if matches!(end, End::Late) {
            out.push_str(" It stopped for time, so the counts are of those rows only.");
        }
        out.push('\n');
        for (text, count) in counts.iter().take(TALLY_ROWS) {
            out.push_str(&format!("{text}\t{}\n", grouped(*count)));
        }
        if counts.len() > TALLY_ROWS {
            let rest = &counts[TALLY_ROWS..];
            out.push_str(&format!(
                "… and {} less common, in {} between them\n",
                plural(rest.len() as u64, "value"),
                plural(rest.iter().map(|(_, count)| count).sum(), "row"),
            ));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(name: &str, wine: Wine) -> Arc<Wine> {
        Arc::new(Wine::Face(name.into(), Arc::new(wine)))
    }

    fn tagged(tag: &str, rest: Vec<Arc<Wine>>) -> Arc<Wine> {
        let mut parts = vec![Arc::new(Wine::Pear("tas".into(), Atom::from_str(tag)))];
        parts.extend(rest);
        Arc::new(Wine::Plot(parts))
    }

    fn cape() -> Cape {
        Cape {
            stops: Default::default(),
            top: Arc::new(Wine::Noun),
        }
    }

    /// `?([%alien ~] [%known [life=@ud rift=@ud] route=(unit @p) qos=?([%live t=@da] [%dead t=@da])])`
    fn peer() -> Arc<Wine> {
        let date = || face("t", Wine::Mato("da".into()));
        let qos = Wine::Bcwt(vec![
            tagged("live", vec![date()]),
            tagged("dead", vec![date()]),
        ]);
        let inner = Wine::Plot(vec![
            face("life", Wine::Mato("ud".into())),
            face("rift", Wine::Mato("ud".into())),
        ]);
        Arc::new(Wine::Bcwt(vec![
            tagged(
                "alien",
                vec![Arc::new(Wine::Pear("n".into(), Atom::from_u64(0)))],
            ),
            tagged(
                "known",
                vec![
                    Arc::new(inner),
                    face("route", Wine::Unit(Arc::new(Wine::Mato("p".into())))),
                    face("qos", qos),
                ],
            ),
        ]))
    }

    fn trails(names: &[&str]) -> Vec<String> {
        let names: Vec<String> = names.iter().map(|name| name.to_string()).collect();
        compile(&cape(), &peer(), &names)
            .unwrap()
            .into_iter()
            .map(|way| {
                tidy(way.trail)
                    .iter()
                    .map(|(axis, want)| match want {
                        Some(atom) => format!("{}={}", aura::ud(&axis.atom()), atom.text()),
                        None => aura::ud(&axis.atom()),
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    }

    #[test]
    fn a_field_is_found_in_the_case_that_has_it() {
        // Only a %known row has a qos, at the end of its tuple.
        assert_eq!(trails(&["qos"]), ["2=known 15"]);
        // A tuple with no name of its own is looked into.
        assert_eq!(trails(&["rift"]), ["2=known 13"]);
    }

    #[test]
    fn a_field_under_a_union_has_a_way_for_each_case() {
        assert_eq!(
            trails(&["qos", "t"]),
            ["2=known 15 2=live 3", "2=known 15 2=dead 3"]
        );
    }

    #[test]
    fn a_missing_field_names_the_ones_there_are() {
        let err = compile(&cape(), &peer(), &["nope".to_string()])
            .err()
            .unwrap();
        assert!(err.contains("life, qos, rift, route"), "{err}");
    }

    #[test]
    fn a_tag_may_be_written_bare_and_a_literal_stays_one() {
        let cape = cape();
        let union = Arc::new(Wine::Bcwt(vec![tagged("live", vec![])]));
        assert_eq!(
            read(&cape, &union, "dead"),
            Ok(Key::Atom(Atom::from_str("dead")))
        );
        assert_eq!(
            read(&cape, &union, "%dead"),
            Ok(Key::Atom(Atom::from_str("dead")))
        );
        assert_eq!(read(&cape, &union, "~"), Ok(Key::Atom(Atom::from_u64(0))));
        let date = Arc::new(Wine::Mato("da".into()));
        assert_eq!(
            read(&cape, &date, "~2026.12.9"),
            Ok(Key::Literal("~2026.12.9".into()))
        );
    }

    #[test]
    fn what_the_ship_could_not_read_is_refused_here() {
        let cape = cape();
        let number = Arc::new(Wine::Mato("ud".into()));
        for text in ["|-($)", "(add 1 2)", ".^(@ %j /)", "FooBar", "a_b", "1 2"] {
            assert!(read(&cape, &number, text).is_err(), "{text}");
        }
    }

    /// The rows of a `(map path peer)`.
    fn peers() -> Listing {
        let cape = Arc::new(cape());
        Listing {
            spec: Arc::new(RootSpec {
                host: "ship".into(),
                expr: "-".into(),
                family: Family::Plain,
                fallback: None,
            }),
            steps: Vec::new(),
            list: false,
            paired: true,
            open: None,
            key: Some((cape.clone(), Arc::new(Wine::Path))),
            value: (cape, peer()),
            total: None,
        }
    }

    /// How a test of the rows' `at` against `text` is put to the ship.
    fn put(at: &[&str], how: How, text: &str) -> Result<How, String> {
        let ask = TestAsk {
            at: at.iter().map(|name| name.to_string()).collect(),
            how,
            text: text.into(),
            want: true,
        };
        peers().test(&ask).map(|(test, _)| test.how)
    }

    #[test]
    fn a_tag_asked_of_what_may_be_a_cell_is_asked_of_its_head() {
        assert!(put(&["qos"], How::Is, "%dead") == Ok(How::Head));
        assert!(put(&["@key"], How::Is, "%ted") == Ok(How::Head));
        // A whole value, null and a plain atom are compared as they are.
        assert!(put(&["qos"], How::Is, "[%dead ~2026.12.9]") == Ok(How::Is));
        assert!(put(&["route"], How::Is, "~") == Ok(How::Is));
        assert!(put(&["life"], How::Is, "3") == Ok(How::Is));
    }

    #[test]
    fn a_test_is_held_to_what_its_field_is() {
        assert!(put(&["qos", "t"], How::Min, "~2026.12.9") == Ok(How::Min));
        assert!(put(&["life"], How::Max, "1.024") == Ok(How::Max));
        let date: &[&str] = &["qos", "t"];
        for (at, how, text) in [
            // The ship would compare these as numbers, and mean nothing by it.
            (date, How::Min, "yesterday"),
            (date, How::Max, "~d7"),
            (date, How::Is, "5"),
            (&["life"][..], How::Is, "~zod"),
            // Text is looked for in text, and only atoms have an order.
            (&["life"][..], How::Has, "1"),
            (&["qos"][..], How::Min, "3"),
        ] {
            assert!(put(at, how, text).is_err(), "{at:?} {text}");
        }
    }

    #[test]
    fn a_long_answer_is_let_go_of_a_link_at_a_time() {
        // Dropped whole, a list this long would exhaust the stack.
        let mut list = Noun::from_u64(0);
        for count in 0..400_000 {
            list = Noun::cell(Noun::from_u64(count), list);
        }
        release(list);
    }

    #[test]
    fn a_search_goes_on_from_where_one_stopped() {
        assert_eq!(resume(None), Ok(0));
        assert_eq!(resume(Some(" 1500 ")), Ok(1_500));
        assert!(resume(Some("n01")).is_err());
    }
}
