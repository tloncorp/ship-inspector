//! What the window shows, independent of how it is drawn.
//!
//! Everything on the ship is a tree of nodes, loaded one column at a time. A
//! single worker thread talks to the ship, so at most one request is ever in
//! flight; requests for columns the user has left are dropped before they are
//! sent.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value as Json};

use crate::aura;
use crate::docs::Topic;
use crate::key::{self, Hint};
use crate::noun::Noun;
use crate::probe::{self, Count, FieldAsk, Op, Step};
use crate::ship::{Cost, Ship, HOST};
use crate::verb;
use crate::wine::{byte_size, compare, Axis, Cape, Field, Kind, Seen, Wine, P};

mod query;

pub use query::{FindAsk, TestAsk};

pub type NodeId = usize;
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Rows fetched per request for lists, maps and sets.
const PAGE: u32 = 120;
/// The most rows a refresh fetches again in one request.
const WIDE: u32 = 1_200;
/// How long a row stays marked as changed while the ship is being watched.
const LINGER: Duration = Duration::from_secs(8);
// Cell budgets for the previews that come back with each row.
const ROOT_BUDGET: u32 = 64;
const FIELD_BUDGET: u32 = 24;
const ITEM_BUDGET: u32 = 24;
const KEY_BUDGET: u32 = 12;
const VALUE_BUDGET: u32 = 20;
const BLOB_PAGE: u32 = 8_192;
const MAX_EVENTS: usize = 2_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Apps,
    Threads,
    Network,
    Clock,
    Disk,
    Globe,
    App,
    AppOff,
    Folder,
    List,
    Map,
    Set,
    Doc,
    Text,
    Link,
    Pulse,
    Event,
    Query,
}

/// Which special behaviour applies to the values under a root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Family {
    Plain,
    Threads,
    Peers,
    Chums,
    Desks,
    Yaki(String),
    Cache,
    /// A fact that arrived over a subscription; there is nothing to fetch again.
    Event,
}

#[derive(Debug)]
pub struct RootSpec {
    pub host: String,
    pub expr: String,
    pub family: Family,
    /// What to ask instead when the ship cannot evaluate `expr`.
    pub fallback: Option<Arc<RootSpec>>,
}

#[derive(Debug)]
pub struct RootInfo {
    pub spec: Arc<RootSpec>,
    pub cape: Arc<Cape>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    KillThread(String),
    ClearCache(String),
}

impl Action {
    pub fn label(&self) -> &'static str {
        match self {
            Action::KillThread(_) => "Kill Thread",
            Action::ClearCache(_) => "Clear Cache Entry",
        }
    }
}

/// Bytes of a large atom, fetched a page at a time.
#[derive(Clone, Debug, Default)]
pub struct Blob {
    pub bytes: Vec<u8>,
    pub loading: bool,
}

#[derive(Debug)]
pub struct ValueNode {
    pub root: Arc<RootInfo>,
    /// From the root's value to this one.
    pub steps: Vec<Step>,
    /// The type at this position, before looking at the value.
    pub wine: Arc<Wine>,
    pub seen: Seen,
    pub kind: Kind,
    pub count: Option<u64>,
    pub face: Option<String>,
    pub key: Option<(Arc<Wine>, P)>,
    /// Context handed down from an ancestor, such as the desk a commit is on.
    pub tag: Option<Arc<str>>,
    /// Levels below the root.
    pub depth: usize,
    /// Another scry this value stands for, such as a peer's state.
    pub link: Option<Arc<RootSpec>>,
    pub linked: Option<Box<ValueNode>>,
    pub action: Option<Action>,
    pub blob: Option<Blob>,
    /// For a root, the mug its answer came headed by.
    sum: Option<u64>,
}

impl ValueNode {
    fn new(
        root: Arc<RootInfo>,
        steps: Vec<Step>,
        wine: Arc<Wine>,
        p: P,
        count: Option<u64>,
    ) -> Self {
        let seen = root.cape.see(&wine, &p);
        let kind = root.cape.kind(&seen);
        let count = match kind {
            Kind::List | Kind::Map | Kind::Set => count.or_else(|| root.cape.known_count(&seen)),
            _ => None,
        };
        ValueNode {
            root,
            steps,
            wine,
            seen,
            kind,
            count,
            face: None,
            key: None,
            tag: None,
            depth: 0,
            link: None,
            linked: None,
            action: None,
            blob: None,
            sum: None,
        }
    }

    /// Whether a row for `other` would read as the row for this does.
    fn shows(&self, other: &ValueNode) -> bool {
        self.seen.value == other.seen.value && self.count == other.count
    }

    /// Whether what is open below this would be in its place below `other`.
    fn fits(&self, other: &ValueNode) -> bool {
        self.steps == other.steps
            && self.kind == other.kind
            && self.seen.axis == other.seen.axis
            && self.seen.wine == other.seen.wine
    }

    /// The value whose contents the next column shows.
    pub fn body(&self) -> &ValueNode {
        self.linked.as_deref().unwrap_or(self)
    }

    /// Steps to the value after units have been stepped through.
    fn base(&self) -> Vec<Step> {
        let mut steps = self.steps.clone();
        if !self.seen.axis.is_root() {
            steps.push(Step::Ax(self.seen.axis.clone()));
        }
        steps
    }

    fn has_contents(&self) -> bool {
        self.kind.is_container() && !self.seen.value.is_null()
    }

    fn expandable(&self) -> bool {
        self.link.is_some() || self.has_contents()
    }

    pub fn cape(&self) -> &Cape {
        &self.root.cape
    }

    pub fn render(&self, limit: usize) -> String {
        self.cape().render(&self.seen.wine, &self.seen.value, limit)
    }

    fn summary(&self) -> String {
        match (self.kind, self.count) {
            (Kind::List | Kind::Set, Some(n)) => plural(n, "item"),
            (Kind::Map, Some(n)) => plural(n, "entry"),
            _ => self.render(96),
        }
    }
}

pub fn plural(n: u64, noun: &str) -> String {
    let many = match noun {
        "entry" => "entries".to_string(),
        other => format!("{other}s"),
    };
    format!("{} {}", grouped(n), if n == 1 { noun } else { &many })
}

/// A number with thousands separators, as Finder writes counts.
pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i != 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

#[derive(Debug)]
pub enum More {
    List(u64),
    Tree(Axis),
}

#[derive(Debug)]
pub enum Kids {
    Leaf,
    Unloaded,
    Loading,
    Loaded {
        ids: Vec<NodeId>,
        total: Option<u64>,
        more: Option<More>,
        loading_more: bool,
        /// How many rows at the front were found by key, ahead of the walk.
        strays: usize,
        /// What each request put here, kept to ask the ship whether it still
        /// holds. Empty when the rows were read out of a value already in hand.
        chunks: Vec<Chunk>,
    },
    Failed(String),
}

#[derive(Debug)]
pub enum What {
    Apps,
    App {
        desk: String,
        running: bool,
    },
    Root(Arc<RootSpec>),
    Value(Box<ValueNode>),
    Events {
        app: String,
        live: Option<Arc<AtomicBool>>,
        note: Option<String>,
        /// Which log is being followed, known once its first event arrives.
        feed: Option<Arc<RootInfo>>,
        seen: u64,
    },
    Gone,
}

#[derive(Debug)]
pub struct Node {
    pub parent: Option<NodeId>,
    gen: u32,
    /// The refresh that last found this row new or different.
    fresh: u32,
    pub name: String,
    pub detail: String,
    pub icon: Icon,
    pub what: What,
    pub kids: Kids,
}

impl Node {
    /// The name without the padding that lines numbered rows up in a column.
    pub fn title(&self) -> &str {
        self.name.trim_start()
    }
}

pub enum Conn {
    Offline(Option<String>),
    Connecting,
    Online { name: String, base: String },
}

/// What the inspector pane says about a node.
#[derive(Default)]
pub struct Info {
    pub title: String,
    pub subtitle: String,
    pub icon: Option<Icon>,
    pub rows: Vec<(String, String)>,
    pub preview: Option<String>,
    pub preview_is_text: bool,
    pub more_bytes: Option<String>,
    pub action: Option<Action>,
    pub query_app: Option<String>,
    pub error: Option<String>,
    pub copy: Option<String>,
}

enum Request {
    Connect {
        url: String,
        code: String,
        insecure: bool,
    },
    Probe {
        ticket: u64,
        host: String,
        source: String,
    },
    Poke {
        ticket: u64,
        app: String,
        mark: String,
        body: Json,
    },
    Follow {
        node: NodeId,
        gen: u32,
        app: String,
        alive: Arc<AtomicBool>,
    },
    HangUp,
}

enum Response {
    Connected(Result<(String, String), String>),
    Probe {
        ticket: u64,
        result: Result<(Noun, Cost), String>,
    },
    Poke {
        ticket: u64,
        result: Result<(), String>,
    },
    Event {
        node: NodeId,
        gen: u32,
        event: Result<(String, Noun), String>,
    },
    HungUp,
}

#[derive(Clone)]
enum JobKind {
    Apps,
    Root {
        spec: Arc<RootSpec>,
        link: bool,
        reused: Option<(u64, Arc<Cape>)>,
    },
    Fields {
        fields: Vec<Field>,
    },
    List {
        offset: u64,
    },
    Tree {
        first: bool,
    },
    /// `typed` when the key came from the search field, not from a walk.
    Find {
        text: String,
        typed: bool,
    },
    Bytes,
    Poke {
        done: String,
    },
    /// Ask again for what `inner` loaded, to hear whether it has changed.
    Check {
        round: u32,
        inner: Box<JobKind>,
    },
    /// A question whose answer goes to whoever is waiting for it, and not
    /// into the tree.
    Raw,
}

struct Job {
    ticket: u64,
    node: NodeId,
    gen: u32,
    kind: JobKind,
    /// What was asked, where the answer is worth asking about again.
    op: Option<Op>,
    send: Wire,
}

/// Whether an answer of this kind is rows of a list or a tree.
fn paged(kind: &JobKind) -> bool {
    matches!(kind, JobKind::List { .. } | JobKind::Tree { .. })
}

/// Whether an answer of this kind is the whole of a column as it first loads.
fn first_page(kind: &JobKind) -> bool {
    matches!(
        kind,
        JobKind::Fields { .. } | JobKind::List { offset: 0 } | JobKind::Tree { first: true }
    )
}

/// What one request put into a column.
#[derive(Clone)]
pub struct Chunk {
    kind: JobKind,
    op: Op,
    /// The mug its answer came headed by.
    mug: u64,
    /// The refresh it was loaded in, which has no need to check it.
    round: u32,
}

impl std::fmt::Debug for Chunk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Chunk({:#x})", self.mug)
    }
}

/// A refresh under way. The open columns are checked one at a time, from the
/// root down, and only what the ship says has changed is fetched again.
struct Sweep {
    /// Where the root is, counting along the place and the path.
    from: usize,
    /// Where the check has come to.
    at: usize,
    stage: Stage,
    /// Whether to keep quiet about what was found.
    quiet: bool,
}

enum Stage {
    /// The root's own value has yet to be asked about.
    Root,
    /// This column has yet to be asked about.
    Column,
    /// Answers are on their way.
    Asked {
        left: usize,
        root: bool,
        differs: bool,
        /// The last answer that was not the one held.
        fresh: Option<(JobKind, Op, u64, Noun)>,
    },
    /// This column is current, or will be once what was asked for arrives.
    Settle,
}

enum Wire {
    Probe {
        host: String,
        source: String,
    },
    Poke {
        app: String,
        mark: String,
        body: Json,
    },
}

struct Seed {
    step: Step,
    wine: Arc<Wine>,
    p: P,
    count: Option<u64>,
    face: Option<String>,
    key: Option<(Arc<Wine>, P)>,
    index: Option<u64>,
}

#[derive(Clone, PartialEq, Eq)]
struct Spot {
    place: NodeId,
    names: Vec<String>,
}

pub struct Model {
    tx: Sender<Request>,
    rx: Receiver<Response>,
    nodes: Vec<Node>,
    free: Vec<NodeId>,
    pub sections: Vec<(&'static str, Vec<NodeId>)>,
    pub place: NodeId,
    /// The selected row of each column, left to right.
    pub path: Vec<NodeId>,
    queue: VecDeque<Job>,
    flying: Option<Job>,
    ticket: u64,
    pub conn: Conn,
    pub last: Option<Cost>,
    pub requests: u64,
    pub notice: Option<(String, bool)>,
    /// Whether a typed key was found, once that is known.
    pub jumped: Option<bool>,
    capes: HashMap<(String, String), (u64, Arc<Cape>)>,
    /// What the ship said to each `Raw` question, until it is collected.
    answers: HashMap<u64, Result<Noun, String>>,
    walk: Option<VecDeque<String>>,
    sweep: Option<Sweep>,
    /// Counts refreshes, so a row can say which one last changed it.
    round: u32,
    /// Rows the refresh under way has found new or different.
    tally: usize,
    /// The earliest refresh whose marks still show.
    floor: u32,
    /// When each of the latest unasked-for refreshes began.
    recent: VecDeque<(u32, Instant)>,
    /// Rows a column held before it was fetched again, by the column's node.
    /// A row the ship still lists is taken back from here, with what is open
    /// below it.
    stale: HashMap<NodeId, Vec<NodeId>>,
    history: Vec<Spot>,
    cursor: usize,
}

fn worker(rx: Receiver<Request>, tx: Sender<Response>, wake: Wake) {
    let mut ship: Option<Arc<Ship>> = None;
    for request in rx {
        let sent = match request {
            Request::Connect {
                url,
                code,
                insecure,
            } => {
                let result = Ship::connect(&url, &code, insecure).map(|s| {
                    let summary = (s.name.clone(), s.base.clone());
                    ship = Some(Arc::new(s));
                    summary
                });
                tx.send(Response::Connected(result))
            }
            Request::Probe {
                ticket,
                host,
                source,
            } => {
                let result = match &ship {
                    Some(ship) => ship.probe(&host, &source),
                    None => Err("not connected".into()),
                };
                tx.send(Response::Probe { ticket, result })
            }
            Request::Poke {
                ticket,
                app,
                mark,
                body,
            } => {
                let result = match &ship {
                    Some(ship) => ship.poke(&app, &mark, body),
                    None => Err("not connected".into()),
                };
                tx.send(Response::Poke { ticket, result })
            }
            Request::Follow {
                node,
                gen,
                app,
                alive,
            } => {
                if let Some(ship) = ship.clone() {
                    let (tx, wake) = (tx.clone(), wake.clone());
                    std::thread::spawn(move || {
                        let keep = || alive.load(Ordering::Relaxed);
                        let mut feed = |mark: String, noun: Noun| {
                            let sent = tx.send(Response::Event {
                                node,
                                gen,
                                event: Ok((mark, noun)),
                            });
                            wake();
                            sent.is_ok()
                        };
                        // Older copies of the verb library only have the plain log.
                        let mut outcome =
                            ship.follow(&app, &["verb", "events-plus"], &keep, &mut feed);
                        if matches!(&outcome, Err(refusal) if refusal.refused) {
                            outcome = ship.follow(&app, &["verb", "events"], &keep, &mut feed);
                        }
                        if let (Err(refusal), true) = (outcome, keep()) {
                            let message = if refusal.refused {
                                format!("%{app} is not wrapped with the verb library, so it has no event log.")
                            } else {
                                refusal.message
                            };
                            let _ = tx.send(Response::Event {
                                node,
                                gen,
                                event: Err(message),
                            });
                            wake();
                        }
                    });
                }
                Ok(())
            }
            Request::HangUp => {
                if let Some(ship) = &ship {
                    ship.hang_up();
                }
                tx.send(Response::HungUp)
            }
        };
        if sent.is_err() {
            return;
        }
        wake();
    }
}

impl Model {
    pub fn new(wake: Wake) -> Model {
        let (tx, worker_rx) = channel();
        let (worker_tx, rx) = channel();
        std::thread::spawn(move || worker(worker_rx, worker_tx, wake));
        let mut model = Model {
            tx,
            rx,
            nodes: Vec::new(),
            free: Vec::new(),
            sections: Vec::new(),
            place: 0,
            path: Vec::new(),
            queue: VecDeque::new(),
            flying: None,
            ticket: 0,
            conn: Conn::Offline(None),
            last: None,
            requests: 0,
            notice: None,
            jumped: None,
            capes: HashMap::new(),
            answers: HashMap::new(),
            walk: None,
            sweep: None,
            round: 0,
            tally: 0,
            floor: 0,
            recent: VecDeque::new(),
            stale: HashMap::new(),
            history: Vec::new(),
            cursor: 0,
        };
        model.build_places();
        model
    }

