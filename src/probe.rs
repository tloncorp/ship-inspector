//! Hoon source for the questions we ask the ship.
//!
//! Every probe is evaluated by the stock `%dbug` agent through its
//! `/~debug/app/<app>/state/<query>.json` endpoint, which slaps a Hoon
//! expression against `[app-state bowl=bowl ..zuse]` and pretty-prints the
//! result. A probe never lets that printer see app data. It binds the value of
//! interest as a vase, cuts a bounded slice out of the raw noun, and returns the
//! jam of that slice as a short list of hex atoms.
//!
//! The Hoon that does the cutting is in `probe.hoon`, written to be read. A
//! probe is one call into it. The source is parsed on the ship for every
//! request, and the longer it is the longer that takes, so a probe carries
//! only the arms its call needs, without their comments and layout, and stays
//! well under [`MAX_SOURCE`].

use crate::aura;
use crate::key::Key;
use crate::noun::Atom;
use crate::wine::Axis;
use std::sync::OnceLock;

/// Longest probe we will send. A 64 KB query has been seen to crash vere.
pub const MAX_SOURCE: usize = 3_600;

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

/// A way from a row down to one of its fields. Each step goes to an axis;
/// one with an atom goes nowhere and holds only if that atom is what sits
/// there, which is how a way made for one case of a union knows its rows.
pub type Trail = Vec<(Axis, Option<Atom>)>;

/// A field of a row, of its key or of its value, by the trails that may lead
/// to it. The first that holds is followed.
#[derive(Clone, Debug)]
pub struct Aim {
    pub on_key: bool,
    pub trails: Vec<Trail>,
}

/// What a test asks of a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// The field is this noun.
    Is,
    /// The field is this atom, or a cell headed by it: a tag.
    Head,
    /// The field is an atom no less than this.
    Min,
    /// The field is an atom no more than this.
    Max,
    /// The field is text with this in it.
    Has,
}

#[derive(Clone, Debug)]
pub struct Test {
    pub aim: Aim,
    pub how: How,
    pub arg: Key,
    /// Whether the test is to hold, or to fail.
    pub want: bool,
}

/// A run of the rows of a list or of a tree: `step` of them from `offset`
/// on. The items of a tree are counted off in the order `tap` lays them out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub list: bool,
    pub offset: u64,
    pub step: u32,
}

/// Rows that only name what they stand for: the scry that fetches it by key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opener {
    Peers,
    Chums,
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
    /// The rows of a run that pass every test: at most `limit` of them, each
    /// with its key and the fields of `shows`. Answers `[now seen found]`.
    Search {
        run: Run,
        /// Whether the nodes of the tree are key-value pairs.
        paired: bool,
        open: Option<Opener>,
        tests: Vec<Test>,
        shows: Vec<Aim>,
        limit: u32,
        budget: u32,
    },
    /// What each row of a run counts as at one field, for a tally.
    Census {
        run: Run,
        paired: bool,
        open: Option<Opener>,
        aim: Aim,
    },
}

/// The helper arms, as they are written.
const HELPERS: &str = include_str!("probe.hoon");

/// One arm of the helper core, as it is sent.
struct Arm {
    name: &'static str,
    hoon: String,
    /// The other arms it calls.
    needs: Vec<&'static str>,
}

