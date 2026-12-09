//! Hoon source for the questions we ask the ship.
//!
//! Every probe is evaluated by the stock `%dbug` agent through its
//! `/~debug/app/<app>/state/<query>.json` endpoint, which slaps a Hoon
//! expression against `[app-state bowl=bowl ..zuse]` and pretty-prints the
//! result. A probe never lets that printer see app data. It binds the value of
//! interest as a vase, cuts a bounded slice out of the raw noun, and returns the
//! jam of that slice as a short list of hex atoms.
//!
//! The source is parsed on the ship for every request and parse time grows
//! faster than linearly with length, so a probe carries only the helper arms it
//! uses and stays well under [`MAX_SOURCE`].

use crate::aura;
use crate::key::Key;
use crate::wine::Axis;

/// Longest probe we will send. A 64 KB query has been seen to crash vere.
pub const MAX_SOURCE: usize = 2_400;

/// One step from a value to something inside it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Step {
    /// A fixed position: a tuple field, a tree node, the body of a unit.
    Ax(Axis),
    /// The nth item of a list.
    Item(u64),
}

/// How to count what a tuple field holds, when its type says it is a container.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Count {
    None,
    List,
    Tree,
}

#[derive(Clone, Debug)]
pub struct FieldAsk {
    pub axis: Axis,
    pub budget: u32,
    pub count: Count,
}

#[derive(Clone, Debug)]
pub enum Op {
    /// The type's mug, its cape and a pruned value.
    Root { budget: u32 },
    /// Just the type's mug and a pruned value, for a root whose cape we hold.
    Reroot { budget: u32 },
    /// Several fixed positions under one value, each pruned and maybe counted.
    Fields(Vec<FieldAsk>),
    /// The length of a list and one page of pruned items.
    List {
        offset: u64,
        limit: u32,
        budget: u32,
    },
    /// One page of an in-order walk over a map or set, starting after `cursor`.
    /// Rows come back as `[node-axis key value]` for maps, `[node-axis item]` for sets.
    Tree {
        cursor: Option<Axis>,
        limit: u32,
        descending: bool,
        /// Budgets for key and value when the nodes are pairs.
        pair: Option<(u32, u32)>,
        budget: u32,
        count: bool,
    },
    /// The one entry of a map or set with this key, as a row of `Tree`. The
    /// answer is 0 when there is none and 1 when the key could not be read.
    Find {
        key: Key,
        pair: Option<(u32, u32)>,
        budget: u32,
    },
    /// A run of bytes out of a large atom.
    Bytes { offset: u64, len: u32 },
    /// The value itself, for answers known to be small.
    Whole,
}

// Unsafe casts: the noun is known to have the shape, and a clam would walk it.
const LI: &str = "++  li  |=(n=* !<((list) [-:!>(*(list)) n]))";
const SE: &str = "++  se  |=(n=* !<((set) [-:!>(*(set)) n]))";

// Prune: atoms up to 64 bytes pass through, larger ones become
// [0 size first-64-bytes], cells become [1 head tail] until the cell budget
// runs out, and what is left becomes [2 0].
const PR: &str = "++  pr  |=  [n=* b=@]  ^-  [p=* b=@]  \
?@  n  [?:((lte (met 3 n) 64) n [0 (met 3 n) (end [3 64] n)]) b]  \
?:  =(0 b)  [[2 0] 0]  \
=/  h  $(n -.n, b (dec b))  \
=/  t  $(n +.n, b b.h)  \
[[1 p.h p.t] b.t]";

