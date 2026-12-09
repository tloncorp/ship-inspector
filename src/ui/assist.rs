//! The assistant's panel on the right of the window, and its settings.

use std::sync::mpsc::{channel, Receiver};

use eframe::egui::{KeyboardShortcut, Layout, Modifiers};

use super::*;
use crate::chat::{self, Assistant, Conversation, Event, Offer};
use crate::settings::{key_in, Provider, Settings, DEFAULT_MODEL};

/// How much of the documentation for the selection goes with a question, in
/// characters.
const DOCS_EXCERPT: usize = 2_500;
const INTRO: &str = "Ask about what you have selected. The assistant can look up more on your \
    ship to answer, but it can't change anything.";
const SUGGESTIONS: [&str; 3] = [
    "What am I looking at?",
    "Is anything here out of the ordinary?",
    "How does this relate to the rest of the ship?",
];
const BLIND: &str =
    "This model can't look things up on your ship. It only sees what you have selected.";
const KEYS_PAGE: &str = "https://openrouter.ai/keys";

/// What the settings say of a command-line assistant.
struct Setup {
    /// What it gets when it runs as the user's own.
    gets: &'static str,
    /// What still holds it back then.
    held: &'static str,
    /// When that is safe enough to turn on.
    safe: &'static str,
    /// What it is left with otherwise.
    off: &'static str,
}

fn setup(provider: Provider) -> Setup {
    match provider {
        Provider::Codex => Setup {
            gets: "that project's AGENTS.md and your Codex settings, skills, plugins and MCP servers.",
            held: "Your Codex settings still apply, including the sandbox. Anything that needs your approval is skipped, because it can't ask you from here.",
            safe: "Turn this on only if Codex needs your approval to change files or use the network.",
            off: "When this is off, Codex can read your ship but can't run commands, change files or use the web.",
        },
        Provider::Antigravity => Setup {
            gets: "that project's instruction files and your skills, plugins and MCP servers.",
            held: "Your Antigravity permissions still apply. It may read and change files in that folder without asking. Anything that does need your approval is skipped, because it can't ask you from here.",
            safe: "Turn this on only if Antigravity needs your approval to run commands, and pick a folder you can restore, such as a git repository.",
            off: "When this is off, Antigravity works in an empty folder. It can read your ship and search the web, but can't run commands or use your files.",
        },
        Provider::Claude | Provider::OpenRouter => Setup {
            gets: "that project's CLAUDE.md and your memory, skills, MCP servers and tools.",
            held: "Your Claude Code permissions still apply. Anything that needs your approval is skipped, because it can't ask you from here.",
            safe: "Turn this on only if Claude Code needs your approval to run commands or use the network.",
            off: "When this is off, Claude Code can read your ship but can't use your files, skills or other tools.",
        },
    }
}

