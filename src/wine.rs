//! Reading values against their types, on the client.
//!
//! The ship describes a type once, as the `cape` that Hoon's own pretty-printer
//! builds (`~(dole us type)`), and after that only sends pruned slices of the
//! value. Everything `+dish` would do on the ship — choosing a union branch,
//! naming tuple fields, recognising lists and maps, printing — happens here.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;

use crate::aura;
use crate::noun::{Atom, Noun};

/// A printable type, mirroring `wine` in `+us` of hoon.hoon.
#[derive(Debug, PartialEq, Eq)]
pub enum Wine {
    Noun,
    Path,
    Type,
    Void,
    /// `(list @t)`
    Wall,
    /// `(list tape)`
    Wool,
    /// `tape`
    Yarn,
    Mato(String),
    Core,
    Face(String, Arc<Wine>),
    List(Arc<Wine>),
    Pear(String, Atom),
    Bcwt(Vec<Arc<Wine>>),
    Plot(Vec<Arc<Wine>>),
    Stop(u64),
    Tree(Arc<Wine>),
    Unit(Arc<Wine>),
    Name(Arc<Wine>),
}

/// A whole analysed type: the top wine plus the bodies of its recursion points.
#[derive(Debug)]
pub struct Cape {
    pub stops: HashMap<u64, Arc<Wine>>,
    pub top: Arc<Wine>,
}

type Memo = HashMap<*const (Noun, Noun), Arc<Wine>>;

impl Cape {
    pub fn from_noun(noun: &Noun) -> Result<Cape, String> {
        let (map, top) = noun.pair().ok_or("cape: not a cell")?;
        let mut memo = Memo::new();
        let mut stops = HashMap::new();
        for entry in map.tree() {
            let (key, value) = entry.pair().ok_or("cape: bad map entry")?;
            let key = key.as_u64().ok_or("cape: bad stop key")?;
            stops.insert(key, parse(value, &mut memo)?);
        }
        Ok(Cape {
            stops,
            top: parse(top, &mut memo)?,
        })
    }
}

fn parse(noun: &Noun, memo: &mut Memo) -> Result<Arc<Wine>, String> {
    let cell = match noun {
        Noun::Atom(a) => {
            return Ok(Arc::new(match a.text().as_str() {
                "noun" => Wine::Noun,
                "path" => Wine::Path,
                "type" => Wine::Type,
                "void" => Wine::Void,
                "wall" => Wine::Wall,
                "wool" => Wine::Wool,
                "yarn" => Wine::Yarn,
                other => return Err(format!("cape: unknown wine %{other}")),
            }))
        }
        Noun::Cell(c) => c,
    };
    let key = Arc::as_ptr(cell);
    if let Some(done) = memo.get(&key) {
        return Ok(done.clone());
    }
    let (tag, body) = (&cell.0, &cell.1);
    let tag = tag.text().ok_or("cape: wine tag is a cell")?;
    let named = |body: &Noun, memo: &mut Memo| -> Result<(String, Arc<Wine>), String> {
        let (p, q) = body.pair().ok_or("cape: expected [p q]")?;
        Ok((p.text().unwrap_or_default(), parse(q, memo)?))
    };
    let many = |body: &Noun, memo: &mut Memo| -> Result<Vec<Arc<Wine>>, String> {
        body.list().into_iter().map(|w| parse(w, memo)).collect()
    };
    let wine = match tag.as_str() {
        "mato" => Wine::Mato(body.text().ok_or("cape: bad aura")?),
        "core" => Wine::Core,
        "face" => {
            let (name, inner) = named(body, memo)?;
            Wine::Face(name, inner)
        }
        "list" => Wine::List(named(body, memo)?.1),
        "tree" => Wine::Tree(named(body, memo)?.1),
        "unit" => Wine::Unit(named(body, memo)?.1),
        "pear" => {
            let (aura, value) = body.pair().ok_or("cape: bad pear")?;
            Wine::Pear(
                aura.text().ok_or("cape: bad pear aura")?,
                value.atom().ok_or("cape: bad pear value")?.clone(),
            )
        }
        "bcwt" => Wine::Bcwt(many(body, memo)?),
        "plot" => Wine::Plot(many(body, memo)?),
        "stop" => Wine::Stop(body.as_u64().ok_or("cape: bad stop")?),
        "name" => {
            let (_stud, inner) = body.pair().ok_or("cape: bad name")?;
            Wine::Name(parse(inner, memo)?)
        }
        other => return Err(format!("cape: unknown wine %{other}")),
    };
    let wine = Arc::new(wine);
    memo.insert(key, wine.clone());
    Ok(wine)
}

/// A value as the ship sent it: whole where it was small, cut where it was not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum P {
    Atom(Atom),
    /// An atom too large to send whole: its byte length and leading bytes.
    Big {
        size: u64,
        head: Vec<u8>,
    },
    Cell(Arc<P>, Arc<P>),
    /// The ship stopped here; there is more that was not sent.
    Cut,
}