    fn build_places(&mut self) {
        self.nodes.clear();
        self.free.clear();
        self.path.clear();
        self.queue.clear();
        self.flying = None;
        self.history.clear();
        self.cursor = 0;
        self.walk = None;
        let system = |family: Family, expr: String| {
            What::Root(Arc::new(RootSpec {
                host: HOST.into(),
                expr,
                family,
                fallback: None,
            }))
        };
        let eyre = |mold: &str, what: &str| {
            system(
                Family::Plain,
                probe::scry(mold, "e", &format!("%{what}"), "~"),
            )
        };
        let places: Vec<(&'static str, Vec<(&str, Icon, What)>)> = vec![
            (
                "Gall",
                vec![
                    ("Apps", Icon::Apps, What::Apps),
                    (
                        "Threads",
                        Icon::Threads,
                        system(
                            Family::Threads,
                            probe::scry("(list (list @ta))", "gx", "%spider", "/tree/noun"),
                        ),
                    ),
                ],
            ),
            (
                "Ames",
                vec![
                    (
                        "Peers",
                        Icon::Network,
                        system(
                            Family::Peers,
                            probe::scry("(map ship ?(%alien %known))", "ax", "%$", "/peers"),
                        ),
                    ),
                    (
                        "Chums",
                        Icon::Network,
                        system(
                            Family::Chums,
                            probe::scry("(map ship ?(%alien %known))", "ax", "%$", "/chums"),
                        ),
                    ),
                ],
            ),
            (
                "Behn",
                vec![(
                    "Timers",
                    Icon::Clock,
                    system(
                        Family::Plain,
                        probe::scry("(list [date=@da =duct])", "bx", "%$", "/debug/timers"),
                    ),
                )],
            ),
            (
                "Clay",
                vec![(
                    "Desks",
                    Icon::Disk,
                    system(
                        Family::Desks,
                        "=>  +  ^-  (map desk domo:clay)  %-  ~(gas by *(map desk domo:clay))  %+  turn  \
                         ~(tap in .^((set desk) %cd (scot %p our.bowl) %$ (scot %da now.bowl) /))  \
                         |=  =desk  [desk .^(domo:clay %cv (scot %p our.bowl) desk (scot %da now.bowl) /)]"
                            .into(),
                    ),
                )],
            ),
            (
                "Eyre",
                vec![
                    (
                        "Bindings",
                        Icon::Globe,
                        eyre("(list [=binding:eyre =duct =action:eyre])", "bindings"),
                    ),
                    (
                        "Cache",
                        Icon::Globe,
                        system(
                            Family::Cache,
                            probe::scry(
                                "(map url=@t [aeon=@ud val=(unit cache-entry:eyre)])",
                                "e",
                                "%cache",
                                "~",
                            ),
                        ),
                    ),
                    (
                        "Connections",
                        Icon::Globe,
                        eyre("(map duct outstanding-connection:eyre)", "connections"),
                    ),
                    (
                        "Authentication",
                        Icon::Globe,
                        eyre("authentication-state:eyre", "authentication-state"),
                    ),
                    ("Channels", Icon::Globe, eyre("channel-state:eyre", "channel-state")),
                ],
            ),
        ];
        self.sections = places
            .into_iter()
            .map(|(section, items)| {
                let ids = items
                    .into_iter()
                    .map(|(name, icon, what)| {
                        self.alloc(Node {
                            parent: None,
                            gen: 0,
                            fresh: 0,
                            name: name.into(),
                            detail: String::new(),
                            icon,
                            what,
                            kids: Kids::Unloaded,
                        })
                    })
                    .collect();
                (section, ids)
            })
            .collect();
        self.place = self.sections[0].1[0];
    }

    // ---- arena -----------------------------------------------------------

    fn alloc(&mut self, mut node: Node) -> NodeId {
        match self.free.pop() {
            Some(id) => {
                node.gen = self.nodes[id].gen + 1;
                self.nodes[id] = node;
                id
            }
            None => {
                self.nodes.push(node);
                self.nodes.len() - 1
            }
        }
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id]
    }

    fn value(&self, id: NodeId) -> Option<&ValueNode> {
        match &self.nodes[id].what {
            What::Value(v) => Some(v),
            _ => None,
        }
    }

    fn value_mut(&mut self, id: NodeId) -> Option<&mut ValueNode> {
        match &mut self.nodes[id].what {
            What::Value(v) => Some(v),
            _ => None,
        }
    }

    /// Release everything below a node.
    fn prune(&mut self, id: NodeId) {
        let mut stack = match std::mem::replace(&mut self.nodes[id].kids, Kids::Unloaded) {
            Kids::Loaded { ids, .. } => ids,
            _ => Vec::new(),
        };
        while let Some(child) = stack.pop() {
            let node = &mut self.nodes[child];
            if let Kids::Loaded { ids, .. } = std::mem::replace(&mut node.kids, Kids::Leaf) {
                stack.extend(ids);
            }
            if let What::Events {
                live: Some(live), ..
            } = &node.what
            {
                live.store(false, Ordering::Relaxed);
            }
            node.what = What::Gone;
            node.gen += 1;
            self.free.push(child);
        }
    }

    pub fn children(&self, id: NodeId) -> &[NodeId] {
        match &self.nodes[id].kids {
            Kids::Loaded { ids, .. } => ids,
            _ => &[],
        }
    }

    // ---- connection ------------------------------------------------------

    pub fn connect(&mut self, url: &str, code: &str, insecure: bool) {
        self.conn = Conn::Connecting;
        let _ = self.tx.send(Request::Connect {
            url: url.to_string(),
            code: code.to_string(),
            insecure,
        });
    }

    /// Stop listening to anything, before the program goes away. Waits a
    /// moment for the ship to be told, but not for long.
    pub fn shutdown(&mut self) {
        let mut listening = false;
        for node in &mut self.nodes {
            if let What::Events { live, .. } = &mut node.what {
                if let Some(alive) = live.take() {
                    alive.store(false, Ordering::Relaxed);
                    listening = true;
                }
            }
        }
        if !listening || self.tx.send(Request::HangUp).is_err() {
            return;
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
            match self.rx.recv_timeout(left) {
                Ok(Response::HungUp) | Err(_) => return,
                Ok(_) => {}
            }
        }
    }

    pub fn online(&self) -> bool {
        matches!(self.conn, Conn::Online { .. })
    }

    /// Drop everything read so far, so that what is read next is current.
    /// The types already learned are kept.
    pub fn forget(&mut self) {
        self.build_places();
    }

    pub fn disconnect(&mut self) {
        self.conn = Conn::Offline(None);
        self.build_places();
    }

    /// Whether anything is still being fetched.
    pub fn busy(&self) -> bool {
        self.flying.is_some()
            || !self.queue.is_empty()
            || self.walk.is_some()
            || self.sweep.is_some()
            || matches!(self.conn, Conn::Connecting)
    }

    pub fn loading(&self) -> bool {
        self.flying.is_some() || !self.queue.is_empty()
    }

    /// Whether what is in flight is a check nobody asked for by hand.
    pub fn polling(&self) -> bool {
        self.sweep.as_ref().is_some_and(|sweep| sweep.quiet)
    }

    /// Apply whatever the worker has finished. Returns whether anything changed.
    pub fn pump(&mut self) -> bool {
        let mut changed = false;
        while let Ok(response) = self.rx.try_recv() {
            self.absorb(response);
            changed = true;
        }
        changed
    }

    /// Like `pump`, but waits for the next answer.
    pub fn pump_wait(&mut self, timeout: Duration) -> bool {
        match self.rx.recv_timeout(timeout) {
            Ok(response) => {
                self.absorb(response);
                self.pump();
                true
            }
            Err(_) => false,
        }
    }

    fn absorb(&mut self, response: Response) {
        match response {
            Response::Connected(Ok((name, base))) => {
                self.build_places();
                self.capes.clear();
                self.conn = Conn::Online { name, base };
                let place = self.place;
                self.expand(place);
                self.record();
            }
            Response::Connected(Err(err)) => self.conn = Conn::Offline(Some(err)),
            Response::Probe { ticket, result } => {
                let Some(job) = self.flying.take_if(|job| job.ticket == ticket) else {
                    return;
                };
                self.requests += 1;
                let result = result.map(|(noun, cost)| {
                    self.last = Some(cost);
                    noun
                });
                self.finish(job, result);
            }
            Response::Poke { ticket, result } => {
                let Some(job) = self.flying.take_if(|job| job.ticket == ticket) else {
                    return;
                };
                self.finish(
                    job,
                    result.map(|()| Noun::Atom(crate::noun::Atom::from_u64(0))),
                );
            }
            Response::Event { node, gen, event } => self.on_event(node, gen, event),
            Response::HungUp => {}
        }
        self.dispatch();
        self.advance_walk();
        self.advance_sweep();
    }

    // ---- queue -----------------------------------------------------------

    fn enqueue(&mut self, node: NodeId, kind: JobKind, op: Option<Op>, send: Result<Wire, String>) {
        let send = match send {
            Ok(send) => send,
            Err(err) => {
                self.fail(node, &kind, err);
                return;
            }
        };
        self.ticket += 1;
        let job = Job {
            ticket: self.ticket,
            node,
            gen: self.nodes[node].gen,
            kind,
            op,
            send,
        };
        self.queue.push_back(job);
        self.dispatch();
    }

    fn probe(&mut self, node: NodeId, kind: JobKind, spec: &RootSpec, steps: &[Step], op: &Op) {
        self.ask(node, kind, spec, steps, op, None);
    }

    /// A probe that says what mug the answer had last time, so the ship can
    /// say it is the same instead of sending it.
    fn ask(
        &mut self,
        node: NodeId,
        kind: JobKind,
        spec: &RootSpec,
        steps: &[Step],
        op: &Op,
        known: Option<u64>,
    ) {
        let send = probe::source(&spec.expr, steps, op, known).map(|source| Wire::Probe {
            host: spec.host.clone(),
            source,
        });
        self.enqueue(node, kind, Some(op.clone()), send);
    }

    fn dispatch(&mut self) {
        if self.flying.is_some() || !self.online() {
            return;
        }
        let Some(job) = self.queue.pop_front() else {
            return;
        };
        let request = match &job.send {
            Wire::Probe { host, source } => Request::Probe {
                ticket: job.ticket,
                host: host.clone(),
                source: source.clone(),
            },
            Wire::Poke { app, mark, body } => Request::Poke {
                ticket: job.ticket,
                app: app.clone(),
                mark: mark.clone(),
                body: body.clone(),
            },
        };
        if self.tx.send(request).is_ok() {
            self.flying = Some(job);
        }
    }

    /// Forget queued work for columns that are no longer on screen.
    fn drop_unwanted(&mut self) {
        let mut dropped = Vec::new();
        let (place, path) = (self.place, self.path.clone());
        self.queue.retain(|job| {
            let keep = matches!(job.kind, JobKind::Poke { .. })
                || job.node == place
                || path.contains(&job.node);
            if !keep {
                dropped.push((job.node, job.gen));
            }
            keep
        });
        for (node, gen) in dropped {
            if self.nodes[node].gen != gen {
                continue;
            }
            match &mut self.nodes[node].kids {
                kids @ Kids::Loading => *kids = Kids::Unloaded,
                Kids::Loaded { loading_more, .. } => *loading_more = false,
                _ => {}
            }
            if let Some(blob) = self.value_mut(node).and_then(|v| v.blob.as_mut()) {
                blob.loading = false;
            }
        }
    }