enum Part {
    /// Some of the answer, and the blocks it is drawn as.
    Text {
        raw: String,
        blocks: Vec<Block>,
    },
    /// A part of the ship the model read.
    Look(&'static str, Vec<String>),
    Note(&'static str),
}

enum Outcome {
    Writing,
    Done(Option<f64>),
    Stopped,
    Failed(String),
}

enum Entry {
    Question { text: String, about: String },
    Answer { parts: Vec<Part>, outcome: Outcome },
}

/// The models the service has, which are asked for when the settings open.
enum Offers {
    Unasked,
    Loading(Receiver<Result<Vec<Offer>, String>>),
    Ready(Vec<Offer>),
    Failed(String),
}

/// The settings as they are being edited.
struct Dialog {
    provider: Provider,
    key: String,
    model: String,
    own_setup: bool,
    folder: String,
    /// The model has been typed in, so the list shows what matches it.
    searching: bool,
    /// Scroll the list to the model chosen.
    reveal: bool,
}

struct Running {
    id: u64,
    stop: Arc<AtomicBool>,
}

/// Something asked for with a click, carried out once the panel is drawn.
enum Wish {
    Ask(String),
    Retry,
    Stop,
    Fresh,
    Settings,
    Copy(String),
    Open(String),
}

pub(super) struct Chat {
    pub(super) open: bool,
    settings: Settings,
    assistant: Assistant,
    /// The conversation as shown, and as the model is sent it.
    entries: Vec<Entry>,
    talk: Conversation,
    input: String,
    /// Put the cursor in the question field.
    focus: bool,
    running: Option<Running>,
    asked: u64,
    /// Questions from the command line, asked one after another once the
    /// selection has loaded.
    waiting: VecDeque<String>,
    calm: u32,
    dialog: Option<Dialog>,
    offers: Offers,
    /// A model found not to take tools, which is not offered them again.
    blind: Option<String>,
}

impl Chat {
    pub(super) fn new(ctx: &egui::Context, options: &Options) -> Chat {
        let wake = ctx.clone();
        Chat {
            open: !options.ask.is_empty(),
            settings: Settings::load(),
            assistant: Assistant::new(Arc::new(move || wake.request_repaint())),
            entries: Vec::new(),
            talk: Conversation::default(),
            input: String::new(),
            focus: false,
            running: None,
            asked: 0,
            waiting: options.ask.iter().cloned().collect(),
            calm: 0,
            dialog: None,
            offers: Offers::Unasked,
            blind: None,
        }
    }

    pub(super) fn toggle(&mut self) {
        self.open = !self.open;
        self.focus = self.open;
    }

    pub(super) fn in_settings(&self) -> bool {
        self.dialog.is_some()
    }

    /// Whether something is under way that a picture of the window should
    /// wait for. An answer being written is not, to the `impatient`.
    pub(super) fn busy(&self, impatient: bool) -> bool {
        let answering = self.running.is_some() || !self.waiting.is_empty();
        (answering && !impatient) || matches!(self.offers, Offers::Loading(_))
    }

    /// End the conversation and whatever answer is being written.
    pub(super) fn clear(&mut self) {
        self.stop();
        self.entries.clear();
        self.talk = Conversation::default();
    }

    fn stop(&mut self) {
        let Some(running) = self.running.take() else {
            return;
        };
        running.stop.store(true, Ordering::Relaxed);
        let Some(Entry::Answer { parts, outcome }) = self.entries.last_mut() else {
            return;
        };
        *outcome = Outcome::Stopped;
        self.talk.stopped(&said(parts));
    }

    fn absorb(&mut self, id: u64, event: Event) {
        if self.running.as_ref().is_none_or(|running| running.id != id) {
            return;
        }
        let Some(Entry::Answer { parts, outcome }) = self.entries.last_mut() else {
            return;
        };
        match event {
            Event::Text(text) => match parts.last_mut() {
                Some(Part::Text { raw, blocks: drawn }) => {
                    raw.push_str(&text);
                    *drawn = blocks(raw);
                }
                _ => parts.push(Part::Text {
                    blocks: blocks(&text),
                    raw: text,
                }),
            },
            Event::Look(verb, path) => parts.push(Part::Look(verb, path)),
            Event::Blind => {
                parts.push(Part::Note(BLIND));
                self.blind = Some(self.settings.model.clone());
            }
            Event::Done { messages, cost } => {
                *outcome = Outcome::Done(cost);
                self.talk.answered(messages);
                self.running = None;
            }
            Event::Failed(err) => {
                *outcome = Outcome::Failed(err);
                self.talk.failed();
                self.running = None;
            }
        }
    }

    /// Whether to offer the model the ship to read.
    fn tools(&self) -> bool {
        if self.settings.provider != Provider::OpenRouter {
            return true;
        }
        let model = &self.settings.model;
        if self.blind.as_ref() == Some(model) {
            return false;
        }
        match &self.offers {
            Offers::Ready(list) => list
                .iter()
                .find(|offer| offer.id == *model)
                .is_none_or(|offer| offer.tools),
            _ => true,
        }
    }
}

/// An answer's text as blocks to draw. Only a link into the documentation
/// can be clicked. What the model reads on the ship is partly written by
/// other ships, and may talk it into offering a link that carries what it
/// read away with it; any other link is shown as text, address and all.
fn blocks(raw: &str) -> Vec<Block> {
    let mut blocks = docs::blocks(raw);
    for block in &mut blocks {
        let (Block::Text(spans) | Block::Item(_, spans)) = block else {
            continue;
        };
        for span in spans {
            let trusted = |href: &String| href.starts_with(&format!("{}/", docs::SITE));
            if let Some(href) = span.link.take_if(|href| !trusted(href)) {
                if span.text != href {
                    span.text = format!("{} ({href})", span.text);
                }
            }
        }
    }
    blocks
}

/// The text of an answer, without what was looked up along the way.
fn said(parts: &[Part]) -> String {
    let texts = parts.iter().filter_map(|part| match part {
        Part::Text { raw, .. } => Some(raw.trim()),
        _ => None,
    });
    texts.collect::<Vec<_>>().join("\n\n")
}

fn money(cost: f64) -> String {
    if cost >= 1.0 {
        format!("${cost:.2}")
    } else if cost >= 0.0001 {
        format!("${cost:.4}")
    } else {
        "under $0.0001".into()
    }
}

/// What a model costs, in dollars for a million tokens in and out.
fn price(offer: &Offer) -> String {
    let dollars = |value: f64| {
        if value.fract() == 0.0 {
            format!("${value:.0}")
        } else if (value * 100.0).fract().abs() < 1e-6 {
            format!("${value:.2}")
        } else {
            format!("${value:.3}")
        }
    };
    match offer.price {
        Some((ins, outs)) if ins == 0.0 && outs == 0.0 => "free".into(),
        Some((ins, outs)) => format!("{} / {}", dollars(ins), dollars(outs)),
        None => String::new(),
    }
}

impl App {
    /// Take in what the assistant has said since the last frame.
    pub(super) fn chat_tick(&mut self, ctx: &egui::Context) {
        while let Some((id, event)) = self.chat.assistant.poll() {
            self.chat.absorb(id, event);
        }
        if self.chat.waiting.is_empty() || self.chat.running.is_some() {
            return;
        }
        // A question from the command line is about --select, so it waits
        // for that to load, and for the documentation that goes with it.
        let calm = !self.model.busy() && self.pending_go.is_none() && !self.docs_busy;
        self.chat.calm = if calm { self.chat.calm + 1 } else { 0 };
        if self.chat.calm > 3 {
            let text = self.chat.waiting.pop_front().unwrap_or_default();
            self.ask(&text, ctx);
        } else {
            ctx.request_repaint();
        }
    }

    fn ask(&mut self, text: &str, ctx: &egui::Context) {
        let text = text.trim();
        let Conn::Online { name, .. } = &self.model.conn else {
            return;
        };
        if text.is_empty() || self.chat.running.is_some() {
            return;
        }
        let Some(key) = self.chat.settings.api_key() else {
            self.chat.input = text.to_string();
            self.open_settings(ctx);
            return;
        };
        let docs = self
            .docs
            .peek(&self.model.topics())
            .map(|(page, section, topic)| {
                (
                    Self::docs_url(&page, section, &topic),
                    page.sections[section].plain(DOCS_EXCERPT),
                )
            });
        let ship = format!("~{name}");
        let chat = &mut self.chat;
        let messages = chat
            .talk
            .ask(&ship, chat::snapshot(&self.model), docs, text);
        let stop = Arc::new(AtomicBool::new(false));
        chat.asked += 1;
        chat.assistant.ask(chat::Ask {
            id: chat.asked,
            provider: chat.settings.provider,
            key,
            base: chat.settings.base().to_string(),
            model: chat.settings.model.clone(),
            messages,
            tools: chat.tools(),
            own: chat.settings.own_folder(),
            login: chat::Login {
                url: self.url.clone(),
                code: self.code.clone(),
                insecure: self.insecure,
            },
            stop: stop.clone(),
        });
        chat.running = Some(Running {
            id: chat.asked,
            stop,
        });
        chat.entries.push(Entry::Question {
            text: text.to_string(),
            about: self.model.location().join(" › "),
        });
        chat.entries.push(Entry::Answer {
            parts: Vec::new(),
            outcome: Outcome::Writing,
        });
    }

    /// Ask the last question again, after it failed.
    fn retry(&mut self, ctx: &egui::Context) {
        let entries = &mut self.chat.entries;
        if !matches!(
            entries.last(),
            Some(Entry::Answer {
                outcome: Outcome::Failed(_),
                ..
            })
        ) {
            return;
        }
        entries.pop();
        if let Some(Entry::Question { text, .. }) = entries.pop() {
            self.ask(&text, ctx);
        }
    }

    pub(super) fn open_settings(&mut self, ctx: &egui::Context) {
        let chat = &mut self.chat;
        chat.dialog = Some(Dialog {
            provider: chat.settings.provider,
            key: chat.settings.key.clone(),
            model: chat.settings.model.clone(),
            own_setup: chat.settings.own_setup,
            folder: chat.settings.folder.clone(),
            searching: false,
            reveal: true,
        });
        if chat.settings.provider == Provider::OpenRouter
            && matches!(chat.offers, Offers::Unasked | Offers::Failed(_))
        {
            let (tx, rx) = channel();
            let (base, wake) = (chat.settings.base().to_string(), ctx.clone());
            std::thread::spawn(move || {
                let _ = tx.send(chat::models(&base));
                wake.request_repaint();
            });
            chat.offers = Offers::Loading(rx);
        }
    }

    // ---- panel -----------------------------------------------------------

    pub(super) fn chat_panel(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let ctx = ui.ctx().clone();
        let mut wish = None;
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        Panel::top("assistant-bar")
            .exact_size(TOOLBAR)
            .frame(Frame::new().fill(pal.toolbar))
            .show_separator_line(false)
            .show(ui, |ui| self.chat_bar(ui, &mut wish));
        Panel::bottom("assistant-ask")
            .frame(Frame::new().fill(pal.window))
            .show_separator_line(false)
            .show(ui, |ui| self.chat_field(ui, &mut wish));
        egui::CentralPanel::default()
            .frame(Frame::new().fill(pal.window))
            .show(ui, |ui| self.chat_log(ui, &mut wish));
        match wish {
            Some(Wish::Ask(text)) => self.ask(&text, &ctx),
            Some(Wish::Retry) => self.retry(&ctx),
            Some(Wish::Stop) => self.chat.stop(),
            Some(Wish::Fresh) => {
                self.chat.clear();
                self.chat.focus = true;
            }
            Some(Wish::Settings) => self.open_settings(&ctx),
            Some(Wish::Copy(text)) => {
                ctx.copy_text(text);
                self.toast = Some(("Copied".into(), false, Instant::now()));
            }
            Some(Wish::Open(href)) => ctx.open_url(egui::OpenUrl::new_tab(href)),
            None => {}
        }
    }

    fn chat_bar(&mut self, ui: &mut Ui, wish: &mut Option<Wish>) {
        let pal = self.pal;
        let rect = ui.max_rect();
        let mid = rect.center().y;
        ui.painter().hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, pal.separator),
        );
        let square = |x: f32| Rect::from_center_size(pos2(x, mid), vec2(28.0, 28.0));
        let mut right = rect.right() - 24.0;
        if self.icon_button(
            ui,
            square(right),
            Glyph::Settings,
            true,
            "Assistant settings",
        ) {
            *wish = Some(Wish::Settings);
        }
        right -= 30.0;
        let any = !self.chat.entries.is_empty();
        if self.icon_button(ui, square(right), Glyph::Compose, any, "New chat") {
            *wish = Some(Wish::Fresh);
        }
        let left = rect.left() + 16.0;
        let title = Self::line(ui, &[("Assistant", pal.text)], 15.0, right - 20.0 - left);
        let y = mid - title.size().y / 2.0;
        // Struck twice, as the toolbar's title is.
        ui.painter().galley(pos2(left, y), title.clone(), pal.text);
        ui.painter().galley(pos2(left + 0.5, y), title, pal.text);
    }