/// Hoon as it is sent: without its comments, and with each break between
/// runes down to the two spaces Hoon needs there. Nothing is renamed or
/// reordered. Not for Hoon with text in it, which could hold either.
fn compact(hoon: &str) -> String {
    let mut out = String::with_capacity(hoon.len());
    let mut gap = 0;
    let bare = hoon
        .lines()
        .map(|line| line.split("::").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");
    for ch in bare.trim().chars() {
        if ch.is_whitespace() {
            gap += if ch == '\n' { 2 } else { 1 };
            continue;
        }
        match gap {
            0 => {}
            1 => out.push(' '),
            _ => out.push_str("  "),
        }
        gap = 0;
        out.push(ch);
    }
    out
}

/// The names in a piece of Hoon: runs of letters, digits and hyphens.
fn names(hoon: &str) -> impl Iterator<Item = &str> {
    hoon.split(|ch: char| !(ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-'))
        .filter(|name| !name.is_empty())
}

fn arms() -> &'static [Arm] {
    static ARMS: OnceLock<Vec<Arm>> = OnceLock::new();
    ARMS.get_or_init(|| {
        // An arm runs from its `++` or `+$` to the next one, or to the end of
        // the core.
        let mut texts: Vec<(&'static str, String)> = Vec::new();
        for line in HELPERS.lines() {
            let head = line
                .strip_prefix("++  ")
                .or_else(|| line.strip_prefix("+$  "));
            if let Some(rest) = head {
                let name = rest.split_whitespace().next().unwrap_or_default();
                texts.push((name, String::new()));
            } else if line == "--" {
                break;
            }
            if let Some((_, text)) = texts.last_mut() {
                text.push_str(line);
                text.push('\n');
            }
        }
        let all: Vec<&'static str> = texts.iter().map(|(name, _)| *name).collect();
        texts
            .into_iter()
            .map(|(name, text)| {
                let hoon = compact(&text);
                let needs = all
                    .iter()
                    .copied()
                    .filter(|other| *other != name && names(&hoon).any(|word| word == *other))
                    .collect();
                Arm { name, hoon, needs }
            })
            .collect()
    })
}

/// The arms that `call` needs, in the order they are written.
fn needed(call: &str) -> Vec<&'static Arm> {
    let arms = arms();
    let mut wanted: Vec<&str> = Vec::new();
    let mut queue: Vec<&str> = names(call).collect();
    while let Some(word) = queue.pop() {
        if wanted.contains(&word) {
            continue;
        }
        if let Some(arm) = arms.iter().find(|arm| arm.name == word) {
            wanted.push(arm.name);
            queue.extend(arm.needs.iter().copied());
        }
    }
    arms.iter()
        .filter(|arm| wanted.contains(&arm.name))
        .collect()
}

/// The budgets a row is cut to: one for the node, or one each for a pair.
fn budgets(pair: &Option<(u32, u32)>, budget: u32) -> String {
    match pair {
        Some((key, value)) => format!("[{} {}]", ud(*key as u64), ud(*value as u64)),
        None => ud(budget as u64),
    }
}

/// The arm to count something with, as the unit `fields` and `tree-page`
/// take. An arm is sent only with a probe that names it, and the ship takes
/// a while to compile these two.
fn counter(count: Count) -> &'static str {
    match count {
        Count::None => "~",
        Count::List => "`list-length",
        Count::Tree => "`tree-size",
    }
}

fn flag(yes: bool) -> &'static str {
    if yes {
        "&"
    } else {
        "|"
    }
}

/// A trail as the list of `[axis want]` that `follow` takes.
fn trail(trail: &Trail) -> String {
    if trail.is_empty() {
        return "~".into();
    }
    let steps: Vec<String> = trail
        .iter()
        .map(|(axis, want)| match want {
            Some(atom) => format!("[{} `{}]", aura::ud(&axis.atom()), aura::fmt("ux", atom)),
            None => format!("[{} ~]", aura::ud(&axis.atom())),
        })
        .collect();
    format!("~[{}]", steps.join(" "))
}

fn aim(aim: &Aim) -> String {
    let trails: Vec<String> = aim.trails.iter().map(trail).collect();
    format!("[{} ~[{}]]", flag(aim.on_key), trails.join(" "))
}

/// A list of things as Hoon, which writes an empty one differently.
fn listed(items: Vec<String>) -> String {
    if items.is_empty() {
        "~".into()
    } else {
        format!("~[{}]", items.join(" "))
    }
}

fn how(how: How) -> &'static str {
    match how {
        How::Is => "%is",
        How::Head => "%head",
        How::Min => "%min",
        How::Max => "%max",
        How::Has => "%has",
    }
}

/// The rows of a run of the list or tree at `at`. A tree is laid out as a
/// list first, by a jet, afresh for every run.
fn rows(at: &str, run: &Run) -> String {
    let items = match run.list {
        true => format!("(as-list {at})"),
        false => format!("~(tap in (as-tree {at}))"),
    };
    format!(
        "(scag {} (slag {} {items}))",
        ud(run.step as u64),
        ud(run.offset)
    )
}

/// The gate that fetches what a row stands for, as the unit `unpack` takes.
/// Both are scries by ship into Ames, read as plain nouns.
fn opener(open: Option<Opener>) -> String {
    let place = match open {
        None => return "~".into(),
        Some(Opener::Peers) => "peers",
        Some(Opener::Chums) => "chums",
    };
    format!(
        "`|=(key=* ?>(?=(@ key) .^(* %ax (scot %p our.bowl) %$ (scot %da now.bowl) %{place} \
         (scot %p key) ~)))"
    )
}