    fn fail(&mut self, node: NodeId, kind: &JobKind, err: String) {
        match kind {
            JobKind::Poke { .. } => self.notice = Some((err, true)),
            JobKind::Check { round, .. } => {
                let Some(sweep) = self.sweep.as_ref().filter(|_| *round == self.round) else {
                    return;
                };
                let quiet = sweep.quiet;
                self.end_sweep(false);
                if quiet {
                    self.notice = Some((err, true));
                } else {
                    // What was open may not be there to ask about: start over.
                    self.reload(false);
                }
            }
            JobKind::Find { typed, .. } => {
                // A walk waiting on this key would ask again.
                self.walk = None;
                if *typed {
                    self.jumped = Some(false);
                }
                self.notice = Some((err, true));
            }
            JobKind::Bytes => {
                if let Some(blob) = self.value_mut(node).and_then(|v| v.blob.as_mut()) {
                    blob.loading = false;
                }
                self.notice = Some((err, true));
            }
            _ => match &mut self.nodes[node].kids {
                Kids::Loaded { loading_more, .. } => {
                    *loading_more = false;
                    self.notice = Some((err, true));
                }
                kids => *kids = Kids::Failed(err),
            },
        }
    }

    fn wanted(&self, node: NodeId) -> bool {
        node == self.place || self.path.contains(&node)
    }

    fn finish(&mut self, job: Job, result: Result<Noun, String>) {
        if matches!(job.kind, JobKind::Raw) {
            self.answers.insert(job.ticket, result);
            return;
        }
        let node = job.node;
        if self.nodes[node].gen != job.gen || matches!(self.nodes[node].what, What::Gone) {
            if matches!(job.kind, JobKind::Check { round, .. } if round == self.round) {
                // The check cannot go on without this answer.
                self.end_sweep(false);
            }
            return;
        }
        let noun = match result {
            Ok(noun) => noun,
            Err(err) => {
                if let JobKind::Root {
                    spec, link: false, ..
                } = &job.kind
                {
                    if let Some(other) = spec.fallback.clone() {
                        // Keep the one that works, so a reload asks once.
                        self.nodes[node].what = What::Root(other.clone());
                        self.load_root(node, other, false);
                        return;
                    }
                }
                self.fail(node, &job.kind, err);
                return;
            }
        };
        match job.kind {
            JobKind::Check { round, inner } => self.on_check(node, round, *inner, job.op, &noun),
            kind @ (JobKind::Apps | JobKind::Bytes | JobKind::Poke { .. }) => {
                self.deliver(node, kind, None, None, &noun)
            }
            // Everything else comes headed by its mug.
            kind => match noun.pair() {
                Some((mug, answer)) => self.deliver(node, kind, job.op, mug.as_u64(), answer),
                None => self.deliver(node, kind, None, None, &noun),
            },
        }
    }

    /// Put an answer into the tree. `sum` is the mug it came headed by.
    fn deliver(
        &mut self,
        node: NodeId,
        kind: JobKind,
        op: Option<Op>,
        sum: Option<u64>,
        noun: &Noun,
    ) {
        let chunk = match (&kind, op, sum) {
            (
                JobKind::Fields { .. }
                | JobKind::List { .. }
                | JobKind::Tree { .. }
                | JobKind::Find { .. },
                Some(op),
                Some(mug),
            ) => Some(Chunk {
                kind: kind.clone(),
                op,
                mug,
                round: self.round,
            }),
            _ => None,
        };
        // A later page and a row found by key add to what the column holds.
        let adds = chunk.is_some() && !first_page(&kind);
        let (mut chunks, strays) = match &mut self.nodes[node].kids {
            Kids::Loaded { chunks, strays, .. } if adds => (std::mem::take(chunks), *strays),
            _ => (Vec::new(), 0),
        };
        let outcome = match kind {
            JobKind::Apps => self.on_apps(node, noun),
            JobKind::Root { spec, link, reused } => {
                self.on_root(node, spec, link, reused, sum, noun)
            }
            JobKind::Fields { fields } => self.on_fields(node, fields, noun),
            JobKind::List { offset } => self.on_list(node, offset, noun),
            JobKind::Tree { first } => self.on_tree(node, first, noun),
            JobKind::Find { text, typed } => self.on_find(node, &text, typed, noun),
            JobKind::Bytes => self.on_bytes(node, noun),
            JobKind::Poke { done } => {
                self.notice = Some((done, false));
                if self.wanted(node) {
                    self.poll();
                }
                Ok(())
            }
            JobKind::Check { .. } => Err("a check inside a check".into()),
            JobKind::Raw => Err("an answer that was for someone waiting".into()),
        };
        if let Err(err) = outcome {
            self.nodes[node].kids = Kids::Failed(format!("unexpected answer from the ship: {err}"));
            return;
        }
        let (
            Some(chunk),
            Kids::Loaded {
                chunks: slot,
                strays: now,
                ..
            },
        ) = (chunk, &mut self.nodes[node].kids)
        else {
            return;
        };
        // A lookup adds a row only when the key was not already listed.
        if !matches!(chunk.kind, JobKind::Find { .. }) || *now > strays {
            chunks.push(chunk);
        }
        *slot = chunks;
    }

    /// The ship's word on something already loaded: 0 if it is as it was, or
    /// else the mug and the answer as they are now.
    fn on_check(&mut self, id: NodeId, round: u32, inner: JobKind, op: Option<Op>, noun: &Noun) {
        if round != self.round {
            return;
        }
        let Some(Sweep {
            at,
            stage:
                Stage::Asked {
                    left,
                    root,
                    differs,
                    fresh,
                },
            ..
        }) = &mut self.sweep
        else {
            return;
        };
        *left -= 1;
        if let Some((mug, answer)) = noun.pair() {
            *differs = true;
            *fresh = mug
                .as_u64()
                .zip(op)
                .map(|(mug, op)| (inner, op, mug, answer.clone()));
        }
        if *left > 0 {
            return;
        }
        let (at, root, differs, fresh) = (*at, *root, *differs, fresh.take());
        self.set_stage(if root { Stage::Column } else { Stage::Settle });
        if !differs {
            return;
        }
        if root {
            let typed = |kind: &JobKind, answer: &Noun| match kind {
                JobKind::Root {
                    reused: Some((held, _)),
                    ..
                } => answer.pair().and_then(|(mug, _)| mug.as_u64()) == Some(*held),
                _ => false,
            };
            match fresh {
                Some((kind, _, mug, answer)) if typed(&kind, &answer) => {
                    self.deliver(id, kind, None, Some(mug), &answer)
                }
                // A new type: nothing that is open can be trusted to fit it.
                _ => {
                    self.end_sweep(false);
                    self.reload(false);
                }
            }
            return;
        }
        let lone = matches!(&self.nodes[id].kids, Kids::Loaded { chunks, .. } if chunks.len() == 1);
        match fresh {
            Some((kind, op, mug, answer)) if lone && first_page(&kind) => {
                self.shelve(id);
                self.deliver(id, kind, Some(op), Some(mug), &answer);
            }
            // Pages past the first hang off rows that may have moved.
            _ => self.reload_column(id, at),
        }
    }

    // ---- loading ---------------------------------------------------------

    /// Load the contents of a node if they are not loaded yet.
    pub fn expand(&mut self, id: NodeId) {
        if !matches!(self.nodes[id].kids, Kids::Unloaded) || !self.online() {
            return;
        }
        match &self.nodes[id].what {
            What::Apps => {
                self.nodes[id].kids = Kids::Loading;
                let spec = RootSpec {
                    host: HOST.into(),
                    expr: "=>  +  %-  zing  %+  turn  \
                           ~(tap in .^((set desk) %cd (scot %p our.bowl) %$ (scot %da now.bowl) /))  \
                           |=  =desk  %+  turn  \
                           ~(tap in .^((set [dude:gall ?]) %ge (scot %p our.bowl) desk (scot %da now.bowl) /$))  \
                           |=  [=dude:gall running=?]  [dude desk running]"
                        .into(),
                    family: Family::Plain,
                    fallback: None,
                };
                self.probe(id, JobKind::Apps, &spec, &[], &Op::Whole);
            }
            What::Root(spec) => {
                let spec = spec.clone();
                self.load_root(id, spec, false);
            }
            What::Value(v) => match (&v.link, &v.linked) {
                (Some(link), None) => {
                    let link = link.clone();
                    self.load_root(id, link, true);
                }
                _ => self.expand_value(id),
            },
            What::Events { .. } => self.follow(id),
            _ => {}
        }
    }

    fn load_root(&mut self, id: NodeId, spec: Arc<RootSpec>, link: bool) {
        self.nodes[id].kids = Kids::Loading;
        let reused = self
            .capes
            .get(&(spec.host.clone(), spec.expr.clone()))
            .cloned();
        let op = match reused {
            Some(_) => Op::Reroot {
                budget: ROOT_BUDGET,
            },
            None => Op::Root {
                budget: ROOT_BUDGET,
            },
        };
        self.probe(
            id,
            JobKind::Root {
                spec: spec.clone(),
                link,
                reused,
            },
            &spec,
            &[],
            &op,
        );
    }

    fn on_root(
        &mut self,
        id: NodeId,
        spec: Arc<RootSpec>,
        link: bool,
        reused: Option<(u64, Arc<Cape>)>,
        sum: Option<u64>,
        noun: &Noun,
    ) -> Result<(), String> {
        let (mug, rest) = noun.pair().ok_or("root: not a cell")?;
        let mug = mug.as_u64().ok_or("root: bad mug")?;
        let key = (spec.host.clone(), spec.expr.clone());
        let (cape, value) = match reused {
            Some((old, cape)) if old == mug => (cape, rest),
            Some(_) => {
                // The type changed under us: fetch it again.
                self.capes.remove(&key);
                self.nodes[id].kids = Kids::Unloaded;
                self.load_root(id, spec, link);
                return Ok(());
            }
            None => {
                let (cape, value) = rest.pair().ok_or("root: no cape")?;
                (Arc::new(Cape::from_noun(cape)?), value)
            }
        };
        self.capes.insert(key, (mug, cape.clone()));
        let top = cape.top.clone();
        let info = Arc::new(RootInfo { spec, cape });
        let mut value = ValueNode::new(info, Vec::new(), top, P::from_noun(value), None);
        value.sum = sum;
        // What was here, when this is another look at a root already open.
        let before = match &self.nodes[id].what {
            What::Value(outer) if link => outer.linked.as_deref(),
            What::Value(old) if old.depth == 0 => Some(&**old),
            _ => None,
        };
        let differs = before.is_some_and(|old| !old.shows(&value));
        let keep = before.is_some_and(|old| old.fits(&value))
            && matches!(self.nodes[id].kids, Kids::Loaded { .. });
        if differs {
            self.mark(id);
        }
        if !keep {
            if let Some(at) = self.chain().iter().position(|&on| on == id) {
                self.rewalk_below(at);
            }
            self.prune(id);
        }
        let node = &mut self.nodes[id];
        if link {
            let What::Value(outer) = &mut node.what else {
                return Err("link: not a value".into());
            };
            let contents = value.has_contents();
            outer.linked = Some(Box::new(value));
            if !keep {
                node.kids = if contents { Kids::Unloaded } else { Kids::Leaf };
            }
        } else {
            node.detail = value.summary();
            if !keep {
                node.kids = if value.expandable() {
                    Kids::Unloaded
                } else {
                    Kids::Leaf
                };
            }
            node.what = What::Value(Box::new(value));
        }
        if self.wanted(id) {
            self.expand(id);
        }
        Ok(())
    }

    fn on_apps(&mut self, id: NodeId, noun: &Noun) -> Result<(), String> {
        let mut apps = Vec::new();
        for item in noun.list() {
            let (name, rest) = item.pair().ok_or("apps: bad row")?;
            let (desk, running) = rest.pair().ok_or("apps: bad row")?;
            apps.push((
                name.text().ok_or("apps: bad name")?,
                desk.text().ok_or("apps: bad desk")?,
                running.is_null(),
            ));
        }
        apps.sort();
        let mut ids = Vec::with_capacity(apps.len());
        for (name, desk, running) in apps {
            let app = self.alloc(Node {
                parent: Some(id),
                gen: 0,
                fresh: 0,
                name: name.clone(),
                detail: if running {
                    format!("%{desk}")
                } else {
                    format!("%{desk} · suspended")
                },
                icon: if running { Icon::App } else { Icon::AppOff },
                what: What::App { desk, running },
                kids: Kids::Leaf,
            });
            if running {
                let root = |host: &str, expr: String| {
                    What::Root(Arc::new(RootSpec {
                        host: host.into(),
                        expr,
                        family: Family::Plain,
                        fallback: None,
                    }))
                };
                let parts = vec![
                    ("State", Icon::Folder, root(&name, "-".into())),
                    (
                        "Subscriptions",
                        Icon::Link,
                        What::Root(subscriptions(&name)),
                    ),
                    (
                        "Events",
                        Icon::Pulse,
                        What::Events {
                            app: name.clone(),
                            live: None,
                            note: None,
                            feed: None,
                            seen: 0,
                        },
                    ),
                ];
                let kids = parts
                    .into_iter()
                    .map(|(part, icon, what)| {
                        self.alloc(Node {
                            parent: Some(app),
                            gen: 0,
                            fresh: 0,
                            name: part.into(),
                            detail: String::new(),
                            icon,
                            what,
                            kids: Kids::Unloaded,
                        })
                    })
                    .collect();
                self.nodes[app].kids = Kids::Loaded {
                    ids: kids,
                    total: None,
                    more: None,
                    loading_more: false,
                    strays: 0,
                    chunks: Vec::new(),
                };
            }
            ids.push(app);
        }
        let total = Some(ids.len() as u64);
        self.nodes[id].kids = Kids::Loaded {
            ids,
            total,
            more: None,
            loading_more: false,
            strays: 0,
            chunks: Vec::new(),
        };
        Ok(())
    }

    fn expand_value(&mut self, id: NodeId) {
        self.open(id, PAGE);
    }

