//! The types of the events `lib/verb` emits, written out by hand.
//!
//! Events arrive as bare nouns over a subscription, so there is no vase to ask
//! the ship to describe. These mirror `sur/verb.hoon`.

use std::collections::HashMap;
use std::sync::Arc;

use crate::noun::Atom;
use crate::wine::{Cape, Wine};

fn mato(aura: &str) -> Arc<Wine> {
    Arc::new(Wine::Mato(aura.into()))
}

fn face(name: &str, wine: Arc<Wine>) -> Arc<Wine> {
    Arc::new(Wine::Face(name.into(), wine))
}

fn tag(name: &str) -> Arc<Wine> {
    Arc::new(Wine::Pear("tas".into(), Atom::from_str(name)))
}

fn null() -> Arc<Wine> {
    Arc::new(Wine::Pear("n".into(), Atom::from_u64(0)))
}

fn plot(items: Vec<Arc<Wine>>) -> Arc<Wine> {
    Arc::new(Wine::Plot(items))
}

fn union(items: Vec<Arc<Wine>>) -> Arc<Wine> {
    Arc::new(Wine::Bcwt(items))
}

fn path() -> Arc<Wine> {
    Arc::new(Wine::Path)
}

fn cape(top: Arc<Wine>) -> Cape {
    Cape {
        stops: HashMap::new(),
        top,
    }
}

/// `event:verb`, from `/verb/events`.
pub fn event() -> Cape {
    let tas = || mato("tas");
    cape(union(vec![
        plot(vec![tag("on-init"), null()]),
        plot(vec![tag("on-load"), null()]),
        plot(vec![tag("on-poke"), face("mark", tas())]),
        plot(vec![tag("on-watch"), face("path", path())]),
        plot(vec![tag("on-leave"), face("path", path())]),
        plot(vec![
            tag("on-agent"),
            face("wire", path()),
            face("sign", tas()),
        ]),
        plot(vec![
            tag("on-arvo"),
            face("wire", path()),
            face("vane", tas()),
            face("sign", tas()),
        ]),
        plot(vec![tag("on-fail"), face("term", tas())]),
    ]))
}

/// `event-plus:verb`, from `/verb/events-plus`.
pub fn event_plus() -> Cape {
    let tas = || mato("tas");
    let mug = || face("mug", mato("ux"));
    let wire = || face("wire", path());
    let gill = || face("gill", plot(vec![face("p", mato("p")), face("q", tas())]));
    let paths = || face("paths", Arc::new(Wine::List(path())));
    let sign = union(vec![
        plot(vec![tag("poke-ack"), face("ack", mato("f"))]),
        plot(vec![tag("watch-ack"), face("ack", mato("f"))]),
        plot(vec![tag("kick"), null()]),
        plot(vec![tag("fact"), face("mark", tas()), mug()]),
    ]);
    let cause = || {
        face(
            "cause",
            union(vec![
                plot(vec![tag("on-init"), null()]),
                plot(vec![tag("on-load"), null()]),
                plot(vec![tag("on-poke"), face("mark", tas()), mug()]),
                plot(vec![tag("on-watch"), face("path", path())]),
                plot(vec![tag("on-leave"), face("path", path())]),
                plot(vec![tag("on-agent"), wire(), face("sign", sign.clone())]),
                plot(vec![
                    tag("on-arvo"),
                    wire(),
                    face("vane", tas()),
                    face("sign", tas()),
                ]),
                plot(vec![tag("on-fail"), face("term", tas())]),
            ]),
        )
    };
    let effect = union(vec![
        plot(vec![
            tag("poke"),
            wire(),
            gill(),
            face("mark", tas()),
            mug(),
        ]),
        plot(vec![tag("watch"), wire(), gill(), face("path", path())]),
        plot(vec![tag("leave"), wire(), gill()]),
        plot(vec![tag("fact"), paths(), face("mark", tas()), mug()]),
        plot(vec![tag("kick"), paths()]),
        plot(vec![
            tag("arvo"),
            wire(),
            face("vane", tas()),
            face("task", tas()),
        ]),
    ]);
    let effects = || face("effects", Arc::new(Wine::List(effect.clone())));
    let head = || {
        vec![
            face("act", mato("ud")),
            face("now", mato("da")),
            face("src", mato("p")),
        ]
    };
    // Older copies of the library have no `sap`. A provenance path can never
    // pass for a cause, so trying that shape first tells the two apart.
    let before_sap = plot([head(), vec![cause(), effects()]].concat());
    let with_sap = plot([head(), vec![face("sap", path()), cause(), effects()]].concat());
    cape(union(vec![before_sap, with_sap]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::noun::Noun;
    use crate::wine::{Kind, P};

    fn knots(items: &[&str]) -> Noun {
        Noun::list_of(items.iter().map(|k| Noun::cord(k)))
    }

    fn fields(cape: &Cape, noun: &Noun) -> Vec<String> {
        let seen = cape.see(&cape.top, &P::whole(noun));
        assert_eq!(cape.kind(&seen), Kind::Tuple);
        cape.fields(&seen)
            .into_iter()
            .map(|f| f.name.unwrap_or_default())
            .collect()
    }

    #[test]
    fn both_shapes_of_event_plus_are_told_apart() {
        let cape = event_plus();
        let cause = Noun::cell(Noun::cord("on-watch"), knots(&["some", "path"]));
        let rest = Noun::cell(cause, Noun::from_u64(0));
        let head = |tail: Noun| {
            Noun::cell(
                Noun::from_u64(7),
                Noun::cell(Noun::from_u64(1), Noun::cell(Noun::from_u64(0), tail)),
            )
        };
        let old = head(rest.clone());
        assert_eq!(
            fields(&cape, &old),
            ["act", "now", "src", "cause", "effects"]
        );
        for sap in [knots(&["gall", "dojo"]), knots(&[])] {
            let new = head(Noun::cell(sap, rest.clone()));
            assert_eq!(
                fields(&cape, &new),
                ["act", "now", "src", "sap", "cause", "effects"]
            );
        }
    }

    #[test]
    fn simple_events_render() {
        let cape = event();
        let noun = Noun::cell(Noun::cord("on-poke"), Noun::cord("chat-action"));
        assert_eq!(
            cape.render(&cape.top, &P::whole(&noun), 80),
            "[%on-poke mark=%chat-action]"
        );
    }
}