// Walk a treap in order (or reverse), starting after the node at axis `c`
// (0 for the beginning), for at most `m` nodes. Emits [axis node] newest
// first. Only the spine down to the cursor and the emitted nodes are touched.
const WK: &str = "++  wk  |=  [n=* c=@ m=@ d=?]  =|  o=(list [@ *])  =/  a=@  1  \
|-  ^-  [o=(list [@ *]) m=@]  \
?:  |(=(0 m) ?=(@ n))  [o m]  \
=/  [f=* s=* fa=@ sa=@]  ?:(d [+>.n +<.n 7 6] [+<.n +>.n 6 7])  \
?:  =(1 c)  $(n s, a (peg a sa), c 0)  \
=/  x  ?:(=(0 c) 0 (mas c))  \
?:  &(!=(0 c) !=((cap x) ?:(d 3 2)))  $(n s, a (peg a sa), c (mas x))  \
=/  r  $(n f, a (peg a fa), c ?:(=(0 c) 0 (mas x)))  \
?:  =(0 m.r)  r  \
$(n s, a (peg a sa), c 0, o [[a -.n] o.r], m (dec m.r))";

// The atom a literal's text stands for. The text is parsed, never evaluated.
const RD: &str = "++  rd  |=(t=@ =+(c=(slay t) ?>(?=([~ %$ *] c) q.p.u.c)))";

// The axis of the node of a treap that holds key `k`, or 0. `p` says the nodes
// are pairs with the key at the head. `fd` goes down the way a map or a set is
// ordered, which touches one node per level. `sc` looks at every node, for a
// tree kept in another order, as a mop is.
const FD: &str = "++  fd  |=  [n=* k=* p=?]  =/  a=@  1  \
|-  ^-  @  \
?@  n  0  \
=/  i  ?:(p -<.n -.n)  \
?:  =(k i)  a  \
?:  (gor k i)  $(n +<.n, a (peg a 6))  \
$(n +>.n, a (peg a 7))";
const SC: &str = "++  sc  |=  [n=* k=* p=? a=@]  ^-  @  \
?@  n  0  \
?:  =(k ?:(p -<.n -.n))  a  \
=/  l  $(n +<.n, a (peg a 6))  \
?.  =(0 l)  l  \
$(n +>.n, a (peg a 7))";

#[derive(Default)]
struct Arms {
    li: bool,
    se: bool,
    pr: bool,
    wk: bool,
    rd: bool,
    fd: bool,
}

/// A node's value `i` at axis `a`, cut down to a row.
fn row(pair: &Option<(u32, u32)>, budget: u32) -> String {
    match pair {
        Some((key, value)) => format!(
            "[a ?@(i [i 0] [p:(pr -.i {}) p:(pr +.i {})])]",
            ud(*key as u64),
            ud(*value as u64)
        ),
        None => format!("[a p:(pr i {})]", ud(budget as u64)),
    }
}