    /// Load a value's column, with up to `limit` rows of a list or a tree.
    fn open(&mut self, id: NodeId, limit: u32) {
        let Some(outer) = self.value(id) else { return };
        let body = outer.body();
        let cape = body.root.cape.clone();
        let spec = body.root.spec.clone();
        let base = body.base();
        let whole = body.seen.value.complete();
        match body.kind {
            Kind::Tuple | Kind::Cell => {
                let fields = cape.fields(&body.seen);
                if whole {
                    let seeds = fields
                        .into_iter()
                        .map(|f| Seed {
                            p: body.seen.value.at(&f.axis),
                            step: Step::Ax(f.axis),
                            wine: f.wine,
                            count: None,
                            face: f.name,
                            key: None,
                            index: None,
                        })
                        .collect();
                    let ids = self.grow(id, seeds);
                    self.set_loaded(id, ids, None, None);
                } else {
                    let asks = fields
                        .iter()
                        .map(|f| FieldAsk {
                            axis: f.axis.clone(),
                            budget: FIELD_BUDGET,
                            count: static_count(&cape, &f.wine),
                        })
                        .collect();
                    self.nodes[id].kids = Kids::Loading;
                    self.probe(
                        id,
                        JobKind::Fields { fields },
                        &spec,
                        &base,
                        &Op::Fields(asks),
                    );
                }
            }
            Kind::List => {
                if whole {
                    let item = cape.item(&body.seen);
                    let seeds: Vec<Seed> = body
                        .seen
                        .value
                        .items()
                        .into_iter()
                        .enumerate()
                        .map(|(i, p)| Seed {
                            step: Step::Item(i as u64),
                            wine: item.clone(),
                            p: p.clone(),
                            count: None,
                            face: None,
                            key: None,
                            index: Some(i as u64),
                        })
                        .collect();
                    let total = seeds.len() as u64;
                    let ids = self.grow(id, seeds);
                    self.set_loaded(id, ids, Some(total), None);
                } else {
                    self.nodes[id].kids = Kids::Loading;
                    let op = Op::List {
                        offset: 0,
                        limit,
                        budget: ITEM_BUDGET,
                    };
                    self.probe(id, JobKind::List { offset: 0 }, &spec, &base, &op);
                }
            }
            Kind::Map | Kind::Set => {
                let node = cape.item(&body.seen);
                let entry = cape.entry(&node);
                if whole {
                    let seeds: Vec<Seed> = body
                        .seen
                        .value
                        .entries()
                        .into_iter()
                        .filter_map(|(axis, n)| tree_seed(&node, &entry, axis, n.clone()))
                        .collect();
                    let total = seeds.len() as u64;
                    let mut ids = self.grow(id, seeds);
                    self.sort_by_key(&mut ids);
                    self.set_loaded(id, ids, Some(total), None);
                } else {
                    self.nodes[id].kids = Kids::Loading;
                    let op = Op::Tree {
                        cursor: None,
                        limit,
                        descending: false,
                        pair: entry.is_some().then_some((KEY_BUDGET, VALUE_BUDGET)),
                        budget: ITEM_BUDGET,
                        count: true,
                    };
                    self.probe(id, JobKind::Tree { first: true }, &spec, &base, &op);
                }
            }
            _ => self.nodes[id].kids = Kids::Leaf,
        }
    }

    fn set_loaded(&mut self, id: NodeId, ids: Vec<NodeId>, total: Option<u64>, more: Option<More>) {
        self.nodes[id].kids = Kids::Loaded {
            ids,
            total,
            more,
            loading_more: false,
            strays: 0,
            chunks: Vec::new(),
        };
    }

    fn sort_by_key(&self, ids: &mut [NodeId]) {
        ids.sort_by(|&a, &b| match (self.value(a), self.value(b)) {
            (Some(a), Some(b)) => match (&a.key, &b.key) {
                (Some((_, ka)), Some((_, kb))) => compare(ka, kb),
                _ => compare(&a.seen.value, &b.seen.value),
            },
            _ => std::cmp::Ordering::Equal,
        });
    }

    /// Turn fetched values into rows under `parent`.
    fn grow(&mut self, parent: NodeId, seeds: Vec<Seed>) -> Vec<NodeId> {
        let Some(outer) = self.value(parent) else {
            return Vec::new();
        };
        let body = outer.body();
        let root = body.root.clone();
        let base = body.base();
        let tag = body.tag.clone();
        let parent_face = body.face.clone();
        let depth = body.depth;
        // The rows this column held before it was fetched again.
        let mut shelf = self.stale.remove(&parent);
        let mut ids = Vec::with_capacity(seeds.len());
        for seed in seeds {
            let mut steps = base.clone();
            steps.push(seed.step);
            let mut value = ValueNode::new(root.clone(), steps, seed.wine, seed.p, seed.count);
            value.face = seed.face.or_else(|| value.seen.face.clone());
            value.key = seed.key;
            value.tag = tag.clone();
            value.depth = depth + 1;
            apply_rules(&mut value, parent_face.as_deref());
            let (name, detail) = label(&value, seed.index);
            let icon = icon_for(&value);
            let kids = if value.expandable() {
                Kids::Unloaded
            } else {
                Kids::Leaf
            };
            let held = shelf.as_mut().and_then(|rows| {
                let at = rows.iter().position(|&row| self.nodes[row].name == name)?;
                Some(rows.swap_remove(at))
            });
            let id = match held {
                Some(id) => {
                    self.renew(id, value, name, detail, icon, kids);
                    id
                }
                None => {
                    let id = self.alloc(Node {
                        parent: Some(parent),
                        gen: 0,
                        fresh: 0,
                        name,
                        detail,
                        icon,
                        what: What::Value(Box::new(value)),
                        kids,
                    });
                    if shelf.is_some() {
                        self.mark(id);
                    }
                    id
                }
            };
            ids.push(id);
        }
        if let Some(shelf) = shelf {
            self.stale.insert(parent, shelf);
        }
        ids
    }

    /// Put what the ship now says into a row that was already listed, keeping
    /// what is open below it where that still fits.
    fn renew(
        &mut self,
        id: NodeId,
        value: ValueNode,
        name: String,
        detail: String,
        icon: Icon,
        kids: Kids,
    ) {
        let node = &self.nodes[id];
        let (same, fits) = match &node.what {
            What::Value(old) => (
                old.shows(&value) && node.detail == detail,
                old.linked.is_none() && old.fits(&value),
            ),
            _ => (false, false),
        };
        let keep = fits && matches!(node.kids, Kids::Loaded { .. } | Kids::Loading);
        if !keep {
            if let Some(at) = self.chain().iter().position(|&on| on == id) {
                self.rewalk_below(at);
            }
            self.prune(id);
        }
        if !same {
            self.mark(id);
        }
        let node = &mut self.nodes[id];
        if !keep {
            // Answers on their way were for the value that was here.
            node.gen += 1;
            node.kids = kids;
        }
        node.name = name;
        node.detail = detail;
        node.icon = icon;
        node.what = What::Value(Box::new(value));
    }

    fn mark(&mut self, id: NodeId) {
        if self.sweep.is_some() {
            self.nodes[id].fresh = self.round;
            self.tally += 1;
        }
    }

    /// Whether a refresh found this row new or different: the last one, or
    /// while watching, any of the last few seconds.
    pub fn changed(&self, id: NodeId) -> bool {
        let fresh = self.nodes[id].fresh;
        fresh != 0 && fresh >= self.floor
    }

    fn on_fields(&mut self, id: NodeId, fields: Vec<Field>, noun: &Noun) -> Result<(), String> {
        let answers = noun.list();
        if answers.len() != fields.len() {
            return Err("fields: wrong number of answers".into());
        }
        let cape = self
            .value(id)
            .ok_or("fields: not a value")?
            .body()
            .root
            .cape
            .clone();
        let mut seeds = Vec::with_capacity(fields.len());
        for (field, answer) in fields.into_iter().zip(answers) {
            let (p, count) = answer.pair().ok_or("fields: bad answer")?;
            let counted = static_count(&cape, &field.wine) != Count::None;
            seeds.push(Seed {
                step: Step::Ax(field.axis),
                wine: field.wine,
                p: P::from_noun(p),
                count: if counted { count.as_u64() } else { None },
                face: field.name,
                key: None,
                index: None,
            });
        }
        let ids = self.grow(id, seeds);
        self.set_loaded(id, ids, None, None);
        Ok(())
    }

    fn on_list(&mut self, id: NodeId, offset: u64, noun: &Noun) -> Result<(), String> {
        let (total, items) = noun.pair().ok_or("list: not a cell")?;
        let total = total.as_u64().ok_or("list: bad length")?;
        let item = {
            let body = self.value(id).ok_or("list: not a value")?.body();
            body.root.cape.item(&body.seen)
        };
        let seeds: Vec<Seed> = items
            .list()
            .into_iter()
            .enumerate()
            .map(|(i, p)| Seed {
                step: Step::Item(offset + i as u64),
                wine: item.clone(),
                p: P::from_noun(p),
                count: None,
                face: None,
                key: None,
                index: Some(offset + i as u64),
            })
            .collect();
        let fresh = self.grow(id, seeds);
        let mut ids = match std::mem::replace(&mut self.nodes[id].kids, Kids::Unloaded) {
            Kids::Loaded { ids, .. } if offset != 0 => ids,
            _ => Vec::new(),
        };
        ids.extend(fresh);
        let loaded = ids.len() as u64;
        let more = (loaded < total).then_some(More::List(loaded));
        self.set_count(id, total);
        self.set_loaded(id, ids, Some(total), more);
        Ok(())
    }

    fn on_tree(&mut self, id: NodeId, first: bool, noun: &Noun) -> Result<(), String> {
        let (size, rows) = noun.pair().ok_or("tree: not a cell")?;
        let (node, entry) = {
            let body = self.value(id).ok_or("tree: not a value")?.body();
            let node = body.root.cape.item(&body.seen);
            let entry = body.root.cape.entry(&node);
            (node, entry)
        };
        let mut seeds = Vec::new();
        let mut last = None;
        // The walk emits newest first.
        for row in rows.list().into_iter().rev() {
            let (axis, rest) = row.pair().ok_or("tree: bad row")?;
            let axis = axis
                .atom()
                .and_then(Axis::from_atom)
                .ok_or("tree: bad axis")?;
            last = Some(axis.clone());
            let item = match &entry {
                Some(_) => {
                    let (k, v) = rest.pair().ok_or("tree: bad pair")?;
                    P::Cell(Arc::new(P::from_noun(k)), Arc::new(P::from_noun(v)))
                }
                None => P::from_noun(rest),
            };
            seeds.extend(tree_seed(&node, &entry, axis, item));
        }
        let (mut ids, known, strays) =
            match std::mem::replace(&mut self.nodes[id].kids, Kids::Unloaded) {
                Kids::Loaded {
                    ids, total, strays, ..
                } if !first => (ids, total, strays),
                _ => (Vec::new(), None, 0),
            };
        // The walk comes to the rows that were found by key in its own time.
        seeds.retain(|seed| {
            !ids[..strays]
                .iter()
                .any(|&row| self.at_step(row, &seed.step))
        });
        let fresh = self.grow(id, seeds);
        let total = if first { size.as_u64() } else { known };
        let got_any = !fresh.is_empty();
        ids.extend(fresh);
        let loaded = ids.len() as u64;
        let complete = !got_any || total.is_some_and(|t| loaded >= t);
        let more = match (complete, last) {
            (false, Some(axis)) => Some(More::Tree(axis)),
            _ => None,
        };
        if more.is_none() && first {
            self.sort_by_key(&mut ids);
        }
        if let Some(total) = total {
            self.set_count(id, total);
        }
        self.set_loaded(id, ids, total, more);
        if let Kids::Loaded { strays: kept, .. } = &mut self.nodes[id].kids {
            *kept = strays;
        }
        Ok(())
    }

    fn at_step(&self, row: NodeId, step: &Step) -> bool {
        self.value(row)
            .is_some_and(|v| v.steps.last() == Some(step))
    }

    /// Whether rows under this node are entries with keys: a map's or a set's.
    pub fn keyed(&self, id: NodeId) -> bool {
        self.value(id)
            .is_some_and(|v| matches!(v.body().kind, Kind::Map | Kind::Set))
    }

    fn seeking(&self, id: NodeId) -> bool {
        self.flying
            .iter()
            .chain(&self.queue)
            .any(|job| job.node == id && matches!(job.kind, JobKind::Find { .. }))
    }

    /// Ask the ship for the entry of `id` with the key written as `text`.
    /// Returns whether a request went out.
    fn find(&mut self, id: NodeId, text: &str, typed: bool) -> bool {
        if !self.keyed(id) || !matches!(self.nodes[id].kids, Kids::Loaded { .. }) {
            return false;
        }
        let Some(body) = self.value(id).map(ValueNode::body) else {
            return false;
        };
        let cape = &body.root.cape;
        let node = cape.item(&body.seen);
        let entry = cape.entry(&node);
        let hint = key_hint(cape, entry.as_ref().map_or(&node, |(key, _)| key));
        let key = match key::read(text, hint) {
            Ok(key) => key,
            Err(err) => {
                if typed {
                    self.notice = Some((format!("That is not a key: {err}"), true));
                    self.jumped = Some(false);
                }
                return false;
            }
        };
        let op = Op::Find {
            key,
            pair: entry.is_some().then_some((KEY_BUDGET, VALUE_BUDGET)),
            budget: ITEM_BUDGET,
        };
        let (spec, base) = (body.root.spec.clone(), body.base());
        let kind = JobKind::Find {
            text: text.to_string(),
            typed,
        };
        self.probe(id, kind, &spec, &base, &op);
        true
    }

    fn on_find(&mut self, id: NodeId, text: &str, typed: bool, noun: &Noun) -> Result<(), String> {
        let walking = !typed
            && self.selected() == id
            && self
                .walk
                .as_ref()
                .and_then(|walk| walk.front())
                .map(String::as_str)
                == Some(text);
        let (node, entry) = {
            let body = self.value(id).ok_or("find: not a value")?.body();
            let node = body.root.cape.item(&body.seen);
            let entry = body.root.cape.entry(&node);
            (node, entry)
        };
        let Some((axis, rest)) = noun.pair() else {
            if typed {
                // Not finding something is an answer, not a failure.
                self.notice = Some(match (noun.as_u64(), &entry) {
                    (Some(1), _) => (format!("“{text}” could not be read as a key"), true),
                    (_, Some(_)) => (format!("No entry here has the key {text}"), false),
                    (_, None) => (format!("No item here is {text}"), false),
                });
                self.jumped = Some(false);
            } else if walking {
                self.walk = None;
            }
            return Ok(());
        };
        let axis = axis
            .atom()
            .and_then(Axis::from_atom)
            .ok_or("find: bad axis")?;
        let item = match &entry {
            Some(_) => {
                let (k, v) = rest.pair().ok_or("find: bad pair")?;
                P::Cell(Arc::new(P::from_noun(k)), Arc::new(P::from_noun(v)))
            }
            None => P::from_noun(rest),
        };
        let seed = tree_seed(&node, &entry, axis, item).ok_or("find: bad entry")?;
        let known = self
            .children(id)
            .iter()
            .copied()
            .find(|&row| self.at_step(row, &seed.step));
        let row = match known {
            Some(row) => row,
            None => {
                let row = *self.grow(id, vec![seed]).first().ok_or("find: no row")?;
                if let Kids::Loaded { ids, strays, .. } = &mut self.nodes[id].kids {
                    ids.insert(0, row);
                    *strays += 1;
                }
                row
            }
        };
        if typed {
            let col = match self.path.iter().position(|&at| at == id) {
                Some(at) => Some(at + 1),
                None => (self.place == id).then_some(0),
            };
            if let Some(col) = col {
                self.select(col, row);
                self.jumped = Some(true);
            }
        } else if walking {
            if let Some(walk) = &mut self.walk {
                walk.pop_front();
            }
            self.path.push(row);
            self.expand(row);
        }
        Ok(())
    }