/// The Hoon for `op` applied at `steps` inside the value of `expr`.
///
/// `expr` is evaluated in dbug's own subject, where `-` is the app's state,
/// and bound as a vase called `target`. The rest is one call into the helper
/// core of `probe.hoon`, which says what each answer is.
///
/// Every answer but a whole value or a run of bytes comes back headed by its
/// mug. Given as `known` the next time, the ship works the same answer out
/// again and sends 0 in its place if the mug has not changed.
pub fn source(expr: &str, steps: &[Step], op: &Op, known: Option<u64>) -> Result<String, String> {
    let at = locate(steps);
    // A root is asked for whole, with its type.
    debug_assert!(steps.is_empty() || !matches!(op, Op::Root { .. } | Op::Reroot { .. }));
    let tag = |answer: String| format!("(tag {} {answer})", ud(known.unwrap_or(0)));
    let call = match op {
        Op::Root { budget } => format!("(typed-root target {})", ud(*budget as u64)),
        Op::Reroot { budget } => tag(format!("(root target {})", ud(*budget as u64))),
        Op::Fields(asks) => {
            let asks: Vec<String> = asks
                .iter()
                .map(|ask| {
                    format!(
                        "[{} {} {}]",
                        aura::ud(&ask.axis.atom()),
                        ud(ask.budget as u64),
                        counter(ask.count)
                    )
                })
                .collect();
            tag(format!("(fields {at} ~[{}])", asks.join(" ")))
        }
        Op::List {
            offset,
            limit,
            budget,
        } => tag(format!(
            "(list-page {at} {} {} {})",
            ud(*offset),
            ud(*limit as u64),
            ud(*budget as u64)
        )),
        Op::Tree {
            cursor,
            limit,
            descending,
            pair,
            budget,
            count,
        } => {
            let cursor = match cursor {
                Some(axis) => aura::ud(&axis.atom()),
                None => "0".into(),
            };
            tag(format!(
                "(tree-page {at} {cursor} {} {} {} {})",
                ud(*limit as u64),
                flag(*descending),
                budgets(pair, *budget),
                counter(if *count { Count::Tree } else { Count::None })
            ))
        }
        // The key is made inside a trap, where a literal the ship cannot
        // read does not take the request down with it.
        Op::Find { key, pair, budget } => tag(format!(
            "(lookup {at} |.({}) {})",
            key.hoon("literal"),
            budgets(pair, *budget)
        )),
        Op::Bytes { offset, len } => {
            format!("(cut 3 [{} {}] ;;(@ {at}))", ud(*offset), ud(*len as u64))
        }
        Op::Whole => at,
        Op::Search {
            run,
            paired,
            open,
            tests,
            shows,
            limit,
            budget,
        } => {
            let tests = tests
                .iter()
                .map(|test| {
                    format!(
                        "[{} {} {} {}]",
                        aim(&test.aim),
                        how(test.how),
                        test.arg.hoon("literal"),
                        flag(test.want)
                    )
                })
                .collect();
            format!(
                "[now.bowl (search {} {} {} {} {} {} {})]",
                rows(&at, run),
                flag(*paired),
                opener(*open),
                listed(tests),
                listed(shows.iter().map(aim).collect()),
                ud(*limit as u64),
                ud(*budget as u64)
            )
        }
        Op::Census {
            run,
            paired,
            open,
            aim: field,
        } => format!(
            "(census {} {} {} {})",
            rows(&at, run),
            flag(*paired),
            opener(*open),
            aim(field)
        ),
    };

    let helpers = needed(&call);
    let mut out = String::with_capacity(expr.len() + call.len() + 2_400);
    out.push_str("=>  :-  +  ^=  target  !>\n");
    out.push_str(expr.trim());
    // A newline, so a trailing comment in a hand-written expression ends here.
    out.push('\n');
    if helpers.is_empty() {
        out.push_str(&format!("`(list @ux)`(rip 7 (jam {call}))"));
    } else {
        out.push_str(&format!("=<  `(list @ux)`(rip 7 (jam {call}))  |%  "));
        for arm in helpers {
            out.push_str(&arm.hoon);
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

/// The expression for the value at `steps` inside the target.
fn locate(steps: &[Step]) -> String {
    fn flush(expr: &mut String, pending: &mut Axis) {
        if !pending.is_root() {
            *expr = format!(".*({expr} [0 {}])", aura::ud(&pending.atom()));
            *pending = Axis::default();
        }
    }
    let mut expr = String::from("q.target");
    let mut pending = Axis::default();
    for step in steps {
        match step {
            Step::Ax(axis) => pending = pending.join(axis),
            Step::Item(index) => {
                flush(&mut expr, &mut pending);
                expr = format!("(snag {} (as-list {expr}))", ud(*index));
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
        let op = Op::List {
            offset: 50,
            limit: 25,
            budget: 8,
        };
        let src = source("-", &steps, &op, None).unwrap();
        assert!(
            src.contains("(list-page .*((snag 1.000 (as-list .*(q.target [0 6]))) [0 3]) 50 25 8)"),
            "{src}"
        );
    }

    #[test]
    fn hoon_is_sent_without_comments_or_layout() {
        let hoon = "::  +both: two things\n::\n++  both\n  |=  [a=@ b=@]\n  ?:  =(a b)  ::  alike\n    a\n  [a b]\n";
        assert_eq!(
            compact(hoon),
            "++  both  |=  [a=@ b=@]  ?:  =(a b)  a  [a b]"
        );
    }

    #[test]
    fn a_probe_carries_only_the_arms_it_calls() {
        let carried = |op: &Op| -> Vec<&str> {
            let src = source("-", &[], op, None).unwrap();
            arms()
                .iter()
                .map(|arm| arm.name)
                .filter(|name| src.contains(&format!("++  {name}  ")))
                .collect()
        };
        assert!(carried(&Op::Whole).is_empty());
        assert_eq!(carried(&Op::Reroot { budget: 8 }), ["tag", "prune", "root"]);
        assert_eq!(
            carried(&Op::List {
                offset: 0,
                limit: 25,
                budget: 8
            }),
            ["tag", "as-list", "prune", "list-page"]
        );
        // An arm comes with the arms it calls in turn.
        let page = |count| Op::Tree {
            cursor: None,
            limit: 25,
            descending: false,
            pair: Some((8, 8)),
            budget: 8,
            count,
        };
        assert_eq!(
            carried(&page(false)),
            ["tag", "as-tree", "prune", "walk", "row", "tree-page"]
        );
        // Counting is asked for by naming the arm that does it.
        assert_eq!(
            carried(&page(true)),
            [
                "tag",
                "as-tree",
                "tree-size",
                "prune",
                "walk",
                "row",
                "tree-page"
            ]
        );
        let field = |count| {
            Op::Fields(vec![FieldAsk {
                axis: Axis::default().head(),
                budget: 8,
                count,
            }])
        };
        assert_eq!(carried(&field(Count::None)), ["tag", "prune", "fields"]);
        assert_eq!(
            carried(&field(Count::List)),
            ["tag", "as-list", "list-length", "prune", "fields"]
        );
    }

    #[test]
    fn every_probe_fits() {
        // The longest of each kind, with room left for a long expression.
        let key = crate::key::read("[~zod %chat]", crate::key::Hint::None).unwrap();
        let ops = [
            Op::Root { budget: 4_000 },
            Op::Fields(vec![
                FieldAsk {
                    axis: Axis::default().head(),
                    budget: 400,
                    count: Count::List,
                },
                FieldAsk {
                    axis: Axis::default().tail(),
                    budget: 400,
                    count: Count::Tree,
                },
            ]),
            Op::Tree {
                cursor: Some(Axis::default().tail()),
                limit: 1_200,
                descending: true,
                pair: Some((400, 400)),
                budget: 400,
                count: true,
            },
            Op::Find {
                key,
                pair: Some((400, 400)),
                budget: 400,
            },
        ];
        for op in &ops {
            let src = source("-", &[], op, Some(u32::MAX as u64)).unwrap();
            assert!(
                src.len() + 1_000 <= MAX_SOURCE,
                "{} bytes: {src}",
                src.len()
            );
        }
    }

    /// A search of the kind the assistant asks for: a field under a union
    /// case, tested against a value, with a field shown.
    fn search(open: Option<Opener>, tests: usize, arg: Key) -> Op {
        let mark = Some(Atom::from_str("known"));
        let field = Aim {
            on_key: false,
            trails: vec![vec![
                (Axis::default().head(), mark),
                (Axis::default().tail().tail().head(), None),
            ]],
        };
        let test = Test {
            aim: field.clone(),
            how: How::Has,
            arg,
            want: true,
        };
        Op::Search {
            run: Run {
                list: false,
                offset: 3_000,
                step: 1_500,
            },
            paired: true,
            open,
            tests: vec![test; tests],
            shows: vec![field],
            limit: 50,
            budget: 16,
        }
    }

    #[test]
    fn what_is_searched_for_is_sent_as_a_number() {
        // Evaluated, this would never end. It is only ever bytes to compare.
        let hostile = "|-($)";
        let op = search(None, 1, Key::Atom(Atom::from_str(hostile)));
        let src = source("-", &[], &op, None).unwrap();
        assert!(!src.contains(hostile), "{src}");
        let field = "[| ~[~[[2 `0x6e.776f.6e6b] [14 ~]]]]";
        let call = format!(
            "[now.bowl (search (scag 1.500 (slag 3.000 ~(tap in (as-tree q.target)))) & ~ \
             ~[[{field} %has 0x29.2428.2d7c &]] ~[{field}] 50 16)]"
        );
        assert!(src.contains(&call), "{src}");
        // A value written as a literal is parsed on the ship, and not run.
        let op = search(None, 1, Key::Literal("~2026.12.9".into()));
        let src = source("-", &[], &op, None).unwrap();
        assert!(
            src.contains("%has (literal 0x392e.3231.2e36.3230.327e) &"),
            "{src}"
        );
        assert!(!src.contains("~2026.12.9"), "{src}");
    }

    #[test]
    fn a_search_carries_only_what_it_uses() {
        let plain = source(
            "-",
            &[],
            &search(None, 1, Key::Atom(Atom::from_u64(1))),
            None,
        )
        .unwrap();
        for arm in [
            "search", "passes", "judge", "reach", "follow", "dig", "unpack", "prune",
        ] {
            assert!(plain.contains(&format!("++  {arm}")), "{arm}: {plain}");
        }
        for arm in ["walk", "census", "gist", "lookup", "literal"] {
            assert!(!plain.contains(&format!("++  {arm}")), "{arm}: {plain}");
        }
        assert!(!plain.contains(".^"), "{plain}");
        // Rows that are links are opened by a scry the inspector wrote.
        let linked = search(Some(Opener::Peers), 1, Key::Atom(Atom::from_u64(1)));
        let linked = source("-", &[], &linked, None).unwrap();
        assert!(linked.contains("%peers (scot %p key) ~)"), "{linked}");
        let census = Op::Census {
            run: Run {
                list: true,
                offset: 0,
                step: 8_000,
            },
            paired: false,
            open: None,
            aim: Aim {
                on_key: true,
                trails: vec![Vec::new()],
            },
        };
        let census = source("-", &[], &census, None).unwrap();
        assert!(
            census.contains("(census (scag 8.000 (slag 0 (as-list q.target))) | ~ [& ~[~]])"),
            "{census}"
        );
        assert!(!census.contains("++  search") && !census.contains("++  prune"));
    }

    #[test]
    fn a_search_with_several_tests_fits_and_one_with_too_many_is_refused() {
        let key = || Key::Literal("~2026.12.9..16.02.50..95db".into());
        let src = source("-", &[], &search(Some(Opener::Chums), 4, key()), None).unwrap();
        assert!(src.len() <= MAX_SOURCE, "{} bytes", src.len());
        let err = source("-", &[], &search(Some(Opener::Chums), 40, key()), None).unwrap_err();
        assert!(err.contains("more than the"), "{err}");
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
            src.contains("(lookup q.target |.([(literal 0x646f.7a7e) 0x7461.6863]) [8 8])"),
            "{src}"
        );
        assert!(src.contains("++  literal") && src.contains("++  find-key"));
        assert!(src.contains("++  scan-key") && src.contains("++  row"));
        assert!(!src.contains("++  walk"));
        assert!(!find("%chat").contains("++  literal"));
    }

    #[test]
    fn an_answer_is_headed_by_its_mug() {
        let op = Op::Reroot { budget: 8 };
        // No mug is 0, so 0 stands for an answer never seen.
        let first = source("-", &[], &op, None).unwrap();
        assert!(first.contains("(tag 0 (root target 8))"), "{first}");
        let again = source("-", &[], &op, Some(1_234_567)).unwrap();
        assert!(again.contains("(tag 1.234.567 (root target 8))"), "{again}");
        // A value read out whole is asked for once, with nothing to compare.
        assert!(!source("-", &[], &Op::Whole, Some(7))
            .unwrap()
            .contains("tag"));
    }

    #[test]
    fn oversized_probes_are_refused() {
        let expr = "a".repeat(MAX_SOURCE);
        assert!(source(&expr, &[], &Op::Reroot { budget: 8 }, None).is_err());
    }
}