/// The Hoon for `op` applied at `steps` inside the value of `expr`.
///
/// `expr` is evaluated in dbug's own subject, where `-` is the app's state.
///
/// Every answer but a whole value or a run of bytes comes back headed by its
/// mug. Given as `known` the next time, the ship works the same answer out
/// again and sends 0 in its place if the mug has not changed.
pub fn source(expr: &str, steps: &[Step], op: &Op, known: Option<u64>) -> Result<String, String> {
    let mut arms = Arms::default();
    let at = locate(steps, &mut arms);
    let tagged = |answer: String| match known {
        Some(mug) => format!("=+(v={answer} =+(m=(mug v) ?:(=(m {}) 0 [m v])))", ud(mug)),
        None => format!("=+(v={answer} [(mug v) v])"),
    };
    let body = match op {
        Op::Root { budget } => {
            arms.pr = true;
            // The mug leaves the cape out, so it is the one `Reroot` gives.
            format!(
                "=+(v=[(mug p.zv) p:(pr {at} {})] [(mug v) -.v ~(dole us p.zv) +.v])",
                ud(*budget as u64)
            )
        }
        Op::Reroot { budget } => {
            arms.pr = true;
            tagged(format!("[(mug p.zv) p:(pr {at} {})]", ud(*budget as u64)))
        }
        Op::Fields(asks) => {
            arms.pr = true;
            let mut list = String::new();
            for ask in asks {
                let count = match ask.count {
                    Count::None => 0,
                    Count::List => {
                        arms.li = true;
                        1
                    }
                    Count::Tree => {
                        arms.se = true;
                        2
                    }
                };
                if !list.is_empty() {
                    list.push(' ');
                }
                list.push_str(&format!(
                    "[{count} {} {}]",
                    aura::ud(&ask.axis.atom()),
                    ud(ask.budget as u64)
                ));
            }
            // Arms that no field asks for must not be named: they are not in the core.
            let lent = if arms.li { "(lent (li m))" } else { "0" };
            let wyt = if arms.se { "~(wyt in (se m))" } else { "0" };
            tagged(format!(
                "=+(n={at} (turn `(list [@ @ @])`~[{list}] |=([o=@ a=@ b=@] \
                 =+(m=.*(n [0 a]) [p:(pr m b) ?:(=(0 o) 0 ?:(=(1 o) {lent} {wyt}))]))))"
            ))
        }
        Op::List {
            offset,
            limit,
            budget,
        } => {
            arms.pr = true;
            arms.li = true;
            tagged(format!(
                "=+(l=(li {at}) [(lent l) (turn (scag {} (slag {} l)) |=(i=* p:(pr i {})))])",
                ud(*limit as u64),
                ud(*offset),
                ud(*budget as u64)
            ))
        }
        Op::Tree {
            cursor,
            limit,
            descending,
            pair,
            budget,
            count,
        } => {
            arms.pr = true;
            arms.wk = true;
            let cursor = match cursor {
                Some(axis) => aura::ud(&axis.atom()),
                None => "0".into(),
            };
            let row = row(pair, *budget);
            let size = if *count {
                arms.se = true;
                "~(wyt in (se n))"
            } else {
                "0"
            };
            tagged(format!(
                "=+(n={at} [{size} (turn o:(wk n {cursor} {} {}) |=([a=@ i=*] {row}))])",
                ud(*limit as u64),
                if *descending { "&" } else { "|" }
            ))
        }
        Op::Find { key, pair, budget } => {
            arms.pr = true;
            arms.fd = true;
            arms.rd = key.has_literals();
            let paired = if pair.is_some() { "&" } else { "|" };
            // A literal the ship cannot read crashes `rd`, and `mule` catches it.
            tagged(format!(
                "=+(n={at} =+(k=(mule |.({})) ?:(?=(%| -.k) 1 \
                 =+(a=(fd n p.k {paired}) =+(a=?:(=(0 a) (sc n p.k {paired} 1) a) \
                 ?:(=(0 a) 0 =+(i=.*(n [0 (peg a 2)]) {})))))))",
                key.hoon("rd"),
                row(pair, *budget)
            ))
        }
        Op::Bytes { offset, len } => {
            format!("(cut 3 [{} {}] ;;(@ {at}))", ud(*offset), ud(*len as u64))
        }
        Op::Whole => at,
    };

    let mut out = String::with_capacity(expr.len() + body.len() + 1_200);
    out.push_str("=>  :-  +  ^=  zv  !>\n");
    out.push_str(expr.trim());
    // A newline, so a trailing comment in a hand-written expression ends here.
    out.push('\n');
    let chosen: Vec<&str> = [
        (arms.li, LI),
        (arms.se, SE),
        (arms.pr, PR),
        (arms.wk, WK),
        (arms.rd, RD),
        (arms.fd, FD),
        (arms.fd, SC),
    ]
    .into_iter()
    .filter_map(|(used, arm)| used.then_some(arm))
    .collect();
    if chosen.is_empty() {
        out.push_str(&format!("`(list @ux)`(rip 7 (jam {body}))"));
    } else {
        out.push_str(&format!("=<  `(list @ux)`(rip 7 (jam {body}))  |%  "));
        for arm in chosen {
            out.push_str(arm);
            out.push_str("  ");
        }
        out.push_str("--");
    }
    if out.len() > MAX_SOURCE {
        return Err(format!(
            "this request would send {} bytes of Hoon, more than the {MAX_SOURCE} the inspector allows",
            out.len()
        ));
    }
    Ok(out)
}