    /// Select the entry in column `col` whose key is written as `text`,
    /// asking the ship for it if it is not among the rows loaded.
    pub fn jump(&mut self, col: usize, text: &str) {
        let (parent, text) = (self.column_parent(col), text.trim());
        if text.is_empty() || !self.keyed(parent) || self.seeking(parent) {
            return;
        }
        let named = self
            .children(parent)
            .iter()
            .copied()
            .find(|&row| self.nodes[row].title() == text);
        match named {
            Some(row) => {
                self.select(col, row);
                self.jumped = Some(true);
            }
            None => {
                self.find(parent, text, true);
            }
        }
    }

    fn set_count(&mut self, id: NodeId, total: u64) {
        let is_place = self.nodes[id].parent.is_none();
        let Some(value) = self.value_mut(id) else {
            return;
        };
        // A row that stands for another scry keeps describing its own value.
        let own = value.linked.is_none();
        let body = match value.linked.as_deref_mut() {
            Some(linked) => linked,
            None => value,
        };
        body.count = Some(total);
        let summary = body.summary();
        let node = &mut self.nodes[id];
        if own && (is_place || !node.detail.is_empty()) {
            node.detail = summary;
        }
    }

    /// Fetch the next page of a long list, map or set.
    pub fn load_more(&mut self, id: NodeId) {
        let Kids::Loaded {
            more: Some(more),
            loading_more,
            ..
        } = &mut self.nodes[id].kids
        else {
            return;
        };
        if *loading_more {
            return;
        }
        *loading_more = true;
        let (kind, op) = match more {
            More::List(offset) => (
                JobKind::List { offset: *offset },
                Op::List {
                    offset: *offset,
                    limit: PAGE,
                    budget: ITEM_BUDGET,
                },
            ),
            More::Tree(cursor) => (
                JobKind::Tree { first: false },
                Op::Tree {
                    cursor: Some(cursor.clone()),
                    limit: PAGE,
                    descending: false,
                    pair: None,
                    budget: ITEM_BUDGET,
                    count: false,
                },
            ),
        };
        let Some(body) = self.value(id).map(ValueNode::body) else {
            return;
        };
        let op = match op {
            Op::Tree {
                cursor,
                limit,
                descending,
                budget,
                count,
                ..
            } => {
                let node = body.root.cape.item(&body.seen);
                let pair = body
                    .root
                    .cape
                    .entry(&node)
                    .is_some()
                    .then_some((KEY_BUDGET, VALUE_BUDGET));
                Op::Tree {
                    cursor,
                    limit,
                    descending,
                    pair,
                    budget,
                    count,
                }
            }
            other => other,
        };
        let (spec, base) = (body.root.spec.clone(), body.base());
        self.probe(id, kind, &spec, &base, &op);
    }

    /// Fetch more of a large atom's bytes for the inspector.
    pub fn load_bytes(&mut self, id: NodeId) {
        let Some(value) = self.value_mut(id) else {
            return;
        };
        let P::Big { size, .. } = value.seen.value else {
            return;
        };
        let blob = value.blob.get_or_insert_with(Blob::default);
        if blob.loading || blob.bytes.len() as u64 >= size {
            return;
        }
        blob.loading = true;
        let op = Op::Bytes {
            offset: blob.bytes.len() as u64,
            len: BLOB_PAGE,
        };
        let (spec, base) = (value.root.spec.clone(), value.base());
        self.probe(id, JobKind::Bytes, &spec, &base, &op);
    }

    fn on_bytes(&mut self, id: NodeId, noun: &Noun) -> Result<(), String> {
        let bytes = noun.atom().ok_or("bytes: not an atom")?.0.clone();
        let value = self.value_mut(id).ok_or("bytes: not a value")?;
        let P::Big { size, .. } = value.seen.value else {
            return Ok(());
        };
        let blob = value.blob.get_or_insert_with(Blob::default);
        blob.loading = false;
        let want = (size - blob.bytes.len() as u64).min(BLOB_PAGE as u64) as usize;
        let start = blob.bytes.len();
        blob.bytes.extend_from_slice(&bytes);
        // An atom drops its high zero bytes; put back the ones inside the page.
        blob.bytes.resize(start + want, 0);
        Ok(())
    }

    // ---- events ----------------------------------------------------------

    fn follow(&mut self, id: NodeId) {
        let gen = self.nodes[id].gen;
        let What::Events {
            app,
            live,
            note,
            feed,
            seen,
        } = &mut self.nodes[id].what
        else {
            return;
        };
        let alive = Arc::new(AtomicBool::new(true));
        *live = Some(alive.clone());
        (*note, *feed, *seen) = (None, None, 0);
        let app = app.clone();
        self.nodes[id].kids = Kids::Loaded {
            ids: Vec::new(),
            total: None,
            more: None,
            loading_more: false,
            strays: 0,
            chunks: Vec::new(),
        };
        let _ = self.tx.send(Request::Follow {
            node: id,
            gen,
            app,
            alive,
        });
    }

    fn on_event(&mut self, id: NodeId, gen: u32, event: Result<(String, Noun), String>) {
        if id >= self.nodes.len() || self.nodes[id].gen != gen {
            return;
        }
        let What::Events {
            app,
            live,
            note,
            feed,
            seen,
        } = &mut self.nodes[id].what
        else {
            return;
        };
        let (mark, noun) = match event {
            Ok(fact) => fact,
            Err(err) => {
                *live = None;
                *note = Some(err);
                if self.selected() == id {
                    self.walk = None;
                }
                return;
            }
        };
        let plus = match mark.as_str() {
            "verb-event-plus" => true,
            "verb-event" => false,
            _ => return,
        };
        // Stopping takes effect here at once, and on the ship a moment later.
        if live.is_none() {
            return;
        }
        let root = feed
            .get_or_insert_with(|| {
                let (path, cape) = if plus {
                    ("/verb/events-plus", verb::event_plus())
                } else {
                    ("/verb/events", verb::event())
                };
                let spec = RootSpec {
                    host: app.clone(),
                    expr: path.into(),
                    family: Family::Event,
                    fallback: None,
                };
                Arc::new(RootInfo {
                    spec: Arc::new(spec),
                    cape: Arc::new(cape),
                })
            })
            .clone();
        *seen += 1;
        let number = *seen;
        let top = root.cape.top.clone();
        let value = ValueNode::new(root, Vec::new(), top, P::whole(&noun), None);
        let (name, detail) = event_label(&value);
        let kids = if value.expandable() {
            Kids::Unloaded
        } else {
            Kids::Leaf
        };
        let row = self.alloc(Node {
            parent: Some(id),
            gen: 0,
            fresh: 0,
            name: format!("{number:>4}  {name}"),
            detail,
            icon: Icon::Event,
            what: What::Value(Box::new(value)),
            kids,
        });
        let Kids::Loaded { ids, .. } = &mut self.nodes[id].kids else {
            return;
        };
        ids.push(row);
        // A busy agent would otherwise grow the log without end. The oldest
        // rows go first, except one that is being looked at.
        if ids.len() > MAX_EVENTS {
            if let Some(at) = ids.iter().position(|old| !self.path.contains(old)) {
                let old = ids.remove(at);
                self.prune(old);
                self.nodes[old].what = What::Gone;
                self.nodes[old].gen += 1;
                self.free.push(old);
            }
        }
        if self.walk.is_some() && self.selected() == id {
            self.advance_walk();
        }
    }

    // ---- navigation ------------------------------------------------------

    /// The node whose contents column `col` lists.
    pub fn column_parent(&self, col: usize) -> NodeId {
        if col == 0 {
            self.place
        } else {
            self.path[col - 1]
        }
    }

    /// How many columns there are to draw.
    pub fn columns(&self) -> usize {
        match self.path.last() {
            Some(&last) if matches!(self.nodes[last].kids, Kids::Leaf) => self.path.len(),
            _ => self.path.len() + 1,
        }
    }

    pub fn selected(&self) -> NodeId {
        self.path.last().copied().unwrap_or(self.place)
    }

    pub fn select_place(&mut self, id: NodeId) {
        self.end_sweep(false);
        self.place = id;
        self.path.clear();
        self.walk = None;
        self.drop_unwanted();
        self.expand(id);
        self.record();
    }

    /// Go on down from the selection, through the rows with these names.
    pub fn descend(&mut self, names: Vec<String>) {
        self.end_sweep(false);
        self.walk = Some(names.into());
        self.advance_walk();
    }

    /// Select a row in column `col`.
    pub fn select(&mut self, col: usize, id: NodeId) {
        self.end_sweep(false);
        self.path.truncate(col);
        self.path.push(id);
        self.walk = None;
        self.drop_unwanted();
        self.expand(id);
        if matches!(self.value(id).map(|v| &v.seen.value), Some(P::Big { .. })) {
            self.load_bytes(id);
        }
        self.record();
    }

    /// Deselect everything from column `col` on.
    pub fn truncate(&mut self, col: usize) {
        if self.path.len() > col {
            self.end_sweep(false);
            self.path.truncate(col);
            self.drop_unwanted();
            self.record();
        }
    }

    fn spot(&self) -> Spot {
        Spot {
            place: self.place,
            names: self
                .path
                .iter()
                .map(|&id| self.nodes[id].name.clone())
                .collect(),
        }
    }

    fn record(&mut self) {
        let spot = self.spot();
        if self.history.get(self.cursor) == Some(&spot) {
            return;
        }
        if !self.history.is_empty() {
            self.history.truncate(self.cursor + 1);
        }
        self.history.push(spot);
        self.cursor = self.history.len() - 1;
    }

    pub fn can_go_back(&self) -> bool {
        self.cursor > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.cursor + 1 < self.history.len()
    }

    pub fn back(&mut self) {
        if self.can_go_back() {
            self.cursor -= 1;
            let spot = self.history[self.cursor].clone();
            self.go(spot.place, spot.names);
        }
    }

    pub fn forward(&mut self) {
        if self.can_go_forward() {
            self.cursor += 1;
            let spot = self.history[self.cursor].clone();
            self.go(spot.place, spot.names);
        }
    }

    /// Walk to a place and then down through rows by name, loading as needed.
    pub fn go(&mut self, place: NodeId, names: Vec<String>) {
        self.end_sweep(false);
        self.place = place;
        self.path.clear();
        self.walk = Some(names.into());
        self.drop_unwanted();
        self.expand(place);
        self.advance_walk();
    }

    /// Find a sidebar place by name.
    pub fn place_named(&self, name: &str) -> Option<NodeId> {
        self.sections
            .iter()
            .flat_map(|(_, ids)| ids.iter().copied())
            .find(|&id| self.nodes[id].name.eq_ignore_ascii_case(name))
    }

    fn advance_walk(&mut self) {
        loop {
            let Some(name) = self.walk.as_ref().and_then(|w| w.front().cloned()) else {
                if self.walk.is_some() {
                    self.walk = None;
                    if let Some(&last) = self.path.last() {
                        if matches!(self.value(last).map(|v| &v.seen.value), Some(P::Big { .. })) {
                            self.load_bytes(last);
                        }
                    }
                }
                return;
            };
            let at = self.selected();
            match &self.nodes[at].kids {
                Kids::Loaded { ids, .. } => {
                    let found = ids
                        .iter()
                        .copied()
                        .find(|&child| self.nodes[child].name == name);
                    match found {
                        Some(child) => {
                            if let Some(walk) = &mut self.walk {
                                walk.pop_front();
                            }
                            self.path.push(child);
                            self.expand(child);
                        }
                        None => {
                            // More of a map is on the ship than is loaded, and
                            // the name may be the key of an entry out there.
                            let partly =
                                matches!(self.nodes[at].kids, Kids::Loaded { more: Some(_), .. });
                            if self.seeking(at) || (partly && self.find(at, &name, false)) {
                                return;
                            }
                            // A live log fills in as things happen, so the
                            // row may yet arrive.
                            if !matches!(self.nodes[at].what, What::Events { live: Some(_), .. }) {
                                self.walk = None;
                            }
                            return;
                        }
                    }
                }
                Kids::Unloaded => {
                    self.expand(at);
                    if matches!(self.nodes[at].kids, Kids::Unloaded) {
                        self.walk = None;
                    }
                    return;
                }
                Kids::Loading => return,
                Kids::Leaf | Kids::Failed(_) => {
                    self.walk = None;
                    return;
                }
            }
        }
    }

    fn is_source(&self, id: NodeId) -> bool {
        match &self.nodes[id].what {
            What::Apps | What::Root(_) | What::Events { .. } => true,
            What::Value(v) => {
                (v.depth == 0 && v.root.spec.family != Family::Event) || v.link.is_some()
            }
            _ => false,
        }
    }

    /// Reload the nearest thing above the selection that came from its own
    /// scry, and walk back to where we were. `types` also refetches the type.
    fn chain(&self) -> Vec<NodeId> {
        std::iter::once(self.place)
            .chain(self.path.iter().copied())
            .collect()
    }

    /// Bring what is on screen up to date. The ship is asked about each open
    /// column in turn, from the nearest root down, with the mug of what the
    /// column holds, and sends rows only where they are no longer the same.
    /// With `types`, everything is let go and fetched again instead.
    pub fn refresh(&mut self, types: bool) {
        self.begin(types, false);
    }

    /// The same, for a refresh nobody asked for by hand: it ends in silence.
    pub fn poll(&mut self) {
        self.begin(false, true);
    }