impl P {
    /// Decode the ship's pruned encoding: atoms are themselves, `[0 size head]`
    /// is a truncated atom, `[1 a b]` a cell and `[2 ~]` an elision.
    pub fn from_noun(noun: &Noun) -> P {
        match noun {
            Noun::Atom(a) => P::Atom(a.clone()),
            Noun::Cell(c) => match (c.0.as_u64(), c.1.pair()) {
                (Some(0), Some((size, head))) => P::Big {
                    size: size.as_u64().unwrap_or(u64::MAX),
                    head: head.atom().map(|a| a.0.clone()).unwrap_or_default(),
                },
                (Some(1), Some((h, t))) => {
                    P::Cell(Arc::new(P::from_noun(h)), Arc::new(P::from_noun(t)))
                }
                _ => P::Cut,
            },
        }
    }

    /// A value that was fetched whole, with nothing pruned.
    pub fn whole(noun: &Noun) -> P {
        match noun {
            Noun::Atom(a) => P::Atom(a.clone()),
            Noun::Cell(c) => P::Cell(Arc::new(P::whole(&c.0)), Arc::new(P::whole(&c.1))),
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, P::Atom(a) if a.is_zero())
    }

    pub fn is_atom(&self) -> bool {
        matches!(self, P::Atom(_) | P::Big { .. })
    }

    pub fn pair(&self) -> Option<(&P, &P)> {
        match self {
            P::Cell(h, t) => Some((h, t)),
            _ => None,
        }
    }

    /// Whether nothing below this point was cut.
    pub fn complete(&self) -> bool {
        let mut stack = vec![self];
        while let Some(p) = stack.pop() {
            match p {
                P::Atom(_) => {}
                P::Big { .. } | P::Cut => return false,
                P::Cell(h, t) => {
                    stack.push(h);
                    stack.push(t);
                }
            }
        }
        true
    }

    pub fn at(&self, axis: &Axis) -> P {
        let mut cur = self;
        for &tail in &axis.0 {
            match cur {
                P::Cell(h, t) => cur = if tail { t } else { h },
                _ => return P::Cut,
            }
        }
        cur.clone()
    }

    /// The items along the spine and how the spine ended.
    fn spine(&self) -> (Vec<&P>, &P) {
        let mut items = Vec::new();
        let mut cur = self;
        while let P::Cell(h, t) = cur {
            items.push(&**h);
            cur = t;
        }
        (items, cur)
    }

    /// The items of a list, as far as they were sent.
    pub fn items(&self) -> Vec<&P> {
        self.spine().0
    }