    fn chat_log(&mut self, ui: &mut Ui, wish: &mut Option<Wish>) {
        let pal = self.pal;
        if self.chat.entries.is_empty() {
            self.chat_welcome(ui, wish);
            return;
        }
        let entries = &self.chat.entries;
        let margin = Margin {
            left: 14,
            right: 14,
            top: 14,
            bottom: 10,
        };
        ScrollArea::vertical()
            .id_salt("assistant-log")
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                Frame::new().inner_margin(margin).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(0.0, 8.0);
                    for (i, entry) in entries.iter().enumerate() {
                        match entry {
                            Entry::Question { text, about } => {
                                if i != 0 {
                                    ui.add_space(10.0);
                                }
                                Self::chat_question(ui, text, about, pal);
                            }
                            Entry::Answer { parts, outcome } => {
                                let last = i + 1 == entries.len();
                                Self::chat_answer(ui, parts, outcome, pal, last, wish);
                            }
                        }
                    }
                });
            });
    }

    fn chat_welcome(&mut self, ui: &mut Ui, wish: &mut Option<Wish>) {
        let pal = self.pal;
        let ready = self.chat.settings.api_key().is_some();
        let note = |ui: &mut Ui, text: &str| {
            ui.add(egui::Label::new(RichText::new(text).size(12.0).color(pal.dim)).wrap());
        };
        Frame::new()
            .inner_margin(Margin::symmetric(24, 0))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                ui.add_space((ui.available_height() * 0.14).max(16.0));
                ui.vertical_centered(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
                    icons::glyph(ui.painter(), Glyph::Chat, rect, pal.faint);
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new("Ask about this ship")
                            .size(15.0)
                            .color(pal.text),
                    );
                    note(ui, INTRO);
                    ui.add_space(10.0);
                    if !ready {
                        note(ui, "To get started, choose a provider for the assistant.");
                        ui.add_space(2.0);
                        let button =
                            egui::Button::new(RichText::new("Set Up…").color(pal.on_accent))
                                .fill(pal.accent)
                                .stroke(Stroke::NONE)
                                .min_size(vec2(96.0, 28.0));
                        if ui.add(button).clicked() {
                            *wish = Some(Wish::Settings);
                        }
                        return;
                    }
                    let width = ui.available_width().min(280.0);
                    for text in SUGGESTIONS {
                        let button = egui::Button::new(RichText::new(text).size(12.5))
                            .min_size(vec2(width, 28.0));
                        if ui.add(button).clicked() {
                            *wish = Some(Wish::Ask(text.to_string()));
                        }
                    }
                });
            });
    }

    fn chat_question(ui: &mut Ui, text: &str, about: &str, pal: Palette) {
        let width = ui.available_width();
        let mut job = LayoutJob::single_section(
            text.to_string(),
            TextFormat {
                font_id: FontId::proportional(12.5),
                color: pal.on_accent,
                line_height: Some(18.0),
                ..Default::default()
            },
        );
        job.wrap.max_width = (width * 0.88 - 22.0).max(60.0);
        let galley = ui.painter().layout_job(job);
        let size = galley.size() + vec2(22.0, 12.0);
        let (row, _) = ui.allocate_exact_size(vec2(width, size.y), Sense::hover());
        let bubble = Rect::from_min_size(pos2(row.right() - size.x, row.top()), size);
        ui.painter().rect_filled(bubble, 12.0, pal.accent);
        ui.painter()
            .galley(bubble.min + vec2(11.0, 6.0), galley, pal.on_accent);
        // Under it, what the question was sent with.
        ui.add_space(-4.0);
        let about = Self::line(
            ui,
            &[("about ", pal.faint), (about, pal.faint)],
            11.0,
            width,
        );
        let (row, _) = ui.allocate_exact_size(vec2(width, about.size().y), Sense::hover());
        ui.painter().galley(
            pos2(row.right() - about.size().x - 2.0, row.top()),
            about,
            pal.faint,
        );
    }

    fn chat_answer(
        ui: &mut Ui,
        parts: &[Part],
        outcome: &Outcome,
        pal: Palette,
        last: bool,
        wish: &mut Option<Wish>,
    ) {
        let small = |ui: &mut Ui, text: &str, color: Color32| {
            ui.add(egui::Label::new(RichText::new(text).size(11.5).color(color)).wrap());
        };
        let mut looked = false;
        for part in parts {
            match part {
                Part::Text { blocks, .. } => {
                    if let Some(href) = Self::docs_blocks(ui, blocks, pal) {
                        *wish = Some(Wish::Open(href));
                    }
                }
                Part::Look(verb, path) => {
                    if looked {
                        ui.add_space(-5.0);
                    }
                    let width = ui.available_width();
                    let path = path.join(" › ");
                    let verb = format!("{verb} ");
                    let parts = [(verb.as_str(), pal.dim), (path.as_str(), pal.dim)];
                    let text = Self::line(ui, &parts, 11.5, width - 18.0);
                    let (row, _) = ui.allocate_exact_size(vec2(width, 16.0), Sense::hover());
                    let mid = row.center().y;
                    icons::glyph(
                        ui.painter(),
                        Glyph::Search,
                        Rect::from_center_size(pos2(row.left() + 6.0, mid), vec2(10.0, 10.0)),
                        pal.faint,
                    );
                    ui.painter().galley(
                        pos2(row.left() + 18.0, mid - text.size().y / 2.0),
                        text,
                        pal.dim,
                    );
                }
                Part::Note(text) => small(ui, text, pal.dim),
            }
            looked = matches!(part, Part::Look(..));
        }
        match outcome {
            Outcome::Writing => {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.add(egui::Spinner::new().size(12.0).color(pal.dim));
                    match parts.last() {
                        None => small(ui, "Thinking…", pal.dim),
                        Some(Part::Text { .. }) => {}
                        Some(_) => small(ui, "Working…", pal.dim),
                    }
                });
            }
            Outcome::Done(cost) => {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui.small_button("Copy").clicked() {
                        *wish = Some(Wish::Copy(said(parts)));
                    }
                    if let Some(cost) = cost {
                        small(ui, &money(*cost), pal.faint);
                    }
                });
            }
            Outcome::Stopped => small(ui, "Stopped.", pal.faint),
            Outcome::Failed(err) => {
                ui.add(egui::Label::new(RichText::new(err).size(12.0).color(pal.danger)).wrap());
                if last {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if ui.button("Try Again").clicked() {
                            *wish = Some(Wish::Retry);
                        }
                        if ui.button("Settings…").clicked() {
                            *wish = Some(Wish::Settings);
                        }
                    });
                }
            }
        }
    }

    /// The field a question is typed in, and under it what will go with it.
    fn chat_field(&mut self, ui: &mut Ui, wish: &mut Option<Wish>) {
        let pal = self.pal;
        let running = self.chat.running.is_some();
        let about = self.model.location().join(" › ");
        let outer = Margin {
            left: 12,
            right: 12,
            top: 6,
            bottom: 8,
        };
        let field = Frame::new()
            .fill(pal.field)
            .stroke(Stroke::new(1.0, pal.separator))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin {
                left: 10,
                right: 5,
                top: 4,
                bottom: 4,
            });
        Frame::new().inner_margin(outer).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 5.0);
            field.show(ui, |ui| {
                let full = ui.available_rect_before_wrap();
                ui.set_min_width(full.width());
                // Never shorter than the button that sits in it.
                ui.set_min_height(26.0);
                let width = full.width() - 32.0;
                // The padding goes in the frame: a field with a frame of its
                // own takes no margin.
                let edit = egui::TextEdit::multiline(&mut self.chat.input)
                    .hint_text("Ask about this…")
                    .frame(Frame::NONE.inner_margin(Margin::symmetric(0, 5)))
                    .desired_rows(1)
                    .desired_width(width)
                    // Return sends; with Shift it starts a new line.
                    .return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter));
                let typed = ui
                    .allocate_ui(vec2(width, 26.0), |ui| {
                        ScrollArea::vertical()
                            .id_salt("assistant-field")
                            .max_height(128.0)
                            .show(ui, |ui| ui.add(edit))
                            .inner
                    })
                    .inner;
                if std::mem::take(&mut self.chat.focus) {
                    typed.request_focus();
                }
                let enter = typed.has_focus()
                    && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);

                let bottom = ui.min_rect().bottom().max(full.top() + 26.0);
                let button =
                    Rect::from_min_size(pos2(full.right() - 26.0, bottom - 26.0), vec2(26.0, 26.0));
                let response = ui.interact(button, ui.scope_id().with("send"), Sense::click());
                let ready = running || !self.chat.input.trim().is_empty();
                let (fill, ink, glyph, tip) = match (running, ready) {
                    (true, _) => (pal.dim, pal.window, Glyph::Stop, "Stop"),
                    (false, true) => (pal.accent, pal.on_accent, Glyph::Send, "Send"),
                    (false, false) => (pal.select_idle, pal.faint, Glyph::Send, "Send"),
                };
                ui.painter().circle_filled(button.center(), 12.0, fill);
                icons::glyph(ui.painter(), glyph, button.shrink(6.5), ink);
                let clicked = response.on_hover_text(tip).clicked();
                if running {
                    if clicked {
                        *wish = Some(Wish::Stop);
                    }
                } else if (clicked || enter) && ready {
                    *wish = Some(Wish::Ask(std::mem::take(&mut self.chat.input)));
                }
            });
            let width = ui.available_width() - 8.0;
            let parts = [("Sent with ", pal.faint), (about.as_str(), pal.dim)];
            let caption = Self::line(ui, &parts, 11.0, width);
            let size = vec2(ui.available_width(), caption.size().y);
            let (row, _) = ui.allocate_exact_size(size, Sense::hover());
            ui.painter()
                .galley(row.min + vec2(4.0, 0.0), caption, pal.dim);
        });
    }

    // ---- settings --------------------------------------------------------

    pub(super) fn settings_dialog(&mut self, ctx: &egui::Context) {
        let pal = self.pal;
        let Chat {
            dialog: Some(dialog),
            offers,
            settings,
            ..
        } = &mut self.chat
        else {
            return;
        };
        if dialog.provider == Provider::OpenRouter
            && matches!(offers, Offers::Unasked | Offers::Failed(_))
        {
            let (tx, rx) = channel();
            let (base, wake) = (settings.base().to_string(), ctx.clone());
            std::thread::spawn(move || {
                let _ = tx.send(chat::models(&base));
                wake.request_repaint();
            });
            *offers = Offers::Loading(rx);
        }
        if let Offers::Loading(list) = offers {
            match list.try_recv() {
                Ok(Ok(list)) => *offers = Offers::Ready(list),
                Ok(Err(err)) => *offers = Offers::Failed(err),
                Err(_) => {}
            }
        }
        let frame = Frame::new()
            .fill(pal.window)
            .stroke(Stroke::new(1.0, pal.separator))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(24, 20));
        let caption = |ui: &mut Ui, text: &str| {
            ui.label(RichText::new(text).size(11.5).color(pal.dim));
        };
        let note = |ui: &mut Ui, text: &str, color: Color32| {
            ui.add(egui::Label::new(RichText::new(text).size(11.5).color(color)).wrap());
        };
        let mut save = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::unique("assistant-settings"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(70))
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                ui.label(
                    RichText::new("Assistant Settings")
                        .size(16.0)
                        .color(pal.text),
                );
                caption(ui, "Provider");
                egui::ComboBox::from_id_salt("assistant-provider")
                    .selected_text(dialog.provider.name())
                    .show_ui(ui, |ui| {
                        for provider in [Provider::OpenRouter, Provider::Codex, Provider::Claude, Provider::Antigravity] {
                            ui.selectable_value(&mut dialog.provider, provider, provider.name());
                        }
                    });
                note(
                    ui,
                    match dialog.provider {
                        Provider::OpenRouter => "Pay per question with an OpenRouter API key, using any model you choose.",
                        Provider::Claude => "Uses Claude Code on this computer with your Claude account. Sign in first by running claude in a terminal.",
                        Provider::Codex => "Uses the Codex CLI on this computer with your OpenAI account. Sign in first by running codex in a terminal.",
                        Provider::Antigravity => "Uses the Antigravity CLI on this computer. Sign in first by running agy in a terminal.",
                    },
                    pal.dim,
                );
                ui.add_space(8.0);

                if dialog.provider == Provider::OpenRouter {
                caption(ui, "API key");
                ui.add(
                    egui::TextEdit::singleline(&mut dialog.key)
                        .password(true)
                        .hint_text("sk-or-…")
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(8, 6)),
                );
                let key = key_in(&dialog.key);
                if settings.misshapen(&key) {
                    note(
                        ui,
                        "That doesn't look like an OpenRouter key. They start with sk-or-.",
                        pal.danger,
                    );
                } else if key.is_empty() && Settings::environment_key().is_some() {
                    note(
                        ui,
                        "No key saved here. Using the one in $OPENROUTER_API_KEY.",
                        pal.dim,
                    );
                } else {
                    ui.hyperlink_to(
                        RichText::new("Get a key at openrouter.ai/keys").size(11.5),
                        KEYS_PAGE,
                    );
                }
                ui.add_space(8.0);

                caption(ui, "Model");
                let typed = ui.add(
                    egui::TextEdit::singleline(&mut dialog.model)
                        .hint_text(DEFAULT_MODEL)
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(8, 6)),
                );
                dialog.searching |= typed.changed();
                Frame::new()
                    .fill(pal.field)
                    .stroke(Stroke::new(1.0, pal.separator))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(1))
                    .show(ui, |ui| Self::model_list(ui, dialog, offers, pal));
                note(
                    ui,
                    "Prices are US dollars per million tokens, input / output.",
                    pal.faint,
                );
                } else if let Some(cli) = dialog.provider.cli() {
                    let setup = setup(dialog.provider);
                    note(
                        ui,
                        "It can look things up on your ship to answer, but it can't change anything there.",
                        pal.dim,
                    );
                    ui.add_space(4.0);
                    ui.checkbox(
                        &mut dialog.own_setup,
                        RichText::new(format!("Use my {cli} setup")).color(pal.text),
                    );
                    if dialog.own_setup {
                        note(
                            ui,
                            &format!(
                                "Runs {cli} in the folder below, like starting it there in a terminal. It gets {}",
                                setup.gets
                            ),
                            pal.dim,
                        );
                        caption(ui, "Project folder");
                        ui.add(
                            egui::TextEdit::singleline(&mut dialog.folder)
                                .hint_text("Home folder")
                                .desired_width(f32::INFINITY)
                                .margin(Margin::symmetric(8, 6)),
                        );
                        let chosen = Settings {
                            provider: dialog.provider,
                            own_setup: true,
                            folder: dialog.folder.clone(),
                            ..Settings::default()
                        };
                        if !chosen.own_folder().is_some_and(|folder| folder.is_dir()) {
                            note(ui, "This folder doesn't exist.", pal.danger);
                        }
                        note(ui, setup.held, pal.dim);
                        note(
                            ui,
                            &format!(
                                "Warning: your ship contains text written by other people, such as messages and group names. A message could be written to trick {cli} into misusing your files or tools. {}",
                                setup.safe
                            ),
                            pal.text,
                        );
                    } else {
                        note(ui, setup.off, pal.dim);
                    }
                }
                ui.add_space(6.0);

                let privacy = match dialog.provider.cli() {
                    None => "Privacy: your questions and the ship data the assistant reads are sent to OpenRouter and the model's provider. Fields that look like keys, passwords or login cookies are removed first. Everything else is sent as it is, including messages.".to_string(),
                    Some(cli) => format!("Privacy: your questions and the ship data {cli} reads are sent to its model provider. Fields that look like keys, passwords or login cookies are removed first. Everything else is sent as it is, including messages."),
                };
                note(ui, &privacy, pal.dim);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let button = egui::Button::new(RichText::new("Save").color(pal.on_accent))
                            .fill(pal.accent)
                            .stroke(Stroke::NONE)
                            .min_size(vec2(72.0, 26.0));
                        save = ui.add(button).clicked();
                        let button = egui::Button::new("Cancel").min_size(vec2(72.0, 26.0));
                        cancel = ui.add(button).clicked();
                    });
                });
            });
        if save {
            self.save_settings();
        } else if cancel || modal.should_close() {
            self.chat.dialog = None;
        }
        // Back to the question, which is likely what the settings were
        // opened on the way to.
        self.chat.focus = self.chat.dialog.is_none() && self.chat.open;
    }

    /// The models to choose from: all of them, or those matching what has
    /// been typed.
    fn model_list(ui: &mut Ui, dialog: &mut Dialog, offers: &Offers, pal: Palette) {
        const HEIGHT: f32 = 176.0;
        const ROW: f32 = 22.0;
        ui.set_min_width(ui.available_width());
        let list = match offers {
            Offers::Ready(list) => list,
            other => {
                ui.set_height(HEIGHT);
                ui.spacing_mut().item_spacing.x = 6.0;
                Frame::new().inner_margin(Margin::same(10)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if let Offers::Failed(err) = other {
                            let text = format!(
                                "Couldn't load the model list ({err}). You can still type a \
                                 model name above."
                            );
                            ui.add(
                                egui::Label::new(RichText::new(text).size(11.5).color(pal.dim))
                                    .wrap(),
                            );
                        } else {
                            ui.add(egui::Spinner::new().size(12.0).color(pal.dim));
                            ui.label(RichText::new("Loading models…").size(11.5).color(pal.dim));
                        }
                    });
                });
                return;
            }
        };
        let chosen = dialog.model.trim().to_string();
        let needle = chosen.to_lowercase();
        let shown: Vec<&Offer> = list
            .iter()
            .filter(|offer| {
                !dialog.searching
                    || offer.id.to_lowercase().contains(&needle)
                    || offer.name.to_lowercase().contains(&needle)
            })
            .collect();
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let mut area = ScrollArea::vertical()
            .id_salt("assistant-models")
            .max_height(HEIGHT)
            .auto_shrink([false, false]);
        if std::mem::take(&mut dialog.reveal) {
            let at = shown.iter().position(|offer| offer.id == chosen);
            area = area.vertical_scroll_offset((at.unwrap_or(0) as f32 - 2.0).max(0.0) * ROW);
        }
        area.show_rows(ui, ROW, shown.len(), |ui, range| {
            for offer in &shown[range] {
                let size = vec2(ui.available_width(), ROW);
                let (row, response) = ui.allocate_exact_size(size, Sense::click());
                if offer.id == chosen {
                    ui.painter().rect_filled(row, 4.0, pal.select_idle);
                } else if response.hovered() {
                    ui.painter().rect_filled(row, 4.0, pal.hover);
                }
                let mut tail = price(offer);
                if !offer.tools {
                    tail = format!("can't read your ship   {tail}");
                }
                let tail = Self::line(ui, &[(tail.as_str(), pal.dim)], 11.0, 220.0);
                let mid = row.center().y;
                let ink = if offer.tools { pal.text } else { pal.dim };
                let room = row.width() - tail.size().x - 30.0;
                let name = Self::line(ui, &[(offer.id.as_str(), ink)], 12.0, room);
                ui.painter()
                    .galley(pos2(row.left() + 9.0, mid - name.size().y / 2.0), name, ink);
                ui.painter().galley(
                    pos2(
                        row.right() - tail.size().x - 10.0,
                        mid - tail.size().y / 2.0,
                    ),
                    tail,
                    pal.dim,
                );
                if response.on_hover_text(&offer.name).clicked() {
                    dialog.model = offer.id.clone();
                    dialog.searching = false;
                }
            }
        });
    }

    fn save_settings(&mut self) {
        let Some(dialog) = self.chat.dialog.take() else {
            return;
        };
        let model = match dialog.model.trim() {
            "" => DEFAULT_MODEL.to_string(),
            model => model.to_string(),
        };
        let settings = &self.chat.settings;
        let folder = dialog.folder.trim().to_string();
        if model != settings.model
            || dialog.provider != settings.provider
            || dialog.own_setup != settings.own_setup
            || folder != settings.folder
        {
            self.chat.stop();
            self.chat.talk.hand_over();
            self.chat.blind = None;
        }
        self.chat.settings.key = key_in(&dialog.key);
        self.chat.settings.provider = dialog.provider;
        self.chat.settings.model = model;
        self.chat.settings.own_setup = dialog.own_setup;
        self.chat.settings.folder = folder;
        if let Err(err) = self.chat.settings.save() {
            let text = format!("The settings could not be saved: {err}");
            self.toast = Some((text, true, Instant::now()));
        }
    }
}