    fn begin(&mut self, types: bool, quiet: bool) {
        if !self.online() {
            return;
        }
        self.end_sweep(false);
        self.round += 1;
        self.tally = 0;
        // Marks made by hand last until the next refresh. Those of a watch
        // would be gone before they were seen, so they stay a while.
        if quiet {
            let now = Instant::now();
            self.recent.push_back((self.round, now));
            while self
                .recent
                .front()
                .is_some_and(|(_, began)| now.duration_since(*began) > LINGER)
            {
                self.recent.pop_front();
            }
        } else {
            self.recent.clear();
        }
        self.floor = self.recent.front().map_or(self.round, |(round, _)| *round);
        let chain = self.chain();
        let from = chain
            .iter()
            .rposition(|&id| self.is_source(id))
            .unwrap_or(0);
        let held = self
            .value(chain[from])
            .is_some_and(|v| v.body().sum.is_some());
        if types || !held {
            // Only a root that is open can be checked without disturbing it.
            if !quiet {
                self.reload(types);
            }
            return;
        }
        self.sweep = Some(Sweep {
            from,
            at: from,
            stage: Stage::Root,
            quiet,
        });
        self.advance_sweep();
    }

    fn set_stage(&mut self, stage: Stage) {
        if let Some(sweep) = &mut self.sweep {
            sweep.stage = stage;
        }
    }

    fn advance_sweep(&mut self) {
        loop {
            if self.sweep.is_none() {
                return;
            }
            if self.walk.is_some() {
                // Something had to be fetched again; come back to the
                // selection by name before going further down.
                self.advance_walk();
                if self.walk.is_some() {
                    return;
                }
            }
            let Some(sweep) = &self.sweep else { return };
            let (at, round) = (sweep.at, self.round);
            if matches!(sweep.stage, Stage::Asked { .. }) {
                return;
            }
            let (root, settled) = (
                matches!(sweep.stage, Stage::Root),
                matches!(sweep.stage, Stage::Settle),
            );
            let chain = self.chain();
            let Some(&id) = chain.get(at) else {
                self.end_sweep(true);
                return;
            };
            if root {
                let ask = self.value(id).and_then(|outer| {
                    let body = outer.body();
                    let spec = body.root.spec.clone();
                    let held = self
                        .capes
                        .get(&(spec.host.clone(), spec.expr.clone()))
                        .cloned()?;
                    Some((body.sum?, spec, outer.link.is_some(), held))
                });
                let Some((sum, spec, link, held)) = ask else {
                    self.end_sweep(false);
                    self.reload(false);
                    return;
                };
                self.set_stage(Stage::Asked {
                    left: 1,
                    root: true,
                    differs: false,
                    fresh: None,
                });
                let inner = JobKind::Root {
                    spec: spec.clone(),
                    link,
                    reused: Some(held),
                };
                let kind = JobKind::Check {
                    round,
                    inner: Box::new(inner),
                };
                let op = Op::Reroot {
                    budget: ROOT_BUDGET,
                };
                self.ask(id, kind, &spec, &[], &op, Some(sum));
                return;
            }
            if settled {
                match &self.nodes[id].kids {
                    Kids::Loading => return,
                    Kids::Loaded { ids, .. } => {
                        let Some(next) = chain.get(at + 1) else {
                            self.end_sweep(true);
                            return;
                        };
                        if !ids.contains(next) {
                            // The row we were in is not listed now.
                            self.rewalk_below(at);
                        }
                        if let Some(sweep) = &mut self.sweep {
                            sweep.at += 1;
                            sweep.stage = Stage::Column;
                        }
                    }
                    _ => {
                        self.end_sweep(true);
                        return;
                    }
                }
                continue;
            }
            match &self.nodes[id].kids {
                Kids::Loading => return,
                Kids::Leaf => {
                    self.end_sweep(true);
                    return;
                }
                Kids::Unloaded | Kids::Failed(_) => {
                    self.nodes[id].kids = Kids::Unloaded;
                    self.expand(id);
                    if matches!(self.nodes[id].kids, Kids::Unloaded) {
                        self.end_sweep(true);
                        return;
                    }
                    self.set_stage(Stage::Settle);
                }
                Kids::Loaded { chunks, .. } => {
                    let Some(body) = self.value(id).map(ValueNode::body) else {
                        self.end_sweep(true);
                        return;
                    };
                    if chunks.is_empty() {
                        // Read out of the value in hand, which may be
                        // another one now: read them out again.
                        self.shelve(id);
                        self.expand(id);
                        if !matches!(self.nodes[id].kids, Kids::Loaded { .. }) {
                            self.rewalk_below(at);
                        }
                        self.set_stage(Stage::Settle);
                    } else if chunks.iter().all(|chunk| chunk.round == round) {
                        self.set_stage(Stage::Settle);
                    } else if chunks.iter().filter(|chunk| paged(&chunk.kind)).count() > 1 {
                        // Asking about each page takes a request apiece.
                        // Fetched as one they are one to ask about, from
                        // here on.
                        self.reload_column(id, at);
                        self.set_stage(Stage::Settle);
                    } else {
                        let (spec, base) = (body.root.spec.clone(), body.base());
                        let asks: Vec<_> = chunks
                            .iter()
                            .map(|chunk| (chunk.kind.clone(), chunk.op.clone(), chunk.mug))
                            .collect();
                        self.set_stage(Stage::Asked {
                            left: asks.len(),
                            root: false,
                            differs: false,
                            fresh: None,
                        });
                        for (inner, op, mug) in asks {
                            if self.sweep.is_none() {
                                return;
                            }
                            let kind = JobKind::Check {
                                round,
                                inner: Box::new(inner),
                            };
                            self.ask(id, kind, &spec, &base, &op, Some(mug));
                        }
                        return;
                    }
                }
            }
        }
    }

    /// Set a column's rows aside, to be matched by name against what the ship
    /// sends next.
    fn shelve(&mut self, id: NodeId) {
        if let Kids::Loaded { ids, .. } =
            std::mem::replace(&mut self.nodes[id].kids, Kids::Unloaded)
        {
            self.stale.entry(id).or_default().extend(ids);
        }
    }

    /// Fetch a column again, as many rows as it holds in one request, and come
    /// back by name to the row that was selected in it.
    fn reload_column(&mut self, id: NodeId, at: usize) {
        let rows = match &self.nodes[id].kids {
            Kids::Loaded { ids, strays, .. } => ids.len() - strays,
            _ => 0,
        };
        self.rewalk_below(at);
        self.shelve(id);
        // A page on its way would land among rows it does not follow.
        self.nodes[id].gen += 1;
        self.queue
            .retain(|job| job.node != id || matches!(job.kind, JobKind::Poke { .. }));
        self.open(id, (rows as u32).clamp(PAGE, WIDE));
    }

    /// Deselect what is below column `at`, to be found again by name.
    fn rewalk_below(&mut self, at: usize) {
        if self.path.len() <= at {
            return;
        }
        let walk = self.walk.get_or_insert_with(VecDeque::new);
        for &id in self.path[at..].iter().rev() {
            walk.push_front(self.nodes[id].name.clone());
        }
        self.path.truncate(at);
    }

    /// Stop checking. Rows set aside and not listed again are let go, and so
    /// is whatever was open off the path, which the ship was not asked about.
    fn end_sweep(&mut self, finished: bool) {
        let Some(sweep) = self.sweep.take() else {
            return;
        };
        self.queue
            .retain(|job| !matches!(job.kind, JobKind::Check { .. }));
        let mut chain = self.chain();
        // Nothing below a row that is no longer listed can stay selected.
        for at in sweep.from..chain.len().saturating_sub(1) {
            if !self.children(chain[at]).contains(&chain[at + 1]) {
                self.path.truncate(at);
                chain.truncate(at + 1);
                break;
            }
        }
        let mut gone = 0;
        for (parent, rows) in std::mem::take(&mut self.stale) {
            if matches!(self.nodes[parent].kids, Kids::Loaded { more: None, .. }) {
                gone += rows.len();
            }
            for row in rows {
                self.discard(row);
            }
        }
        for &id in chain.iter().skip(sweep.from) {
            for child in self.children(id).to_vec() {
                if !chain.contains(&child) {
                    self.forget_below(child);
                }
            }
        }
        if let Some(&last) = self.path.last() {
            let unread = self
                .value(last)
                .is_some_and(|v| matches!(v.seen.value, P::Big { .. }) && v.blob.is_none());
            if unread {
                self.load_bytes(last);
            }
        }
        if finished && !sweep.quiet {
            let changed = plural(self.tally as u64, "row");
            let text = match (self.tally, gone) {
                (0, 0) => "Nothing changed".to_string(),
                (_, 0) => format!("{changed} changed"),
                (0, _) => format!("{} gone", plural(gone as u64, "row")),
                _ => format!("{changed} changed, {gone} gone"),
            };
            self.notice = Some((text, false));
        }
    }

    /// Let a row go, with everything below it.
    fn discard(&mut self, id: NodeId) {
        if matches!(self.nodes[id].what, What::Gone) {
            return;
        }
        self.prune(id);
        let node = &mut self.nodes[id];
        node.kids = Kids::Leaf;
        node.what = What::Gone;
        node.gen += 1;
        self.free.push(id);
    }

    /// Let go of what is open below a row, to be fetched when it is opened.
    fn forget_below(&mut self, id: NodeId) {
        if !matches!(self.nodes[id].kids, Kids::Loaded { .. } | Kids::Failed(_)) {
            return;
        }
        self.prune(id);
        let node = &mut self.nodes[id];
        node.gen += 1;
        if let What::Value(v) = &mut node.what {
            v.linked = None;
        }
    }

    /// Let go of everything below the nearest root and fetch it again.
    fn reload(&mut self, types: bool) {
        self.end_sweep(false);
        let chain = self.chain();
        let at = chain
            .iter()
            .rposition(|&id| self.is_source(id))
            .unwrap_or(0);
        let source = chain[at];
        // Restarting a log empties it, so there is nothing below it to return to.
        let below = if matches!(self.nodes[source].what, What::Events { .. }) {
            &[]
        } else {
            &chain[at + 1..]
        };
        let names = below
            .iter()
            .map(|&id| self.nodes[id].name.clone())
            .collect();
        self.path.truncate(at);
        self.reset(source, types);
        self.walk = Some(names);
        self.drop_unwanted();
        self.expand(source);
        self.advance_walk();
    }

    fn reset(&mut self, id: NodeId, types: bool) {
        self.end_sweep(false);
        self.prune(id);
        let node = &mut self.nodes[id];
        // Answers already on their way for this node are now stale.
        node.gen += 1;
        let mut forget = None;
        match &mut node.what {
            What::Value(v) if v.link.is_some() => {
                forget = v.link.clone();
                v.linked = None;
            }
            What::Value(v) if v.depth == 0 => {
                let spec = v.root.spec.clone();
                forget = Some(spec.clone());
                node.what = What::Root(spec);
            }
            What::Root(spec) => forget = Some(spec.clone()),
            What::Events { live, .. } => {
                if let Some(alive) = live.take() {
                    alive.store(false, Ordering::Relaxed);
                }
            }
            _ => {}
        }
        node.kids = Kids::Unloaded;
        if let (true, Some(spec)) = (types, forget) {
            self.capes.remove(&(spec.host.clone(), spec.expr.clone()));
        }
        if self.flying.as_ref().is_some_and(|job| job.node == id) {
            // Let the answer arrive and be ignored; the queue moves on after it.
        }
        self.queue
            .retain(|job| job.node != id || matches!(job.kind, JobKind::Poke { .. }));
    }

    /// Evaluate a Hoon expression against an app's state and browse the result.
    pub fn run_query(&mut self, app: NodeId, expr: &str) {
        let expr = expr.trim();
        if expr.is_empty() || !matches!(self.nodes[app].what, What::App { running: true, .. }) {
            return;
        }
        let name: String = aura::one_line(expr).chars().take(60).collect();
        let existing = self
            .children(app)
            .iter()
            .copied()
            .find(|&c| self.nodes[c].name == name);
        let node = match existing {
            Some(node) => {
                self.reset(node, true);
                node
            }
            None => {
                let spec = Arc::new(RootSpec {
                    host: self.nodes[app].name.clone(),
                    expr: expr.to_string(),
                    family: Family::Plain,
                    fallback: None,
                });
                let node = self.alloc(Node {
                    parent: Some(app),
                    gen: 0,
                    fresh: 0,
                    name,
                    detail: "query".into(),
                    icon: Icon::Query,
                    what: What::Root(spec),
                    kids: Kids::Unloaded,
                });
                if let Kids::Loaded { ids, .. } = &mut self.nodes[app].kids {
                    ids.push(node);
                }
                node
            }
        };
        if let Some(col) = self.path.iter().position(|&id| id == app) {
            self.select(col + 1, node);
        }
    }

    /// Carry out the action a node offers.
    pub fn act(&mut self, id: NodeId) {
        let Some(action) = self.value(id).and_then(|v| v.action.clone()) else {
            return;
        };
        let (app, mark, body, done) = match action {
            Action::KillThread(tid) => (
                "spider",
                "spider-stop",
                json!({"tid": tid, "nice": false}),
                format!("Killed thread {tid}"),
            ),
            Action::ClearCache(url) => (
                "dbug",
                "json",
                json!({"clear-eyre-cache": {"url": url}}),
                format!("Cleared the cache entry for {url}"),
            ),
        };
        self.enqueue(
            id,
            JobKind::Poke { done },
            None,
            Ok(Wire::Poke {
                app: app.into(),
                mark: mark.into(),
                body,
            }),
        );
    }

    /// Stop or restart the event log of an app.
    pub fn toggle_events(&mut self, id: NodeId) {
        let What::Events { live, note, .. } = &mut self.nodes[id].what else {
            return;
        };
        match live.take() {
            Some(alive) => alive.store(false, Ordering::Relaxed),
            None => {
                *note = None;
                self.prune(id);
                self.nodes[id].gen += 1;
                self.follow(id);
            }
        }
    }

    // ---- documentation ---------------------------------------------------