/// The expression for the value at `steps` inside `q.zv`.
fn locate(steps: &[Step], arms: &mut Arms) -> String {
    fn flush(expr: &mut String, pending: &mut Axis) {
        if !pending.is_root() {
            *expr = format!(".*({expr} [0 {}])", aura::ud(&pending.atom()));
            *pending = Axis::default();
        }
    }
    let mut expr = String::from("q.zv");
    let mut pending = Axis::default();
    for step in steps {
        match step {
            Step::Ax(axis) => pending = pending.join(axis),
            Step::Item(index) => {
                flush(&mut expr, &mut pending);
                arms.li = true;
                expr = format!("(snag {} (li {expr}))", ud(*index));
            }
        }
    }
    flush(&mut expr, &mut pending);
    expr
}

fn ud(value: u64) -> String {
    aura::ud_u64(value)
}

/// A scry in the form dbug's own helper uses, typed by `mold`.
pub fn scry(mold: &str, care: &str, desk: &str, path: &str) -> String {
    format!("=>  +  {}", peek(mold, care, desk, path))
}

/// The scry alone, for use where `our.bowl` and `now.bowl` already resolve.
pub fn peek(mold: &str, care: &str, desk: &str, path: &str) -> String {
    format!(".^({mold} %{care} (scot %p our.bowl) {desk} (scot %da now.bowl) {path})")
}

/// `(scot %t text)`, the knot dbug expects the query in.
pub fn knot(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3 + 2);
    out.push_str("~~");
    for ch in text.chars() {
        match ch {
            ' ' => out.push('.'),
            '.' => out.push_str("~."),
            '~' => out.push_str("~~"),
            'a'..='z' | '0'..='9' | '-' => out.push(ch),
            other => out.push_str(&format!("~{:x}.", other as u32)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knot_matches_scot_t() {
        assert_eq!(knot("a b.c~d"), "~~a.b~.c~~d");
        assert_eq!(knot("=>  +\n"), "~~~3d.~3e...~2b.~a.");
        assert_eq!(knot("A"), "~~~41.");
    }

    #[test]
    fn steps_merge_into_one_axis() {
        let steps = [
            Step::Ax(Axis::default().tail()),
            Step::Ax(Axis::default().head()),
            Step::Item(1_000),
            Step::Ax(Axis::default().tail()),
        ];
        let src = source("-", &steps, &Op::Reroot { budget: 8 }, None).unwrap();
        assert!(
            src.contains("p:(pr .*((snag 1.000 (li .*(q.zv [0 6]))) [0 3]) 8)"),
            "{src}"
        );
        assert!(src.contains("++  li"));
        assert!(src.contains("++  pr"));
        assert!(!src.contains("++  wk"));
    }

    #[test]
    fn a_lookup_carries_only_what_it_uses() {
        let find = |text: &str| {
            let op = Op::Find {
                key: crate::key::read(text, crate::key::Hint::None).unwrap(),
                pair: Some((8, 8)),
                budget: 8,
            };
            source("-", &[], &op, None).unwrap()
        };
        let src = find("[~zod %chat]");
        assert!(
            src.contains("(mule |.([(rd 0x646f.7a7e) 0x7461.6863]))"),
            "{src}"
        );
        assert!(src.contains("++  rd") && src.contains("++  fd") && src.contains("++  sc"));
        assert!(!src.contains("++  wk"));
        assert!(!find("%chat").contains("++  rd"));
    }

    #[test]
    fn an_answer_is_headed_by_its_mug() {
        let op = Op::Reroot { budget: 8 };
        let first = source("-", &[], &op, None).unwrap();
        assert!(
            first.contains("=+(v=[(mug p.zv) p:(pr q.zv 8)] [(mug v) v])"),
            "{first}"
        );
        let again = source("-", &[], &op, Some(1_234_567)).unwrap();
        assert!(again.contains("?:(=(m 1.234.567) 0 [m v])"), "{again}");
        // A value read out whole is asked for once, with nothing to compare.
        assert!(!source("-", &[], &Op::Whole, Some(7))
            .unwrap()
            .contains("(mug v)"));
    }

    #[test]
    fn oversized_probes_are_refused() {
        let expr = "a".repeat(MAX_SOURCE);
        assert!(source(&expr, &[], &Op::Reroot { budget: 8 }, None).is_err());
    }
}
