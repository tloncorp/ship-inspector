//! What docs.urbit.org says about the part of the ship being looked at.
//!
//! Pages are fetched as Markdown the first time they are wanted and kept for
//! the life of the program. The only addresses ever requested are the fixed
//! ones the model names and links found in the pages themselves, so nothing
//! about the ship reaches the documentation site.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

pub const SITE: &str = "https://docs.urbit.org";

/// A place in the documentation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Topic {
    /// The page's path on the site, such as `urbit-os/kernel/ames`.
    pub page: String,
    /// A heading on that page, by its anchor or its text. None is the
    /// page's introduction.
    pub section: Option<String>,
}

impl Topic {
    pub fn page(page: &str) -> Topic {
        Topic {
            page: page.into(),
            section: None,
        }
    }

    pub fn section(page: &str, section: &str) -> Topic {
        Topic {
            page: page.into(),
            section: Some(section.into()),
        }
    }

    /// The topic a link on `page` leads to, if it stays on the site.
    pub fn from_link(page: &str, href: &str) -> Option<Topic> {
        let (path, anchor) = match href.split_once('#') {
            Some((path, anchor)) => (path, Some(anchor)),
            None => (href, None),
        };
        let page = if path.is_empty() {
            page
        } else {
            let path = path.strip_prefix(SITE)?.trim_matches('/');
            path.strip_suffix(".md").unwrap_or(path)
        };
        let plain = |text: &str| {
            !text.is_empty()
                && !text.contains("..")
                && text
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "/-_.".contains(c))
        };
        if !plain(page) || anchor.is_some_and(|a| !plain(a)) {
            return None;
        }
        Some(Topic {
            page: page.into(),
            section: anchor.map(str::to_string),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Plain,
    Code,
    Strong,
    Em,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: Style,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    /// A heading inside running text. Pages are cut at theirs instead.
    Head(String),
    Text(Vec<Span>),
    /// A list item, with how deeply it is nested.
    Item(usize, Vec<Span>),
    Code(String),
}

#[derive(Debug)]
pub struct Section {
    pub id: Option<String>,
    pub title: String,
    pub blocks: Vec<Block>,
}

impl Section {
    /// The section as bare text, up to about `limit` characters.
    pub fn plain(&self, limit: usize) -> String {
        let mut out = String::new();
        for block in &self.blocks {
            if out.chars().count() >= limit {
                out.push_str("…\n");
                break;
            }
            let spans = match block {
                Block::Head(title) => {
                    out.push_str(title);
                    out.push('\n');
                    continue;
                }
                Block::Code(code) => {
                    out.push_str(code);
                    out.push('\n');
                    continue;
                }
                Block::Text(spans) => spans,
                Block::Item(_, spans) => {
                    out.push_str("- ");
                    spans
                }
            };
            out.extend(spans.iter().map(|span| span.text.as_str()));
            out.push('\n');
        }
        out
    }
}

/// Markdown that is not a page of the site, such as an answer, as one run of
/// blocks.
pub fn blocks(markdown: &str) -> Vec<Block> {
    let mut out = Vec::new();
    for section in Page::read(markdown, false).sections {
        if !section.title.is_empty() {
            out.push(Block::Head(section.title));
        }
        out.extend(section.blocks);
    }
    out
}

/// A page, cut at its headings. The first section is the introduction.
#[derive(Debug)]
pub struct Page {
    pub title: String,
    pub sections: Vec<Section>,
}

impl Page {
    pub fn parse(markdown: &str) -> Page {
        Page::read(markdown, true)
    }

    /// `site` is whether this is a page of the site, with its trappings.
    fn read(markdown: &str, site: bool) -> Page {
        // The site wraps each page in notes addressed to programs reading it.
        let body = match markdown.find("\n# Agent Instructions") {
            Some(end) if site => &markdown[..end],
            _ => markdown,
        };
        let mut sections = vec![Section {
            id: None,
            title: String::new(),
            blocks: Vec::new(),
        }];
        let mut text = String::new();
        let mut item: Option<(usize, String)> = None;
        let mut code: Option<String> = None;
        let mut preamble = site;
        let mut titled = !site;

        fn flush(sections: &mut [Section], text: &mut String, item: &mut Option<(usize, String)>) {
            let blocks = &mut sections.last_mut().expect("never empty").blocks;
            if let Some((depth, text)) = item.take() {
                blocks.push(Block::Item(depth, inline(&text)));
            }
            if !text.trim().is_empty() {
                blocks.push(Block::Text(inline(text.trim())));
            }
            text.clear();
        }

        for line in body.lines() {
            let trimmed = line.trim();
            if let Some(block) = &mut code {
                if trimmed.starts_with("```") {
                    let done = code.take().expect("checked");
                    let blocks = &mut sections.last_mut().expect("never empty").blocks;
                    blocks.push(Block::Code(done.trim_end().to_string()));
                } else {
                    block.push_str(line);
                    block.push('\n');
                }
                continue;
            }
            if preamble && (trimmed.is_empty() || trimmed.starts_with('>')) {
                continue;
            }
            preamble = false;
            // A quotation is shown as the text it quotes.
            let trimmed = trimmed
                .strip_prefix('>')
                .map(str::trim_start)
                .unwrap_or(trimmed);
            if trimmed.starts_with("```") {
                flush(&mut sections, &mut text, &mut item);
                code = Some(String::new());
                continue;
            }
            let rule = trimmed.len() >= 3
                && (trimmed.chars().all(|c| c == '*') || trimmed.chars().all(|c| c == '-'));
            if trimmed.is_empty() || rule || trimmed.starts_with("{%") {
                flush(&mut sections, &mut text, &mut item);
                continue;
            }
            let level = trimmed.chars().take_while(|&c| c == '#').count();
            if (1..=6).contains(&level) && trimmed[level..].starts_with(' ') {
                flush(&mut sections, &mut text, &mut item);
                let heading = &trimmed[level + 1..];
                let title = plain(heading);
                if level == 1 && !titled {
                    titled = true;
                    sections[0].title = title;
                } else {
                    sections.push(Section {
                        id: attribute(heading, "id"),
                        title,
                        blocks: Vec::new(),
                    });
                }
                continue;
            }
            if trimmed.starts_with('|') {
                flush(&mut sections, &mut text, &mut item);
                let cells: Vec<&str> = trimmed
                    .trim_matches('|')
                    .split('|')
                    .map(str::trim)
                    .filter(|cell| !cell.is_empty())
                    .collect();
                if !cells
                    .iter()
                    .all(|cell| cell.chars().all(|c| "-: ".contains(c)))
                {
                    text.push_str(&cells.join("  ·  "));
                    flush(&mut sections, &mut text, &mut item);
                }
                continue;
            }
            if trimmed.starts_with('<') && !trimmed.starts_with("<a") {
                // Figures and other raw HTML have nothing to show as text.
                continue;
            }
            let indent = line.len() - line.trim_start().len();
            let bullet = ["* ", "- ", "+ "]
                .iter()
                .find_map(|mark| trimmed.strip_prefix(mark))
                .or_else(|| {
                    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
                    (digits > 0)
                        .then(|| trimmed[digits..].strip_prefix(". "))
                        .flatten()
                });
            if let Some(rest) = bullet {
                flush(&mut sections, &mut text, &mut item);
                item = Some((indent / 2, rest.to_string()));
            } else if let Some((_, text)) = &mut item {
                text.push(' ');
                text.push_str(trimmed);
            } else {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(trimmed);
            }
        }
        flush(&mut sections, &mut text, &mut item);
        if let Some(open) = code {
            // Still being written, as an answer is while it arrives.
            let blocks = &mut sections.last_mut().expect("never empty").blocks;
            blocks.push(Block::Code(open.trim_end().to_string()));
        }

        // The first paragraph is the page's one-line description for search
        // engines; when the page goes on to introduce itself, it is noise.
        let intro = &mut sections[0].blocks;
        if site && intro.len() > 1 && matches!(intro[0], Block::Text(_)) {
            intro.remove(0);
        }
        let title = sections[0].title.clone();
        Page { title, sections }
    }

    /// The section a topic names, if it is here and has anything to say.
    pub fn locate(&self, section: Option<&str>) -> Option<usize> {
        let index = match section {
            None => 0,
            Some(key) => self
                .sections
                .iter()
                .position(|s| s.id.as_deref() == Some(key) || s.title == key)?,
        };
        (!self.sections[index].blocks.is_empty()).then_some(index)
    }
}

/// The value of an HTML attribute somewhere in `text`.
fn attribute(text: &str, name: &str) -> Option<String> {
    let start = text.find(&format!("{name}=\""))? + name.len() + 2;
    let end = text[start..].find('"')?;
    Some(text[start..start + end].to_string())
}

/// A line of Markdown as bare text.
fn plain(text: &str) -> String {
    let spans = inline(text);
    let joined: String = spans.iter().map(|span| span.text.as_str()).collect();
    joined.trim().to_string()
}

/// Split a paragraph into runs of one style.
pub fn inline(text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    scan(text, Style::Plain, None, &mut spans);
    // Neighbouring runs of the same kind read better as one.
    let mut merged: Vec<Span> = Vec::new();
    for span in spans {
        match merged.last_mut() {
            Some(last) if last.style == span.style && last.link == span.link => {
                last.text.push_str(&span.text)
            }
            _ => merged.push(span),
        }
    }
    merged
}

fn scan(text: &str, style: Style, link: Option<&str>, out: &mut Vec<Span>) {
    let push = |text: &str, style: Style, out: &mut Vec<Span>| {
        if !text.is_empty() {
            out.push(Span {
                text: text.to_string(),
                style,
                link: link.map(str::to_string),
            });
        }
    };
    let mut run = String::new();
    let mut rest = text;
    while let Some(ch) = rest.chars().next() {
        let after = &rest[ch.len_utf8()..];
        match ch {
            '\\' => {
                // An escaped mark is the mark itself.
                if let Some(next) = after.chars().next() {
                    run.push(next);
                    rest = &after[next.len_utf8()..];
                    continue;
                }
            }
            '`' => {
                if let Some(end) = after.find('`') {
                    push(&run, style, out);
                    run.clear();
                    push(&after[..end], Style::Code, out);
                    rest = &after[end + 1..];
                    continue;
                }
            }
            '!' if after.starts_with('[') => {
                // An image: nothing to show.
                if let Some((_, _, tail)) = bracketed(after) {
                    rest = tail;
                    continue;
                }
            }
            '[' => {
                if let Some((label, href, tail)) = bracketed(rest) {
                    push(&run, style, out);
                    run.clear();
                    scan(label, style, Some(href), out);
                    rest = tail;
                    continue;
                }
            }
            '*' => {
                let (mark, inner) = if after.starts_with('*') {
                    ("**", Style::Strong)
                } else {
                    ("*", Style::Em)
                };
                let body = &rest[mark.len()..];
                let opens = body.chars().next().is_some_and(|c| !c.is_whitespace());
                if let (true, Some(end)) = (opens, body.find(mark)) {
                    push(&run, style, out);
                    run.clear();
                    scan(&body[..end], inner, link, out);
                    rest = &body[end + mark.len()..];
                    continue;
                }
            }
            '<' if after.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/') => {
                if let Some(end) = after.find('>') {
                    rest = &after[end + 1..];
                    continue;
                }
            }
            '&' => {
                let entity = [
                    ("&nbsp;", " "),
                    ("&#x20;", " "),
                    ("&amp;", "&"),
                    ("&lt;", "<"),
                    ("&gt;", ">"),
                    ("&quot;", "\""),
                ]
                .iter()
                .find(|(name, _)| rest.starts_with(name));
                if let Some((name, value)) = entity {
                    run.push_str(value);
                    rest = &rest[name.len()..];
                    continue;
                }
            }
            _ => {}
        }
        run.push(ch);
        rest = after;
    }
    push(&run, style, out);
}

/// `[label](href)` at the start of `text`, and what follows it.
fn bracketed(text: &str) -> Option<(&str, &str, &str)> {
    let mut depth = 0;
    let mut close = None;
    for (i, ch) in text.char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let after = text[close + 1..].strip_prefix('(')?;
    let end = after.find(')')?;
    Some((&text[1..close], &after[..end], &after[end + 1..]))
}

enum Fetched {
    Loading,
    Ready(Arc<Page>),
    Failed(String),
}

/// What there is to show for a list of topics.
pub enum View {
    /// Nothing in the documentation covers this.
    Nothing,
    Loading,
    Ready {
        page: Arc<Page>,
        section: usize,
        topic: Topic,
    },
    Failed(String),
}

pub struct Docs {
    tx: Sender<String>,
    rx: Receiver<(String, Result<String, String>)>,
    pages: HashMap<String, Fetched>,
}

impl Docs {
    /// `wake` is called from another thread whenever a page arrives.
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Docs {
        let (tx, wanted) = channel::<String>();
        let (fetched, rx) = channel();
        std::thread::spawn(move || {
            let agent = ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(20)))
                .http_status_as_error(false)
                .build()
                .new_agent();
            for page in wanted {
                let result = fetch(&agent, &page);
                if fetched.send((page, result)).is_err() {
                    return;
                }
                wake();
            }
        });
        Docs {
            tx,
            rx,
            pages: HashMap::new(),
        }
    }

    /// The first of `topics` the documentation has, fetching pages as needed.
    pub fn look(&mut self, topics: &[Topic]) -> View {
        while let Ok((page, result)) = self.rx.try_recv() {
            let fetched = match result {
                Ok(markdown) => Fetched::Ready(Arc::new(Page::parse(&markdown))),
                Err(err) => Fetched::Failed(err),
            };
            self.pages.insert(page, fetched);
        }
        let mut failure = None;
        for topic in topics {
            match self.pages.get(&topic.page) {
                None => {
                    self.pages.insert(topic.page.clone(), Fetched::Loading);
                    let _ = self.tx.send(topic.page.clone());
                    return View::Loading;
                }
                Some(Fetched::Loading) => return View::Loading,
                Some(Fetched::Failed(err)) => {
                    failure.get_or_insert_with(|| err.clone());
                }
                Some(Fetched::Ready(page)) => {
                    if let Some(section) = page.locate(topic.section.as_deref()) {
                        return View::Ready {
                            page: page.clone(),
                            section,
                            topic: topic.clone(),
                        };
                    }
                }
            }
        }
        match failure {
            Some(err) => View::Failed(err),
            None => View::Nothing,
        }
    }

    /// What `look` would show, but only from pages already fetched: this
    /// never asks the site for anything.
    pub fn peek(&self, topics: &[Topic]) -> Option<(Arc<Page>, usize, Topic)> {
        topics
            .iter()
            .find_map(|topic| match self.pages.get(&topic.page) {
                Some(Fetched::Ready(page)) => page
                    .locate(topic.section.as_deref())
                    .map(|section| (page.clone(), section, topic.clone())),
                _ => None,
            })
    }

    /// Forget failures, so the next look tries those pages again.
    pub fn retry(&mut self) {
        self.pages
            .retain(|_, fetched| !matches!(fetched, Fetched::Failed(_)));
    }
}