    /// Where docs.urbit.org explains the selection, most specific first.
    ///
    /// Each node on the way down may name a topic of its own; the reader is
    /// shown the deepest one the documentation really has.
    pub fn topics(&self) -> Vec<Topic> {
        let chain: Vec<NodeId> = std::iter::once(self.place)
            .chain(self.path.iter().copied())
            .collect();
        let place = self.nodes[self.place].name.as_str();
        let mut realm = Realm::Other;
        let mut cause = None;
        let mut levels: Vec<Vec<Topic>> = Vec::new();
        for (i, &id) in chain.iter().enumerate() {
            let node = &self.nodes[id];
            let mut here = Vec::new();
            if i == 0 {
                (realm, here) = place_topics(place);
            } else if matches!(self.nodes[chain[i - 1]].what, What::App { .. }) {
                (realm, here) = match (&node.what, node.name.as_str()) {
                    (What::Events { .. }, _) => {
                        (Realm::Events, vec![Topic::section(GALL_TYPES, "formagent")])
                    }
                    (_, "State") => (
                        Realm::State,
                        vec![Topic::section(LIFECYCLE, "versioned-state-type")],
                    ),
                    (_, "Subscriptions") => (Realm::Subs, vec![Topic::page(SUBSCRIPTIONS)]),
                    // Anything else under an app is the answer to a query.
                    _ => (Realm::State, vec![Topic::page(DBUG)]),
                };
            } else if let What::App { .. } = node.what {
                here.push(Topic::page(AGENT));
            } else if let What::Value(value) = &node.what {
                let face = value.face.as_deref();
                if realm == Realm::Events {
                    if value.depth == 0 {
                        // The row is named for the arm that ran.
                        cause = node
                            .title()
                            .split_whitespace()
                            .nth(1)
                            .map(|arm| format!("+{arm}"));
                    }
                    if let (true, Some(arm)) = (value.depth == 0 || face == Some("cause"), &cause) {
                        here.push(Topic::section(GALL_TYPES, arm));
                    }
                }
                if matches!(
                    value.link.as_deref(),
                    Some(RootSpec {
                        family: Family::Yaki(_),
                        ..
                    })
                ) {
                    realm = Realm::Commit;
                    here.push(Topic::section(CLAY_TYPES, "yaki"));
                }
                if let (Some(face), Some(types)) = (face, realm.types()) {
                    match alias(realm, face) {
                        Some(name) => here.push(Topic::section(types, name)),
                        // By convention a field is named for its type.
                        None if face.len() > 1 => here.push(Topic::section(types, face)),
                        None => {}
                    }
                }
                match (realm, i) {
                    (Realm::Ames, 1) if place == "Peers" => {
                        let known = value.render(16) == "%known";
                        let state = if known { "peer-state" } else { "alien-agenda" };
                        here.push(Topic::section(AMES_TYPES, state));
                        here.push(Topic::section(AMES_TYPES, "ship-state"));
                    }
                    (Realm::Clay, 1) => here.push(Topic::section(CLAY_TYPES, "domo")),
                    (Realm::Behn, 1) => here.push(Topic::section(BEHN_SCRY, "debugtimers")),
                    _ => {}
                }
            }
            levels.push(here);
        }
        let mut topics = Vec::new();
        for topic in levels.into_iter().rev().flatten() {
            if !topics.contains(&topic) {
                topics.push(topic);
            }
        }
        topics
    }

    // ---- description -----------------------------------------------------

    pub fn status(&self, id: NodeId) -> String {
        match &self.nodes[id].kids {
            Kids::Loaded { ids, total, .. } => match total {
                Some(total) if *total != ids.len() as u64 => {
                    format!(
                        "{} of {}",
                        grouped(ids.len() as u64),
                        plural(*total, "item")
                    )
                }
                _ => plural(ids.len() as u64, "item"),
            },
            Kids::Loading => "Loading…".into(),
            Kids::Failed(_) => "Could not load".into(),
            _ => String::new(),
        }
    }

    pub fn info(&self, id: NodeId) -> Info {
        let node = &self.nodes[id];
        let mut info = Info {
            title: node.title().to_string(),
            icon: Some(node.icon),
            ..Info::default()
        };
        if let Kids::Failed(err) = &node.kids {
            info.error = Some(err.clone());
        }
        match &node.what {
            What::Apps => {
                info.subtitle = "Gall agents".into();
                info.rows.push(("Contains".into(), self.status(id)));
            }
            What::App { desk, running } => {
                info.subtitle = if *running {
                    "Agent".into()
                } else {
                    "Agent — suspended".into()
                };
                info.rows.push(("Desk".into(), format!("%{desk}")));
                info.rows.push((
                    "Status".into(),
                    if *running {
                        "Running".into()
                    } else {
                        "Suspended".into()
                    },
                ));
                if *running {
                    info.query_app = Some(node.name.clone());
                }
            }
            What::Root(spec) => {
                info.subtitle = "Not loaded yet".into();
                info.rows.push(("Source".into(), source_line(spec)));
            }
            What::Events {
                app,
                live,
                note,
                feed,
                seen,
            } => {
                info.subtitle = "Event log".into();
                info.rows.push(("Agent".into(), format!("%{app}")));
                info.rows.push((
                    "Status".into(),
                    if live.is_some() {
                        "Listening".into()
                    } else {
                        "Stopped".into()
                    },
                ));
                if let Some(feed) = feed {
                    info.rows.push(("Path".into(), feed.spec.expr.clone()));
                }
                info.rows.push(("Events".into(), grouped(*seen)));
                info.error = info.error.or_else(|| note.clone());
            }
            What::Value(value) => self.value_info(id, value, &mut info),
            What::Gone => {}
        }
        info
    }

    fn value_info(&self, id: NodeId, outer: &ValueNode, info: &mut Info) {
        let body = outer.body();
        let cape = body.cape();
        let aura_name = cape.aura(&body.seen);
        info.subtitle = match body.kind {
            Kind::Atom if !aura_name.is_empty() => format!("Atom @{aura_name}"),
            Kind::Map => match body.count {
                Some(n) => format!("Map — {}", plural(n, "entry")),
                None => "Map".into(),
            },
            Kind::List | Kind::Set => match body.count {
                Some(n) => format!("{} — {}", body.kind.label(), plural(n, "item")),
                None => body.kind.label().into(),
            },
            Kind::Tuple => {
                format!(
                    "Tuple — {}",
                    plural(cape.fields(&body.seen).len() as u64, "field")
                )
            }
            kind => kind.label().into(),
        };
        if let Some((wine, key)) = &outer.key {
            info.rows
                .push(("Key".into(), render_key(outer.cape(), wine, key, 400)));
        }
        if outer.linked.is_some() || outer.link.is_some() {
            info.rows.push(("Value".into(), outer.render(200)));
        }
        info.rows
            .push(("Type".into(), cape.describe(&body.wine, 3)));
        match &body.seen.value {
            P::Atom(a) => {
                info.rows
                    .push(("Size".into(), byte_size(a.byte_len() as u64)));
                if a.byte_len() <= 16 {
                    let (dec, hex) = (aura::fmt("ud", a), aura::fmt("ux", a));
                    let shown = body.render(200);
                    if shown != dec {
                        info.rows.push(("Decimal".into(), dec));
                    }
                    if shown != hex && !a.is_zero() {
                        info.rows.push(("Hex".into(), hex));
                    }
                }
            }
            P::Big { size, .. } => info.rows.push(("Size".into(), byte_size(*size))),
            _ => {}
        }
        let mut place = Vec::new();
        let mut at = Some(id);
        while let Some(node) = at {
            place.push(self.nodes[node].title().to_string());
            let is_root = self.value(node).is_some_and(|v| v.depth == 0);
            at = if is_root {
                None
            } else {
                self.nodes[node].parent
            };
        }
        place.reverse();
        info.rows.push(("Where".into(), place.join(" › ")));
        info.rows
            .push(("Source".into(), source_line(&body.root.spec)));

        // Text gets shown as text; everything else the way Hoon would print it.
        match (&body.seen.value, &body.blob) {
            (P::Big { size, .. }, Some(blob)) if !blob.bytes.is_empty() => {
                let texty = aura::is_text(aura_name) || aura::looks_like_text(&blob.bytes);
                info.preview_is_text = texty;
                info.preview = Some(if texty {
                    String::from_utf8_lossy(&blob.bytes).into_owned()
                } else {
                    hexdump(&blob.bytes)
                });
                let have = blob.bytes.len() as u64;
                if have < *size {
                    info.more_bytes = Some(if blob.loading {
                        "Loading…".into()
                    } else {
                        format!("Load more ({} of {})", byte_size(have), byte_size(*size))
                    });
                }
            }
            _ => match cape.text(&body.seen) {
                Some((text, cut)) if body.kind != Kind::Path => {
                    info.preview_is_text = true;
                    info.preview = Some(if cut { format!("{text}…") } else { text });
                }
                _ => info.preview = Some(body.render(6_000)),
            },
        }
        info.copy = info.preview.clone();
        info.action = outer.action.clone();
    }

    /// The selection as text for the assistant: where it is, the rows around
    /// it and what the inspector says. A name ends at the tab that follows
    /// it. `rows` bounds each listing and `preview` the selected value.
    pub fn brief(&self, rows: usize, preview: usize) -> String {
        let mut out = format!("Location: {}\n", self.location().join(" › "));
        for col in 0..self.columns() {
            let parent = self.column_parent(col);
            let chosen = self.path.get(col).copied();
            out.push_str(&format!(
                "[{}] {}",
                self.nodes[parent].title(),
                self.status(parent)
            ));
            // Only the column the selection is in, and the one under it, are
            // worth their length.
            if col + 1 < self.path.len() {
                if let Some(chosen) = chosen {
                    out.push_str(&format!("; selected: {}", self.nodes[chosen].title()));
                }
                out.push('\n');
                continue;
            }
            out.push('\n');
            match &self.nodes[parent].kids {
                Kids::Failed(err) => out.push_str(&format!("  ! {err}\n")),
                Kids::Loaded { ids, more, .. } => {
                    // Keep the selected row in sight however long the list.
                    let at = chosen.and_then(|id| ids.iter().position(|&row| row == id));
                    let from = at.map_or(0, |at| at.saturating_sub(rows / 2));
                    let from = from.min(ids.len().saturating_sub(rows));
                    if from > 0 {
                        out.push_str(&format!("  … {from} rows before these\n"));
                    }
                    for &id in ids.iter().skip(from).take(rows) {
                        let node = &self.nodes[id];
                        let mark = if chosen == Some(id) { '>' } else { ' ' };
                        out.push_str(&format!("{mark} {}\t{}\n", node.title(), node.detail));
                    }
                    let after = ids.len().saturating_sub(from + rows);
                    if after > 0 {
                        out.push_str(&format!("  … {after} more rows loaded\n"));
                    }
                    if more.is_some() {
                        out.push_str("  … more rows on the ship, not loaded\n");
                    }
                }
                _ => {}
            }
        }
        let info = self.info(self.selected());
        out.push_str(&format!("Selected: {} ({})\n", info.title, info.subtitle));
        for (key, value) in &info.rows {
            out.push_str(&format!("  {key}: {value}\n"));
        }
        if let Some(value) = &info.preview {
            let short: String = value.chars().take(preview).collect();
            let cut = if short.len() < value.len() { "…" } else { "" };
            out.push_str(&format!("  Value: {short}{cut}\n"));
        }
        if let Some(err) = &info.error {
            out.push_str(&format!("  ! {err}\n"));
        }
        out
    }

    /// The names of the place and of each selected row under it.
    pub fn location(&self) -> Vec<String> {
        std::iter::once(self.place)
            .chain(self.path.iter().copied())
            .map(|id| self.nodes[id].title().to_string())
            .collect()
    }

    /// The columns and inspector as plain text, for checking without a window.
    pub fn dump(&self) -> String {
        let mut out = String::new();
        for col in 0..self.columns() {
            let parent = self.column_parent(col);
            out.push_str(&format!(
                "── {} ({})\n",
                self.nodes[parent].name,
                self.status(parent)
            ));
            match &self.nodes[parent].kids {
                Kids::Failed(err) => out.push_str(&format!("   ! {err}\n")),
                Kids::Loaded { ids, more, .. } => {
                    for &id in ids.iter().take(40) {
                        let node = &self.nodes[id];
                        let mark = if self.path.get(col) == Some(&id) {
                            '>'
                        } else {
                            ' '
                        };
                        let arrow = if matches!(node.kids, Kids::Leaf) {
                            ' '
                        } else {
                            '›'
                        };
                        let changed = if self.changed(id) {
                            "  ● changed"
                        } else {
                            ""
                        };
                        out.push_str(&format!(
                            " {mark} {:<28} {} {arrow}{changed}\n",
                            node.name, node.detail
                        ));
                    }
                    if ids.len() > 40 {
                        out.push_str(&format!("   … {} more rows loaded\n", ids.len() - 40));
                    }
                    if more.is_some() {
                        out.push_str("   [load more]\n");
                    }
                }
                _ => {}
            }
        }
        let info = self.info(self.selected());
        out.push_str(&format!("══ {} — {}\n", info.title, info.subtitle));
        for (key, value) in &info.rows {
            out.push_str(&format!("   {key:<9} {value}\n"));
        }
        if let Some(preview) = &info.preview {
            let short: String = preview.chars().take(600).collect();
            out.push_str(&format!("   {short}\n"));
        }
        if let Some(err) = &info.error {
            out.push_str(&format!("   ! {err}\n"));
        }
        if let Some(cost) = &self.last {
            out.push_str(&format!(
                "   last request: {} ms, {} B out, {} B in; {} requests so far\n",
                cost.millis, cost.sent, cost.received, self.requests
            ));
        }
        out
    }
}

fn source_line(spec: &RootSpec) -> String {
    let expr = aura::one_line(&spec.expr);
    let expr = expr.strip_prefix("=>  +  ").unwrap_or(&expr);
    match (spec.host.as_str(), expr) {
        (host, path) if spec.family == Family::Event => format!("{path} on %{host}"),
        (host, "-") => format!("state of %{host}"),
        (HOST, expr) => expr.to_string(),
        (host, expr) => format!("{expr} (against %{host})"),
    }
}

fn hexdump(bytes: &[u8]) -> String {
    let mut out = String::new();
    for (i, row) in bytes.chunks(16).enumerate() {
        out.push_str(&format!("{:06x}  ", i * 16));
        for byte in row {
            out.push_str(&format!("{byte:02x} "));
        }
        out.push('\n');
    }
    out
}