    /// The nodes of a tree in order, each with the axis of its `[n l r]` cell.
    pub fn entries(&self) -> Vec<(Axis, &P)> {
        fn walk<'a>(p: &'a P, axis: Axis, out: &mut Vec<(Axis, &'a P)>) {
            if let P::Cell(n, lr) = p {
                if let P::Cell(l, r) = &**lr {
                    walk(l, axis.clone().tail().head(), out);
                    out.push((axis.clone(), n));
                    walk(r, axis.tail().tail(), out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, Axis::default(), &mut out);
        out
    }

    /// In-order nodes of a tree, and whether part of it was cut.
    fn nodes(&self) -> (Vec<&P>, bool) {
        fn walk<'a>(p: &'a P, out: &mut Vec<&'a P>, cut: &mut bool) {
            match p {
                P::Cell(n, lr) => match &**lr {
                    P::Cell(l, r) => {
                        walk(l, out, cut);
                        out.push(n);
                        walk(r, out, cut);
                    }
                    _ => {
                        out.push(n);
                        *cut = true;
                    }
                },
                P::Atom(a) if a.is_zero() => {}
                _ => *cut = true,
            }
        }
        let mut out = Vec::new();
        let mut cut = false;
        walk(self, &mut out, &mut cut);
        (out, cut)
    }
}

/// A path into a noun: `false` is head, `true` is tail.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Axis(pub Vec<bool>);

impl Axis {
    pub fn head(mut self) -> Axis {
        self.0.push(false);
        self
    }

    pub fn tail(mut self) -> Axis {
        self.0.push(true);
        self
    }

    pub fn join(mut self, other: &Axis) -> Axis {
        self.0.extend_from_slice(&other.0);
        self
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    /// The axis as Nock counts it: 1 is the whole noun, 2 its head, 3 its tail.
    pub fn atom(&self) -> Atom {
        let bits = self.0.len() + 1;
        let mut bytes = vec![0u8; bits.div_ceil(8)];
        let mut set = |i: usize| bytes[i >> 3] |= 1 << (i & 7);
        set(bits - 1);
        for (i, &tail) in self.0.iter().enumerate() {
            if tail {
                set(bits - 2 - i);
            }
        }
        Atom::from_bytes(bytes)
    }

    pub fn from_atom(atom: &Atom) -> Option<Axis> {
        let top = atom.0.len().checked_mul(8)?.checked_sub(1)?;
        let bit = |i: usize| atom.0[i >> 3] >> (i & 7) & 1 == 1;
        let high = (0..=top).rev().find(|&i| bit(i))?;
        Some(Axis((0..high).rev().map(bit).collect()))
    }
}

/// What a value turned out to be, with faces, names and union branches peeled off.
#[derive(Clone, Debug)]
pub struct Seen {
    pub wine: Arc<Wine>,
    pub value: P,
    /// Where `value` sits inside the value we started from (units are stepped through).
    pub axis: Axis,
    pub face: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Atom,
    Text,
    Path,
    Tuple,
    List,
    Map,
    Set,
    Null,
    Core,
    Type,
    Cell,
    Unknown,
}

impl Kind {
    pub fn is_container(self) -> bool {
        matches!(
            self,
            Kind::Tuple | Kind::List | Kind::Map | Kind::Set | Kind::Cell
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Atom => "Atom",
            Kind::Text => "Tape",
            Kind::Path => "Path",
            Kind::Tuple => "Tuple",
            Kind::List => "List",
            Kind::Map => "Map",
            Kind::Set => "Set",
            Kind::Null => "Null",
            Kind::Core => "Core",
            Kind::Type => "Type",
            Kind::Cell => "Cell",
            Kind::Unknown => "Noun",
        }
    }
}

/// One element of a tuple.
#[derive(Clone, Debug)]
pub struct Field {
    pub name: Option<String>,
    pub axis: Axis,
    pub wine: Arc<Wine>,
}

const FIT_DEPTH: usize = 5;
const RENDER_DEPTH: usize = 24;

impl Cape {
    fn stop(&self, n: u64) -> Option<&Arc<Wine>> {
        self.stops.get(&n)
    }

    /// Whether the value could be an instance of the wine, looking a few levels deep.
    pub fn fits(&self, wine: &Wine, p: &P, depth: usize) -> bool {
        if depth == 0 || matches!(p, P::Cut) {
            return true;
        }
        match wine {
            Wine::Noun | Wine::Type => true,
            Wine::Void => false,
            Wine::Path | Wine::Wall | Wine::Wool | Wine::Yarn => p.is_null() || p.pair().is_some(),
            Wine::Mato(_) => p.is_atom(),
            Wine::Pear(_, v) => matches!(p, P::Atom(a) if a == v),
            Wine::Core => p.pair().is_some(),
            Wine::Face(_, w) | Wine::Name(w) => self.fits(w, p, depth),
            Wine::List(w) => match p.pair() {
                Some((h, _)) => self.fits(w, h, depth - 1),
                None => p.is_null(),
            },
            Wine::Tree(w) => match p.pair() {
                Some((n, lr)) => {
                    (lr.pair().is_some() || matches!(lr, P::Cut)) && self.fits(w, n, depth - 1)
                }
                None => p.is_null(),
            },
            Wine::Unit(w) => match p.pair() {
                Some((h, t)) => h.is_null() && self.fits(w, t, depth - 1),
                None => p.is_null(),
            },
            Wine::Bcwt(ws) => ws.iter().any(|w| self.fits(w, p, depth)),
            Wine::Plot(ws) => {
                let mut cur = p;
                for (i, w) in ws.iter().enumerate() {
                    if i + 1 == ws.len() {
                        return self.fits(w, cur, depth - 1);
                    }
                    match cur {
                        P::Cell(h, t) => {
                            if !self.fits(w, h, depth - 1) {
                                return false;
                            }
                            cur = t;
                        }
                        P::Cut => return true,
                        _ => return false,
                    }
                }
                true
            }
            Wine::Stop(n) => match self.stop(*n) {
                Some(w) => self.fits(w, p, depth - 1),
                None => true,
            },
        }
    }

    /// Peel faces, names, recursion points, union branches and non-null units
    /// off a value until something concrete is left.
    pub fn see(&self, wine: &Arc<Wine>, p: &P) -> Seen {
        let mut wine = wine.clone();
        let mut value = p.clone();
        let mut axis = Axis::default();
        let mut face = None;
        for _ in 0..64 {
            let next = match &*wine {
                Wine::Face(name, w) => {
                    face.get_or_insert_with(|| name.clone());
                    w.clone()
                }
                Wine::Name(w) => w.clone(),
                Wine::Stop(n) => match self.stop(*n) {
                    Some(w) => w.clone(),
                    None => Arc::new(Wine::Noun),
                },
                Wine::Bcwt(ws) => {
                    if let Some(tree) = self.unfolded_tree(ws) {
                        wine = tree;
                        break;
                    }
                    if matches!(value, P::Cut) {
                        break;
                    }
                    match ws.iter().find(|w| self.fits(w, &value, FIT_DEPTH)) {
                        Some(w) => w.clone(),
                        None => Arc::new(Wine::Noun),
                    }
                }
                Wine::Unit(w) => match value.pair() {
                    Some((_, t)) => {
                        let t = t.clone();
                        value = t;
                        axis = axis.tail();
                        w.clone()
                    }
                    None => break,
                },
                _ => break,
            };
            wine = next;
        }
        Seen {
            wine,
            value,
            axis,
            face,
        }
    }

    /// A map or set built by hand has the type `?(~ [n=item l=(tree item) r=(tree item)])`
    /// rather than the name `(tree item)`. Recognise it for what it is.
    fn unfolded_tree(&self, branches: &[Arc<Wine>]) -> Option<Arc<Wine>> {
        let [a, b] = branches else { return None };
        let null = |w: &Wine| matches!(w, Wine::Pear(_, v) if v.is_zero());
        let node = match (&**a, &**b) {
            (n, Wine::Plot(ws)) if null(n) => ws,
            (Wine::Plot(ws), n) if null(n) => ws,
            _ => return None,
        };
        let [n, l, r] = node.as_slice() else {
            return None;
        };
        let (Wine::Face(nf, item), Wine::Face(lf, left), Wine::Face(rf, right)) =
            (&**n, &**l, &**r)
        else {
            return None;
        };
        let subtree = |w: &Arc<Wine>| matches!(&*self.see(w, &P::Cut).wine, Wine::Tree(_));
        (nf == "n" && lf == "l" && rf == "r" && subtree(left) && subtree(right))
            .then(|| Arc::new(Wine::Tree(item.clone())))
    }

    /// If the nodes of a tree are key-value pairs, the wines of the key and the value.
    pub fn entry(&self, node: &Arc<Wine>) -> Option<(Arc<Wine>, Arc<Wine>)> {
        let seen = self.see(node, &P::Cut);
        let Wine::Plot(ws) = &*seen.wine else {
            return None;
        };
        let [k, v] = ws.as_slice() else { return None };
        match (&**k, &**v) {
            (Wine::Face(a, kw), Wine::Face(b, vw))
                if (a == "p" && b == "q") || (a == "key" && b == "val") =>
            {
                Some((kw.clone(), vw.clone()))
            }
            _ => None,
        }
    }

    pub fn kind(&self, seen: &Seen) -> Kind {
        match &*seen.wine {
            Wine::Noun | Wine::Void => match &seen.value {
                P::Atom(_) | P::Big { .. } => Kind::Atom,
                P::Cell(..) => Kind::Cell,
                P::Cut => Kind::Unknown,
            },
            Wine::Path => Kind::Path,
            Wine::Type => Kind::Type,
            Wine::Wall | Wine::Wool | Wine::List(_) => Kind::List,
            Wine::Yarn => Kind::Text,
            Wine::Mato(_) | Wine::Pear(..) => {
                if seen.value.pair().is_some() {
                    Kind::Cell
                } else {
                    Kind::Atom
                }
            }
            Wine::Core => Kind::Core,
            Wine::Tree(node) => {
                if self.entry(node).is_some() {
                    Kind::Map
                } else {
                    Kind::Set
                }
            }
            Wine::Unit(_) => Kind::Null,
            Wine::Plot(_) => {
                if seen.value.is_atom() {
                    Kind::Atom
                } else {
                    Kind::Tuple
                }
            }
            Wine::Bcwt(_) => Kind::Unknown,
            Wine::Face(..) | Wine::Name(..) | Wine::Stop(_) => Kind::Unknown,
        }
    }

    /// The aura of an atom, or "" where there is none.
    pub fn aura<'a>(&self, seen: &'a Seen) -> &'a str {
        match &*seen.wine {
            Wine::Mato(a) | Wine::Pear(a, _) => a,
            _ => "",
        }
    }

    /// The wine of each item of a list.
    pub fn item(&self, seen: &Seen) -> Arc<Wine> {
        match &*seen.wine {
            Wine::List(w) | Wine::Tree(w) => w.clone(),
            Wine::Wall => Arc::new(Wine::Mato("t".into())),
            Wine::Wool => Arc::new(Wine::Yarn),
            Wine::Path => Arc::new(Wine::Mato("ta".into())),
            Wine::Yarn => Arc::new(Wine::Mato("tD".into())),
            _ => Arc::new(Wine::Noun),
        }
    }

    /// The elements of a tuple, with the axis of each.
    pub fn fields(&self, seen: &Seen) -> Vec<Field> {
        match &*seen.wine {
            Wine::Plot(ws) => {
                let mut out = Vec::with_capacity(ws.len());
                let mut spine = Axis::default();
                let mut ws = ws;
                loop {
                    let (last, init) = ws.split_last().expect("a plot has elements");
                    for w in init {
                        let axis = spine.clone().head();
                        out.push(Field {
                            name: self.face_of(w),
                            axis,
                            wine: w.clone(),
                        });
                        spine = spine.tail();
                    }
                    // `[%tag [a b c]]` reads better as `%tag a b c`: an unnamed
                    // tuple at the end continues the one it ends.
                    match self.trailing_plot(last) {
                        Some(inner) if out.len() < 256 => ws = inner,
                        _ => {
                            out.push(Field {
                                name: self.face_of(last),
                                axis: spine,
                                wine: last.clone(),
                            });
                            break;
                        }
                    }
                }
                out
            }
            _ => {
                let noun = Arc::new(Wine::Noun);
                vec![
                    Field {
                        name: None,
                        axis: Axis::default().head(),
                        wine: noun.clone(),
                    },
                    Field {
                        name: None,
                        axis: Axis::default().tail(),
                        wine: noun,
                    },
                ]
            }
        }
    }

    fn trailing_plot<'a>(&'a self, wine: &'a Wine) -> Option<&'a Vec<Arc<Wine>>> {
        let mut wine = wine;
        for _ in 0..16 {
            match wine {
                Wine::Name(w) => wine = w,
                Wine::Stop(n) => wine = self.stop(*n)?,
                Wine::Plot(ws) if !ws.is_empty() => return Some(ws),
                _ => return None,
            }
        }
        None
    }

    fn face_of(&self, wine: &Wine) -> Option<String> {
        match wine {
            Wine::Face(name, _) => Some(name.clone()),
            Wine::Name(w) => self.face_of(w),
            _ => None,
        }
    }

    /// Items of a list or nodes of a tree that the preview already holds,
    /// when it holds all of them.
    pub fn known_count(&self, seen: &Seen) -> Option<u64> {
        match &*seen.wine {
            Wine::List(_) | Wine::Wall | Wine::Wool | Wine::Path | Wine::Yarn => {
                let (items, end) = seen.value.spine();
                end.is_null().then_some(items.len() as u64)
            }
            Wine::Tree(_) => {
                let (nodes, cut) = seen.value.nodes();
                (!cut).then_some(nodes.len() as u64)
            }
            Wine::Plot(ws) => Some(ws.len() as u64),
            _ => None,
        }
    }

    /// Text of a tape, cord or path, and whether it was cut short.
    pub fn text(&self, seen: &Seen) -> Option<(String, bool)> {
        match (&*seen.wine, &seen.value) {
            (Wine::Yarn, v) => {
                let (items, end) = v.spine();
                let bytes: Vec<u8> = items
                    .iter()
                    .filter_map(|p| match p {
                        P::Atom(a) => Some(a.0.clone()),
                        _ => None,
                    })
                    .flatten()
                    .collect();
                Some((String::from_utf8_lossy(&bytes).into_owned(), !end.is_null()))
            }
            (Wine::Mato(a), P::Atom(atom)) | (Wine::Pear(a, _), P::Atom(atom))
                if aura::is_text(a) =>
            {
                Some((atom.text(), false))
            }
            (Wine::Mato(a), P::Big { head, .. }) if aura::is_text(a) => {
                Some((String::from_utf8_lossy(head).into_owned(), true))
            }
            (Wine::Noun, P::Atom(atom))
                if atom.byte_len() >= 2 && aura::looks_like_text(&atom.0) =>
            {
                Some((atom.text(), false))
            }
            (Wine::Noun, P::Big { head, .. }) if aura::looks_like_text(head) => {
                Some((String::from_utf8_lossy(head).into_owned(), true))
            }
            _ => None,
        }
    }

    /// Print a value on one line, about as Hoon would, stopping near `limit` bytes.
    pub fn render(&self, wine: &Wine, p: &P, limit: usize) -> String {
        let mut out = String::new();
        self.put(wine, p, &mut out, limit, RENDER_DEPTH);
        if out.len() > limit {
            let mut end = limit;
            while !out.is_char_boundary(end) {
                end -= 1;
            }
            out.truncate(end);
            out.push('…');
        }
        out
    }

    fn put(&self, wine: &Wine, p: &P, out: &mut String, limit: usize, depth: usize) {
        if out.len() > limit {
            return;
        }
        if matches!(p, P::Cut) {
            out.push('…');
            return;
        }
        if depth == 0 {
            out.push('…');
            return;
        }
        let d = depth - 1;
        match wine {
            Wine::Face(name, w) => {
                out.push_str(name);
                out.push('=');
                self.put(w, p, out, limit, depth);
            }
            Wine::Name(w) => self.put(w, p, out, limit, depth),
            Wine::Stop(n) => match self.stop(*n) {
                Some(w) => self.put(w, p, out, limit, d),
                None => self.put_noun(p, out, limit, d),
            },
            Wine::Bcwt(ws) => match ws.iter().find(|w| self.fits(w, p, FIT_DEPTH)) {
                Some(w) => self.put(w, p, out, limit, depth),
                None => self.put_noun(p, out, limit, d),
            },
            Wine::Noun | Wine::Void => self.put_noun(p, out, limit, d),
            Wine::Type => out.push_str("#t"),
            Wine::Core => out.push_str("<core>"),
            Wine::Mato(a) => match p {
                P::Atom(atom) => out.push_str(&aura::fmt(a, atom)),
                P::Big { size, head } => put_big(a, *size, head, out),
                _ => self.put_noun(p, out, limit, d),
            },
            Wine::Pear(a, v) => match p {
                P::Atom(atom) if atom == v => {
                    let text = aura::fmt(a, atom);
                    if !matches!(aura::root(a), "tas" | "n" | "f" | "t" | "ta") {
                        out.push('%');
                    }
                    out.push_str(&text);
                }
                _ => self.put_noun(p, out, limit, d),
            },
            Wine::Path => {
                let (items, end) = p.spine();
                if items.is_empty() {
                    out.push('/');
                }
                for item in items {
                    out.push('/');
                    match item {
                        P::Atom(a) => out.push_str(&aura::one_line(&a.text())),
                        _ => out.push('…'),
                    }
                }
                if !end.is_null() {
                    out.push('…');
                }
            }
            Wine::Yarn => {
                let (items, end) = p.spine();
                let bytes: Vec<u8> = items
                    .iter()
                    .filter_map(|p| match p {
                        P::Atom(a) => Some(a.0.clone()),
                        _ => None,
                    })
                    .flatten()
                    .collect();
                out.push('"');
                out.push_str(&aura::one_line(&String::from_utf8_lossy(&bytes)));
                if !end.is_null() {
                    out.push('…');
                }
                out.push('"');
            }
            Wine::Wall => self.put_seq(&Wine::Mato("t".into()), p, ("<|", "|>"), out, limit, d),
            Wine::Wool => self.put_seq(&Wine::Yarn, p, ("<<", ">>"), out, limit, d),
            Wine::List(w) => {
                if p.is_null() {
                    out.push('~');
                } else {
                    self.put_seq(w, p, ("~[", "]"), out, limit, d);
                }
            }
            Wine::Tree(w) => {
                let (nodes, cut) = p.nodes();
                out.push('{');
                for (i, node) in nodes.iter().enumerate() {
                    if out.len() > limit {
                        return;
                    }
                    if i != 0 {
                        out.push(' ');
                    }
                    self.put(w, node, out, limit, d);
                }
                if cut {
                    out.push_str(if nodes.is_empty() { "…" } else { " …" });
                }
                out.push('}');
            }
            Wine::Unit(w) => match p.pair() {
                Some((_, t)) => {
                    out.push_str("[~ ");
                    self.put(w, t, out, limit, d);
                    out.push(']');
                }
                None => out.push('~'),
            },
            Wine::Plot(ws) => {
                out.push('[');
                let mut cur = p;
                for (i, w) in ws.iter().enumerate() {
                    if out.len() > limit {
                        return;
                    }
                    if i != 0 {
                        out.push(' ');
                    }
                    if i + 1 == ws.len() {
                        self.put(w, cur, out, limit, d);
                        break;
                    }
                    match cur {
                        P::Cell(h, t) => {
                            self.put(w, h, out, limit, d);
                            cur = t;
                        }
                        P::Cut => {
                            out.push('…');
                            break;
                        }
                        other => {
                            self.put_noun(other, out, limit, d);
                            break;
                        }
                    }
                }
                out.push(']');
            }
        }
    }

    fn put_seq(
        &self,
        item: &Wine,
        p: &P,
        (open, close): (&str, &str),
        out: &mut String,
        limit: usize,
        depth: usize,
    ) {
        let (items, end) = p.spine();
        out.push_str(open);
        for (i, each) in items.iter().enumerate() {
            if out.len() > limit {
                return;
            }
            if i != 0 {
                out.push(' ');
            }
            self.put(item, each, out, limit, depth);
        }
        if !end.is_null() {
            out.push_str(if items.is_empty() { "…" } else { " …" });
        }
        out.push_str(close);
    }

    fn put_noun(&self, p: &P, out: &mut String, limit: usize, depth: usize) {
        if out.len() > limit {
            return;
        }
        match p {
            P::Cut => out.push('…'),
            P::Atom(a) => out.push_str(&aura::fmt_untyped(a)),
            P::Big { size, head } => put_big("", *size, head, out),
            P::Cell(..) => {
                if depth == 0 {
                    out.push('…');
                    return;
                }
                let (items, end) = p.spine();
                out.push('[');
                for item in items {
                    if out.len() > limit {
                        return;
                    }
                    self.put_noun(item, out, limit, depth - 1);
                    out.push(' ');
                }
                self.put_noun(end, out, limit, depth - 1);
                out.push(']');
            }
        }
    }

    /// A short description of a type, a few levels deep.
    pub fn describe(&self, wine: &Wine, depth: usize) -> String {
        let mut out = String::new();
        self.describe_into(wine, &mut out, depth);
        out
    }

    fn describe_into(&self, wine: &Wine, out: &mut String, depth: usize) {
        if out.len() > 2_000 {
            return;
        }
        let d = depth.saturating_sub(1);
        let nested = |out: &mut String, open: &str, w: &Wine| {
            out.push_str(open);
            if depth == 0 {
                out.push('…');
            } else {
                self.describe_into(w, out, d);
            }
            out.push(')');
        };
        match wine {
            Wine::Noun => out.push('*'),
            Wine::Void => out.push_str("!!"),
            Wine::Path => out.push_str("path"),
            Wine::Type => out.push_str("type"),
            Wine::Wall => out.push_str("(list @t)"),
            Wine::Wool => out.push_str("(list tape)"),
            Wine::Yarn => out.push_str("tape"),
            Wine::Mato(a) => {
                out.push('@');
                out.push_str(a);
            }
            Wine::Pear(a, v) => {
                let text = aura::fmt(a, v);
                if !matches!(aura::root(a), "tas" | "n" | "f" | "t" | "ta") {
                    out.push('%');
                }
                out.push_str(&text);
            }
            Wine::Core => out.push_str("<core>"),
            Wine::Face(name, w) => {
                out.push_str(name);
                out.push('=');
                self.describe_into(w, out, depth);
            }
            Wine::Name(w) => self.describe_into(w, out, depth),
            Wine::List(w) => nested(out, "(list ", w),
            Wine::Unit(w) => nested(out, "(unit ", w),
            Wine::Tree(w) => match self.entry(w) {
                Some((k, v)) => {
                    out.push_str("(map ");
                    if depth == 0 {
                        out.push('…');
                    } else {
                        self.describe_into(&k, out, d);
                        out.push(' ');
                        self.describe_into(&v, out, d);
                    }
                    out.push(')');
                }
                None => nested(out, "(set ", w),
            },
            Wine::Stop(n) => {
                if depth == 0 {
                    out.push('…');
                } else if let Some(w) = self.stop(*n) {
                    self.describe_into(w, out, d);
                } else {
                    out.push('*');
                }
            }
            Wine::Bcwt(ws) | Wine::Plot(ws) => {
                let plot = matches!(wine, Wine::Plot(_));
                out.push_str(if plot { "[" } else { "?(" });
                if depth == 0 {
                    out.push('…');
                } else {
                    for (i, w) in ws.iter().enumerate() {
                        if i != 0 {
                            out.push(' ');
                        }
                        if i >= 12 {
                            out.push('…');
                            break;
                        }
                        self.describe_into(w, out, d);
                    }
                }
                out.push(if plot { ']' } else { ')' });
            }
        }
    }
}

fn put_big(aura: &str, size: u64, head: &[u8], out: &mut String) {
    if aura::is_text(aura) || (aura.is_empty() && aura::looks_like_text(head)) {
        out.push('\'');
        out.push_str(&aura::one_line(&String::from_utf8_lossy(head)));
        out.push_str("…'");
    } else {
        let mut bytes: Vec<u8> = head.iter().rev().take(8).copied().collect();
        bytes.reverse();
        out.push_str(&format!("0x…{} ", Atom::from_bytes(bytes).hex()));
        out.push_str(&format!("({})", byte_size(size)));
    }
}

/// A byte count, the way Finder writes sizes.
pub fn byte_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["bytes", "KB", "MB", "GB"];
    if bytes < 1_000 {
        return format!("{bytes} {}", if bytes == 1 { "byte" } else { "bytes" });
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1_000.0 && unit + 1 < UNITS.len() {
        value /= 1_000.0;
        unit += 1;
    }
    if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Order two values the way a person would expect keys to sort.
pub fn compare(a: &P, b: &P) -> Ordering {
    match (a, b) {
        (P::Atom(x), P::Atom(y)) => {
            let text = |a: &Atom| a.byte_len() >= 2 && aura::looks_like_text(&a.0);
            if text(x) && text(y) {
                x.0.cmp(&y.0)
            } else {
                x.0.len()
                    .cmp(&y.0.len())
                    .then_with(|| x.0.iter().rev().cmp(y.0.iter().rev()))
            }
        }
        (P::Cell(ah, at), P::Cell(bh, bt)) => compare(ah, bh).then_with(|| compare(at, bt)),
        (P::Atom(_), _) => Ordering::Less,
        (_, P::Atom(_)) => Ordering::Greater,
        (P::Cell(..), _) => Ordering::Less,
        (_, P::Cell(..)) => Ordering::Greater,
        _ => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atom(v: u64) -> P {
        P::Atom(Atom::from_u64(v))
    }

    fn cell(a: P, b: P) -> P {
        P::Cell(Arc::new(a), Arc::new(b))
    }

    fn list(items: Vec<P>) -> P {
        items
            .into_iter()
            .rev()
            .fold(atom(0), |tail, item| cell(item, tail))
    }

    fn mato(a: &str) -> Arc<Wine> {
        Arc::new(Wine::Mato(a.into()))
    }

    fn face(n: &str, w: Arc<Wine>) -> Arc<Wine> {
        Arc::new(Wine::Face(n.into(), w))
    }

    fn cape(top: Arc<Wine>) -> Cape {
        Cape {
            stops: HashMap::new(),
            top,
        }
    }

    #[test]
    fn axis_numbers() {
        assert_eq!(Axis::default().atom().as_u64(), Some(1));
        assert_eq!(Axis::default().head().atom().as_u64(), Some(2));
        assert_eq!(Axis::default().tail().head().atom().as_u64(), Some(6));
        assert_eq!(Axis::default().tail().tail().atom().as_u64(), Some(7));
        let axis = Axis::default().tail().head().tail();
        assert_eq!(Axis::from_atom(&axis.atom()), Some(axis));
        assert_eq!(
            Axis::from_atom(&Atom::from_u64(122))
                .unwrap()
                .atom()
                .as_u64(),
            Some(122)
        );
    }

    #[test]
    fn tuple_fields_and_render() {
        let plot = Arc::new(Wine::Plot(vec![
            Arc::new(Wine::Pear("ud".into(), Atom::from_u64(7))),
            face("who", mato("p")),
            face("tags", Arc::new(Wine::List(mato("tas")))),
        ]));
        let cape = cape(plot.clone());
        let value = cell(
            atom(7),
            cell(
                atom(0),
                list(vec![
                    P::Atom(Atom::from_str("a")),
                    P::Atom(Atom::from_str("b")),
                ]),
            ),
        );
        assert_eq!(
            cape.render(&plot, &value, 200),
            "[%7 who=~zod tags=~[%a %b]]"
        );
        let seen = cape.see(&plot, &value);
        assert_eq!(cape.kind(&seen), Kind::Tuple);
        let fields = cape.fields(&seen);
        let axes: Vec<_> = fields
            .iter()
            .map(|f| f.axis.atom().as_u64().unwrap())
            .collect();
        assert_eq!(axes, vec![2, 6, 7]);
        assert_eq!(fields[1].name.as_deref(), Some("who"));
    }

    #[test]
    fn union_picks_the_branch_that_fits() {
        let a = Arc::new(Wine::Plot(vec![
            Arc::new(Wine::Pear("tas".into(), Atom::from_str("num"))),
            face("n", mato("ud")),
        ]));
        let b = Arc::new(Wine::Plot(vec![
            Arc::new(Wine::Pear("tas".into(), Atom::from_str("txt"))),
            face("t", mato("t")),
        ]));
        let union = Arc::new(Wine::Bcwt(vec![a, b]));
        let cape = cape(union.clone());
        let value = cell(
            P::Atom(Atom::from_str("txt")),
            P::Atom(Atom::from_str("hello")),
        );
        assert_eq!(cape.render(&union, &value, 200), "[%txt t='hello']");
        let seen = cape.see(&union, &value);
        assert_eq!(cape.fields(&seen)[1].name.as_deref(), Some("t"));
    }

    #[test]
    fn unit_is_stepped_through() {
        let unit = Arc::new(Wine::Unit(mato("ud")));
        let cape = cape(unit.clone());
        let some = cape.see(&unit, &cell(atom(0), atom(42)));
        assert_eq!(some.axis.atom().as_u64(), Some(3));
        assert_eq!(cape.kind(&some), Kind::Atom);
        let none = cape.see(&unit, &atom(0));
        assert_eq!(cape.kind(&none), Kind::Null);
        assert_eq!(cape.render(&unit, &cell(atom(0), atom(42)), 50), "[~ 42]");
    }

    #[test]
    fn maps_and_cuts() {
        let node = Arc::new(Wine::Plot(vec![
            face("p", mato("ud")),
            face("q", mato("t")),
        ]));
        let map = Arc::new(Wine::Tree(node));
        let cape = cape(map.clone());
        let entry = |k: u64, v: &str| cell(atom(k), P::Atom(Atom::from_str(v)));
        let value = cell(
            entry(2, "b"),
            cell(cell(entry(1, "a"), cell(atom(0), atom(0))), P::Cut),
        );
        assert_eq!(
            cape.render(&map, &value, 200),
            "{[p=1 q='a'] [p=2 q='b'] …}"
        );
        let seen = cape.see(&map, &value);
        assert_eq!(cape.kind(&seen), Kind::Map);
        assert_eq!(cape.known_count(&seen), None);
        assert_eq!(cape.describe(&map, 3), "(map @ud @t)");
    }

    #[test]
    fn pruned_decoding() {
        // [1 [5 [2 0]]] is the cell [5 <cut>]
        let n = Noun::cell(
            Noun::Atom(Atom::from_u64(1)),
            Noun::cell(
                Noun::Atom(Atom::from_u64(5)),
                Noun::cell(Noun::Atom(Atom::from_u64(2)), Noun::Atom(Atom::default())),
            ),
        );
        assert_eq!(P::from_noun(&n), cell(atom(5), P::Cut));
    }

    #[test]
    fn key_order() {
        assert_eq!(compare(&atom(2), &atom(10)), Ordering::Less);
        assert_eq!(compare(&atom(300), &atom(256)), Ordering::Greater);
        let s = |t: &str| P::Atom(Atom::from_str(t));
        assert_eq!(compare(&s("apple"), &s("banana")), Ordering::Less);
    }
}