fn fetch(agent: &ureq::Agent, page: &str) -> Result<String, String> {
    let mut response = agent
        .get(format!("{SITE}/{page}.md"))
        .header("accept", "text/markdown")
        .call()
        .map_err(|err| err.to_string())?;
    match response.status().as_u16() {
        200 => response
            .body_mut()
            .read_to_string()
            .map_err(|err| err.to_string()),
        status => Err(format!("the site answered HTTP {status}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "\
> For the complete documentation index, see [llms.txt](https://docs.urbit.org/llms.txt).

# Ames Data Types

Ames data type reference.

This document describes the data types for Ames.

## `$qos` <a href=\"#qos\" id=\"qos\"></a>

```hoon
+$  qos
  [?(%live %dead %unborn) last-contact=@da]
```

Quality of service; how is the connection
to a peer doing?

* `%live` - Peer is ok.
* `last-contact` - Last time Ames heard from the peer,
  or when we started tracking.

***

#### `+on-poke`

{% hint style=\"info\" %}
See [`$bone`](#bone) and *also* [Gall](https://docs.urbit.org/urbit-os/kernel/gall.md#agent).
{% endhint %}

| Arm | Does |
| --- | ---- |
| `+on-init` | Starts \\[once] |


---

# Agent Instructions
This documentation is published with GitBook.
";

    fn text(spans: &[Span]) -> String {
        spans.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn pages_are_cut_at_headings() {
        let page = Page::parse(PAGE);
        assert_eq!(page.title, "Ames Data Types");
        assert_eq!(page.sections.len(), 3);
        // The search-engine description goes; the real introduction stays.
        let Block::Text(intro) = &page.sections[0].blocks[0] else {
            panic!()
        };
        assert_eq!(
            text(intro),
            "This document describes the data types for Ames."
        );
        assert_eq!(page.sections[0].blocks.len(), 1);

        let qos = &page.sections[page.locate(Some("qos")).unwrap()];
        assert_eq!(qos.title, "$qos");
        assert_eq!(qos.id.as_deref(), Some("qos"));
        assert_eq!(
            qos.blocks[0],
            Block::Code("+$  qos\n  [?(%live %dead %unborn) last-contact=@da]".into())
        );
        let Block::Text(said) = &qos.blocks[1] else {
            panic!()
        };
        assert_eq!(
            text(said),
            "Quality of service; how is the connection to a peer doing?"
        );
        let Block::Item(0, last) = &qos.blocks[3] else {
            panic!()
        };
        assert_eq!(
            text(last),
            "last-contact - Last time Ames heard from the peer, or when we started tracking."
        );
        assert_eq!(qos.blocks.len(), 4);
    }

    #[test]
    fn sections_are_found_by_anchor_or_title() {
        let page = Page::parse(PAGE);
        assert_eq!(page.locate(None), Some(0));
        assert_eq!(page.locate(Some("qos")), Some(1));
        assert_eq!(page.locate(Some("+on-poke")), Some(2));
        assert_eq!(page.locate(Some("ossuary")), None);
        // Nothing of the site's notes to programs is kept.
        let all = format!("{page:?}");
        assert!(!all.contains("GitBook") && !all.contains("llms.txt"));
    }

    #[test]
    fn inline_marks_become_spans() {
        let page = Page::parse(PAGE);
        let arm = &page.sections[2];
        let Block::Text(spans) = &arm.blocks[0] else {
            panic!()
        };
        assert_eq!(text(spans), "See $bone and also Gall.");
        let bone = spans.iter().find(|s| s.text == "$bone").unwrap();
        assert_eq!(
            (bone.style, bone.link.as_deref()),
            (Style::Code, Some("#bone"))
        );
        let also = spans.iter().find(|s| s.text == "also").unwrap();
        assert_eq!(also.style, Style::Em);
        let Block::Text(row) = &arm.blocks[1] else {
            panic!()
        };
        assert_eq!(text(row), "Arm  ·  Does");
        let Block::Text(row) = &arm.blocks[2] else {
            panic!()
        };
        assert_eq!(text(row), "+on-init  ·  Starts [once]");
    }

    #[test]
    fn links_stay_on_the_site() {
        let here = "urbit-os/kernel/ames/data-types";
        assert_eq!(
            Topic::from_link(here, "#bone"),
            Some(Topic::section(here, "bone"))
        );
        assert_eq!(
            Topic::from_link(here, "https://docs.urbit.org/urbit-os/kernel/gall.md#agent"),
            Some(Topic::section("urbit-os/kernel/gall", "agent"))
        );
        assert_eq!(
            Topic::from_link(here, "https://docs.urbit.org/hoon/rune/bar"),
            Some(Topic::page("hoon/rune/bar"))
        );
        assert_eq!(Topic::from_link(here, "https://example.com/x.md"), None);
        assert_eq!(
            Topic::from_link(here, "https://docs.urbit.org/a/../b?ask=x"),
            None
        );
        assert_eq!(Topic::from_link(here, "../gall.md"), None);
    }
}