/// A row for one node of a map or set.
fn tree_seed(
    node: &Arc<Wine>,
    entry: &Option<(Arc<Wine>, Arc<Wine>)>,
    axis: Axis,
    item: P,
) -> Option<Seed> {
    match entry {
        Some((key_wine, value_wine)) => {
            let (key, value) = item.pair()?;
            Some(Seed {
                step: Step::Ax(axis.head().tail()),
                wine: value_wine.clone(),
                p: value.clone(),
                count: None,
                face: None,
                key: Some((key_wine.clone(), key.clone())),
                index: None,
            })
        }
        None => Some(Seed {
            step: Step::Ax(axis.head()),
            wine: node.clone(),
            p: item,
            count: None,
            face: None,
            key: None,
            index: None,
        }),
    }
}

/// What a key's type says about how it may be typed.
fn key_hint(cape: &Cape, wine: &Wine) -> Hint {
    let mut wine = wine;
    for _ in 0..16 {
        match wine {
            Wine::Face(_, w) | Wine::Name(w) => wine = w,
            Wine::Stop(n) => match cape.stops.get(n) {
                Some(w) => wine = w,
                None => return Hint::None,
            },
            Wine::Mato(a) if aura::is_text(a) => return Hint::Text,
            Wine::Mato(a) if aura::root(a) == "p" => return Hint::Ship,
            _ => return Hint::None,
        }
    }
    Hint::None
}

/// Whether a field's type alone says it is a list or a tree worth counting.
fn static_count(cape: &Cape, wine: &Wine) -> Count {
    let mut wine = wine;
    for _ in 0..16 {
        match wine {
            Wine::Face(_, w) | Wine::Name(w) => wine = w,
            Wine::Stop(n) => match cape.stops.get(n) {
                Some(w) => wine = w,
                None => return Count::None,
            },
            Wine::List(_) | Wine::Wall | Wine::Wool => return Count::List,
            Wine::Tree(_) => return Count::Tree,
            _ => return Count::None,
        }
    }
    Count::None
}

fn label(value: &ValueNode, index: Option<u64>) -> (String, String) {
    let clip = |text: String, limit: usize| -> String {
        if text.chars().count() <= limit {
            text
        } else {
            let mut short: String = text.chars().take(limit).collect();
            short.push('…');
            short
        }
    };
    if let Some((wine, key)) = &value.key {
        return (
            clip(render_key(value.cape(), wine, key, 120), 120),
            value.summary(),
        );
    }
    if let Some(index) = index {
        // A thread is known by its name, not by where it sits in the list.
        if value.root.spec.family == Family::Threads && value.depth == 1 {
            return (value.render(160), String::new());
        }
        return (index.to_string(), value.summary());
    }
    if let Some(face) = &value.face {
        return (face.clone(), value.summary());
    }
    if value.kind.is_container() {
        let sketch = clip(value.cape().describe(&value.seen.wine, 2), 40);
        (sketch, value.summary())
    } else {
        (clip(value.render(120), 120), String::new())
    }
}

/// A map key on one line, without the face its type may give it.
fn render_key(cape: &Cape, wine: &Arc<Wine>, key: &P, limit: usize) -> String {
    let seen = cape.see(wine, key);
    if seen.axis.is_root() {
        cape.render(&seen.wine, &seen.value, limit)
    } else {
        cape.render(wine, key, limit)
    }
}

fn icon_for(value: &ValueNode) -> Icon {
    if value.link.is_some() {
        return Icon::Link;
    }
    if matches!(value.action, Some(Action::KillThread(_))) {
        return Icon::Threads;
    }
    match value.kind {
        Kind::Tuple | Kind::Cell => Icon::Folder,
        Kind::List => Icon::List,
        Kind::Map => Icon::Map,
        Kind::Set => Icon::Set,
        Kind::Text | Kind::Path => Icon::Text,
        Kind::Atom if aura::is_text(value.cape().aura(&value.seen)) => Icon::Text,
        _ => Icon::Doc,
    }
}

/// Attach the links and actions that a root's family gives its values.
fn apply_rules(value: &mut ValueNode, parent_face: Option<&str>) {
    let system = |family: Family, expr: String| {
        Some(Arc::new(RootSpec {
            host: HOST.into(),
            expr,
            family,
            fallback: None,
        }))
    };
    let key_atom = match &value.key {
        Some((_, P::Atom(atom))) => Some(atom.clone()),
        _ => None,
    };
    let family = value.root.spec.family.clone();
    match family {
        Family::Threads if value.depth == 1 => {
            let tid = value.seen.value.items().last().and_then(|p| match p {
                P::Atom(a) => Some(a.text()),
                _ => None,
            });
            value.action = tid.map(Action::KillThread);
        }
        Family::Peers | Family::Chums if value.depth == 1 => {
            if let Some(ship) = key_atom {
                let (mold, path) = if family == Family::Peers {
                    ("ship-state:ames", "peers")
                } else {
                    ("chum-state:ames", "chums")
                };
                let path = format!("/{path}/{}", aura::patp(&ship));
                value.link = system(Family::Plain, probe::scry(mold, "ax", "%$", &path));
            }
        }
        Family::Desks => {
            if value.depth == 1 {
                value.tag = key_atom.map(|desk| Arc::from(desk.text()));
            } else if parent_face == Some("hit") {
                link_commit(value, value.tag.clone());
            }
        }
        Family::Yaki(desk) => {
            if parent_face == Some("p") || (value.depth == 1 && value.face.as_deref() == Some("r"))
            {
                link_commit(value, Some(Arc::from(desk)));
            }
        }
        Family::Cache if value.depth == 1 => {
            value.action = key_atom.map(|url| Action::ClearCache(url.text()));
        }
        _ => {}
    }
}

/// Let a commit hash open the commit it names.
fn link_commit(value: &mut ValueNode, desk: Option<Arc<str>>) {
    let (Some(desk), P::Atom(tako)) = (desk, &value.seen.value) else {
        return;
    };
    if !desk
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return;
    }
    let path = format!("/yaki/(scot %uv {})", aura::fmt("uv", tako));
    value.link = Some(Arc::new(RootSpec {
        host: HOST.into(),
        expr: probe::scry("yaki:clay", "cs", &format!("%{desk}"), &path),
        family: Family::Yaki(desk.to_string()),
        fallback: None,
    }));
}

// Pages of docs.urbit.org.
const GALL: &str = "urbit-os/kernel/gall";
const GALL_TYPES: &str = "urbit-os/kernel/gall/data-types";
const AGENT: &str = "build-on-urbit/app-school/2-agent";
const LIFECYCLE: &str = "build-on-urbit/app-school/4-lifecycle";
const SUBSCRIPTIONS: &str = "build-on-urbit/app-school/8-subscriptions";
const DBUG: &str = "build-on-urbit/userspace/examples/dbug";
const THREADS: &str = "urbit-os/base/threads";
const AMES: &str = "urbit-os/kernel/ames";
const AMES_TYPES: &str = "urbit-os/kernel/ames/data-types";
const BEHN: &str = "urbit-os/kernel/behn";
const BEHN_SCRY: &str = "urbit-os/kernel/behn/scry";
const CLAY: &str = "urbit-os/kernel/clay";
const CLAY_TYPES: &str = "urbit-os/kernel/clay/data-types";
const EYRE: &str = "urbit-os/kernel/eyre";
const EYRE_TYPES: &str = "urbit-os/kernel/eyre/data-types";

/// Which part of the system a value belongs to, for finding its documentation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Realm {
    Other,
    /// An agent's own state: its fields are the agent's business, not the kernel's.
    State,
    Subs,
    Events,
    Ames,
    Behn,
    Clay,
    Commit,
    Eyre,
    Channels,
}

impl Realm {
    /// The page that documents the types found here.
    fn types(self) -> Option<&'static str> {
        match self {
            Realm::Subs | Realm::Events => Some(GALL_TYPES),
            Realm::Ames => Some(AMES_TYPES),
            Realm::Clay | Realm::Commit => Some(CLAY_TYPES),
            Realm::Eyre | Realm::Channels => Some(EYRE_TYPES),
            Realm::Other | Realm::State | Realm::Behn => None,
        }
    }
}

fn place_topics(place: &str) -> (Realm, Vec<Topic>) {
    let eyre = |realm, section| {
        (
            realm,
            vec![Topic::section(EYRE_TYPES, section), Topic::page(EYRE)],
        )
    };
    match place {
        "Apps" => (Realm::Other, vec![Topic::page(GALL)]),
        "Threads" => (Realm::Other, vec![Topic::page(THREADS)]),
        "Peers" | "Chums" => (Realm::Ames, vec![Topic::page(AMES)]),
        "Timers" => (Realm::Behn, vec![Topic::page(BEHN)]),
        "Desks" => (Realm::Clay, vec![Topic::page(CLAY)]),
        "Bindings" => eyre(Realm::Eyre, "binding"),
        "Cache" => eyre(Realm::Eyre, "cache-entry"),
        "Connections" => eyre(Realm::Eyre, "outstanding-connection"),
        "Authentication" => eyre(Realm::Eyre, "authentication-state"),
        "Channels" => eyre(Realm::Channels, "channel-state"),
        _ => (Realm::Other, Vec::new()),
    }
}

/// The documented type behind a field whose name is not that type's name.
fn alias(realm: Realm, face: &str) -> Option<&'static str> {
    Some(match (realm, face) {
        (Realm::Subs, "outgoing") => "boat",
        (Realm::Subs, "incoming") => "bitt",
        (Realm::Events, "effects") => "cardagent",
        (Realm::Events, "sign") => "signagent",
        (Realm::Events, "act" | "now" | "src" | "sap") => "bowl",
        (Realm::Ames, "snd") => "message-pump-state",
        (Realm::Ames, "rcv") => "message-sink-state",
        (Realm::Ames, "keens") => "keen-state",
        (Realm::Ames, "route") => "lane",
        (Realm::Ames, "metrics") => "pump-metrics",
        (Realm::Ames, "live") => "live-packet",
        (Realm::Commit, "q") => "lobe",
        (Realm::Commit, "p" | "r") => "tako",
        (Realm::Channels, "session") => "channel",
        (Realm::Channels, "events") => "channel-event",
        (Realm::Channels, "heartbeat" | "state") => "timer",
        (Realm::Eyre | Realm::Channels, "sessions") => "session",
        (Realm::Eyre, "val") => "cache-entry",
        (Realm::Eyre | Realm::Channels, "request") => "requesthttp",
        (Realm::Eyre, "response-header") => "response-headerhttp",
        (Realm::Eyre, "simple-payload") => "simple-payloadhttp",
        (Realm::Eyre, "headers") => "header-listhttp",
        (Realm::Eyre, "method") => "methodhttp",
        _ => return None,
    })
}

/// Where an agent's subscriptions are read from.
fn subscriptions(app: &str) -> Arc<RootSpec> {
    let peek = |mold: &str, path: &str| probe::peek(mold, "gx", &format!("%{app}"), path);
    let spec = |expr: String, fallback| RootSpec {
        host: HOST.into(),
        expr: format!("=>  +  {expr}"),
        family: Family::Plain,
        fallback,
    };
    // An agent wrapped with `lib/negotiate` outside `lib/dbug` answers for the
    // two halves separately, and not for the pair.
    let halves = format!(
        "[outgoing={} incoming={}]",
        peek("boat:gall", "/dbug/wex/noun"),
        peek("bitt:gall", "/dbug/sup/noun")
    );
    let pair = peek(
        "[outgoing=boat:gall incoming=bitt:gall]",
        "/dbug/subscriptions/noun",
    );
    Arc::new(spec(pair, Some(Arc::new(spec(halves, None)))))
}

/// How an event reads as a row: what the agent was asked to do, and with what.
fn event_label(value: &ValueNode) -> (String, String) {
    let cape = value.cape();
    let field = |seen: &Seen, f: &Field| cape.see(&f.wine, &seen.value.at(&f.axis));
    let fields = cape.fields(&value.seen);
    let named = |name: &str| {
        fields
            .iter()
            .find(|f| f.name.as_deref() == Some(name))
            .map(|f| field(&value.seen, f))
    };
    // A plain event is the cause itself; `event-plus` wraps it in a record.
    let cause = named("cause");
    let cause = cause.as_ref().unwrap_or(&value.seen);
    let mut parts = cape
        .fields(cause)
        .iter()
        .map(|f| {
            let seen = field(cause, f);
            cape.render(&seen.wine, &seen.value, 60)
        })
        .collect::<Vec<_>>()
        .into_iter();
    let Some(name) = parts.next() else {
        return (value.render(60), String::new());
    };
    let mut detail: Vec<String> = parts.filter(|part| part != "~").collect();
    if let Some(n) = named("effects")
        .map(|seen| seen.value.items().len() as u64)
        .filter(|&n| n > 0)
    {
        detail.push(format!("→ {}", plural(n, "effect")));
    }
    (name.trim_start_matches('%').to_string(), detail.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_read_like_finder() {
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(plural(1, "entry"), "1 entry");
        assert_eq!(plural(2_000, "entry"), "2,000 entries");
        assert_eq!(plural(0, "item"), "0 items");
    }

    #[test]
    fn events_are_labelled_by_cause() {
        let label = |cape: Cape, noun: Noun| {
            let spec = RootSpec {
                host: "chat".into(),
                expr: "/verb".into(),
                family: Family::Event,
                fallback: None,
            };
            let root = Arc::new(RootInfo {
                spec: Arc::new(spec),
                cape: Arc::new(cape),
            });
            let top = root.cape.top.clone();
            event_label(&ValueNode::new(
                root,
                Vec::new(),
                top,
                P::whole(&noun),
                None,
            ))
        };
        let poke = |tail: Noun| Noun::cell(Noun::cord("on-poke"), tail);
        let (name, detail) = label(verb::event(), poke(Noun::cord("chat-action")));
        assert_eq!(
            (name.as_str(), detail.as_str()),
            ("on-poke", "%chat-action")
        );

        let cause = poke(Noun::cell(
            Noun::cord("chat-action"),
            Noun::from_u64(0xbeef),
        ));
        let effect = Noun::list_of([Noun::cord("kick"), Noun::from_u64(0)]);
        let effects = Noun::list_of([effect.clone(), effect]);
        let plus = Noun::list_of([
            Noun::from_u64(7),
            Noun::from_u64(1),
            Noun::from_u64(0),
            Noun::from_u64(0),
            cause,
        ]);
        let plus = crate::ship::splice(plus, effects);
        let (name, detail) = label(verb::event_plus(), plus);
        assert_eq!(
            (name.as_str(), detail.as_str()),
            ("on-poke", "%chat-action 0xbeef → 2 effects")
        );
    }
}
