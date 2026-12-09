//! The window: a sidebar of places, Miller columns, an inspector pane, and the
//! toolbar, path bar and status bar around them.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Key, Margin,
    Panel, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextureOptions, Ui, UiBuilder,
    Vec2,
};

use crate::docs::{self, Block, Docs, Span, Style, Topic, View};
use crate::icons::{self, Glyph, Ink};
use crate::model::{Conn, Icon, Info, Kids, Model, NodeId, What};
use crate::{fonts, Act, Options};

mod assist;

const ROW: f32 = 24.0;
const SIDE_ROW: f32 = 28.0;
const DOCS_BAR: f32 = 26.0;
const MAC: bool = cfg!(target_os = "macos");
const TOOLBAR: f32 = if MAC { 52.0 } else { 46.0 };

#[derive(Clone, Copy)]
struct Palette {
    window: Color32,
    sidebar: Color32,
    toolbar: Color32,
    separator: Color32,
    text: Color32,
    dim: Color32,
    faint: Color32,
    accent: Color32,
    on_accent: Color32,
    select_idle: Color32,
    select_side: Color32,
    hover: Color32,
    field: Color32,
    danger: Color32,
    /// Marks a row the last refresh found changed.
    changed: Color32,
    ink: Ink,
}

impl Palette {
    fn of(dark: bool) -> Palette {
        let rgb = Color32::from_rgb;
        if dark {
            Palette {
                window: rgb(30, 30, 30),
                sidebar: rgb(43, 43, 45),
                toolbar: rgb(50, 50, 52),
                separator: rgb(64, 64, 66),
                text: rgb(226, 226, 226),
                dim: rgb(152, 152, 156),
                faint: rgb(112, 112, 116),
                accent: rgb(10, 96, 220),
                on_accent: Color32::WHITE,
                select_idle: rgb(70, 70, 72),
                select_side: rgb(74, 74, 78),
                hover: rgb(58, 58, 60),
                field: rgb(42, 42, 44),
                danger: rgb(255, 105, 97),
                changed: rgb(255, 176, 46),
                ink: Ink {
                    blue: rgb(64, 156, 240),
                    blue_dark: rgb(40, 120, 205),
                    paper: rgb(228, 228, 230),
                    paper_edge: rgb(150, 150, 154),
                    paper_line: rgb(150, 150, 154),
                    green: rgb(50, 215, 75),
                    purple: rgb(134, 110, 245),
                    gray: rgb(120, 120, 126),
                    line: rgb(64, 156, 255),
                },
            }
        } else {
            Palette {
                window: Color32::WHITE,
                sidebar: rgb(238, 236, 235),
                toolbar: rgb(246, 246, 246),
                separator: rgb(218, 218, 218),
                text: rgb(38, 38, 38),
                dim: rgb(128, 128, 128),
                faint: rgb(160, 160, 160),
                accent: rgb(10, 100, 226),
                on_accent: Color32::WHITE,
                select_idle: rgb(220, 220, 220),
                select_side: rgb(212, 210, 209),
                hover: rgb(236, 236, 236),
                field: rgb(244, 244, 245),
                danger: rgb(215, 42, 36),
                changed: rgb(232, 134, 0),
                ink: Ink {
                    blue: rgb(84, 176, 248),
                    blue_dark: rgb(52, 146, 232),
                    paper: Color32::WHITE,
                    paper_edge: rgb(176, 176, 180),
                    paper_line: rgb(176, 176, 180),
                    green: rgb(40, 180, 70),
                    purple: rgb(124, 100, 240),
                    gray: rgb(150, 150, 156),
                    line: rgb(10, 110, 235),
                },
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Highlight {
    None,
    /// Selected in a column further left.
    Idle,
    /// The selection itself.
    Active,
}

struct Shot {
    path: String,
    wait: f32,
    calm_since: Option<Instant>,
    calm: u32,
    requested: bool,
    done: Arc<AtomicBool>,
    /// What is still to be done to the window before the picture is taken.
    acts: VecDeque<Act>,
    /// The events of the click or typing under way, fed in one a frame.
    feed: VecDeque<egui::Event>,
    /// Whether to go on while the assistant is still answering.
    impatient: bool,
}

pub struct App {
    model: Model,
    pal: Palette,
    url: String,
    code: String,
    insecure: bool,
    filter: String,
    query: String,
    inspector: bool,
    column_width: f32,
    confirm: Option<NodeId>,
    /// Scroll the columns so the newest one shows.
    reveal: bool,
    /// Scroll a column so this row shows.
    ensure: Option<(usize, usize)>,
    offsets: HashMap<usize, (f32, f32)>,
    seen_path: Vec<NodeId>,
    focus_search: bool,
    /// Keep asking the ship whether what is open has changed.
    live: bool,
    /// When the check now under way was begun.
    poll_began: Option<Instant>,
    poll_due: Instant,
    toast: Option<(String, bool, Instant)>,
    pending_go: Option<Vec<String>>,
    shot: Option<Shot>,
    docs: Docs,
    docs_open: bool,
    /// A link followed inside the panel, shown until the selection moves.
    docs_pin: Option<Topic>,
    /// The place and path the panel last described.
    docs_at: Vec<NodeId>,
    docs_busy: bool,
    chat: assist::Chat,
    /// The icon on the connect sheet, and how many pixels across it was made.
    emblem: Option<(usize, egui::TextureHandle)>,
}

pub fn run(options: Options) -> Result<(), String> {
    let (width, height) = options.size.unwrap_or((1180.0, 700.0));
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Ship Inspector")
        .with_app_id("ship-inspector")
        .with_icon(icons::window())
        .with_inner_size([width, height])
        .with_min_inner_size([760.0, 420.0]);
    if MAC {
        viewport = viewport
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false);
    }
    let native = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    // Looked up while the window is being made.
    let fonts = std::thread::spawn(fonts::system);
    eframe::run_native(
        "Ship Inspector",
        native,
        Box::new(move |cc| {
            // Without them the fonts egui carries are still there.
            for font in fonts.join().unwrap_or_default() {
                cc.egui_ctx.add_font(font);
            }
            Ok(Box::new(App::new(cc, options)))
        }),
    )
    .map_err(|err| err.to_string())
}

fn install_style(ctx: &egui::Context) {
    use egui::{FontFamily::Monospace, FontFamily::Proportional, TextStyle};
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, FontId::new(17.0, Proportional)),
            (TextStyle::Body, FontId::new(13.0, Proportional)),
            (TextStyle::Button, FontId::new(13.0, Proportional)),
            (TextStyle::Small, FontId::new(11.0, Proportional)),
            (TextStyle::Monospace, FontId::new(12.0, Monospace)),
        ]
        .into();
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(12.0, 4.0);
        style.spacing.scroll = egui::style::ScrollStyle::floating();
        style.interaction.selectable_labels = false;
        let radius = CornerRadius::same(6);
        let widgets = &mut style.visuals.widgets;
        for visuals in [
            &mut widgets.noninteractive,
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
            &mut widgets.open,
        ] {
            visuals.corner_radius = radius;
        }
    });
    for (theme, dark) in [(egui::Theme::Light, false), (egui::Theme::Dark, true)] {
        let pal = Palette::of(dark);
        ctx.style_mut_of(theme, |style| {
            let visuals = &mut style.visuals;
            visuals.panel_fill = pal.window;
            visuals.window_fill = pal.window;
            visuals.extreme_bg_color = if dark { pal.field } else { Color32::WHITE };
            visuals.selection.bg_fill = pal.accent.gamma_multiply(0.35);
            visuals.selection.stroke = Stroke::new(1.0, pal.accent);
            visuals.hyperlink_color = pal.accent;
            visuals.override_text_color = Some(pal.text);
            let edge = Stroke::new(1.0, pal.separator);
            visuals.widgets.noninteractive.bg_stroke = edge;
            visuals.widgets.inactive.bg_stroke = edge;
            visuals.widgets.inactive.weak_bg_fill = if dark { pal.hover } else { Color32::WHITE };
            visuals.widgets.inactive.bg_fill = if dark { pal.hover } else { Color32::WHITE };
            visuals.widgets.hovered.bg_stroke = edge;
            visuals.widgets.hovered.weak_bg_fill = pal.hover;
            visuals.widgets.active.bg_stroke = edge;
            visuals.widgets.active.weak_bg_fill = pal.select_idle;
        });
    }
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, options: Options) -> App {
        let ctx = cc.egui_ctx.clone();
        install_style(&ctx);
        match options.theme.as_deref() {
            Some("dark") => ctx.set_theme(egui::Theme::Dark),
            Some("light") => ctx.set_theme(egui::Theme::Light),
            _ => {}
        }
        let wake = ctx.clone();
        let mut model = Model::new(Arc::new(move || wake.request_repaint()));
        let wake = ctx.clone();
        let docs = Docs::new(Arc::new(move || wake.request_repaint()));
        let url = options
            .url
            .clone()
            .unwrap_or_else(|| "http://localhost:8080".into());
        let code = options.code.clone().unwrap_or_default();
        if !code.is_empty() {
            model.connect(&url, &code, options.insecure);
        }
        let chat = assist::Chat::new(&ctx, &options);
        App {
            model,
            pal: Palette::of(false),
            url,
            code,
            insecure: options.insecure,
            filter: options.filter.clone().unwrap_or_default(),
            query: String::new(),
            inspector: !options.no_inspector,
            column_width: 214.0,
            confirm: None,
            reveal: false,
            ensure: None,
            offsets: HashMap::new(),
            seen_path: Vec::new(),
            focus_search: false,
            live: false,
            poll_began: None,
            poll_due: Instant::now(),
            toast: None,
            pending_go: (!options.select.is_empty()).then(|| options.select.clone()),
            shot: options.screenshot.clone().map(|path| Shot {
                path,
                wait: options.wait,
                calm_since: None,
                calm: 0,
                requested: false,
                done: Arc::new(AtomicBool::new(false)),
                acts: options.acts.iter().cloned().collect(),
                feed: VecDeque::new(),
                impatient: options.impatient,
            }),
            docs,
            docs_open: !options.no_docs,
            docs_pin: None,
            docs_at: Vec::new(),
            docs_busy: false,
            chat,
            emblem: None,
        }
    }

    // ---- text ------------------------------------------------------------

    /// One line of text, cut with an ellipsis where it would overflow.
    fn line(ui: &Ui, parts: &[(&str, Color32)], size: f32, width: f32) -> Arc<egui::Galley> {
        let mut job = LayoutJob::default();
        for (text, color) in parts {
            job.append(
                text,
                0.0,
                TextFormat {
                    font_id: FontId::proportional(size),
                    color: *color,
                    ..Default::default()
                },
            );
        }
        job.wrap = TextWrapping {
            max_width: width.max(8.0),
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        };
        ui.painter().layout_job(job)
    }

    fn icon_button(&self, ui: &mut Ui, rect: Rect, glyph: Glyph, enabled: bool, tip: &str) -> bool {
        let response = ui.interact(rect, ui.scope_id().with(tip), Sense::click());
        if enabled && response.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(6), self.pal.hover);
        }
        let color = if enabled {
            self.pal.dim
        } else {
            self.pal.faint.gamma_multiply(0.6)
        };
        icons::glyph(ui.painter(), glyph, rect.shrink(6.0), color);
        enabled && response.on_hover_text(tip).clicked()
    }

    // ---- documentation ---------------------------------------------------

    /// The strip under the columns that shows what docs.urbit.org says about
    /// the selection. While it is closed nothing is asked of the site.
    fn docs_panel(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let rect = ui.max_rect();
        // A panel is as tall as what is in it, so claim the height it was
        // given, or the first, short, frame would fix it for good.
        ui.expand_to_include_rect(rect);
        ui.painter()
            .hline(rect.x_range(), rect.top(), Stroke::new(1.0, pal.separator));

        let at: Vec<NodeId> = std::iter::once(self.model.place)
            .chain(self.model.path.iter().copied())
            .collect();
        if at != self.docs_at {
            self.docs_at = at;
            self.docs_pin = None;
        }
        let topics = match &self.docs_pin {
            // Should the link's anchor not exist, its page will do.
            Some(pin) => vec![pin.clone(), Topic::page(&pin.page)],
            None => self.model.topics(),
        };
        let view = if self.docs_open {
            self.docs.look(&topics)
        } else {
            View::Nothing
        };
        self.docs_busy = matches!(view, View::Loading);
        let (title, heading, url) = match &view {
            View::Ready {
                page,
                section,
                topic,
            } => (
                page.title.clone(),
                (*section != 0).then(|| page.sections[*section].title.clone()),
                Self::docs_url(page, *section, topic),
            ),
            _ => (String::new(), None, docs::SITE.to_string()),
        };

        let bar = Rect::from_min_size(rect.min, vec2(rect.width(), DOCS_BAR));
        let mid = bar.center().y;
        let toggle = ui.interact(bar, ui.scope_id().with("docs-bar"), Sense::click());
        icons::glyph(
            ui.painter(),
            if self.docs_open {
                Glyph::Down
            } else {
                Glyph::Chevron
            },
            Rect::from_center_size(pos2(bar.left() + 17.0, mid), vec2(8.0, 8.0)),
            pal.dim,
        );

        // On the right: where this comes from, which opens it in a browser.
        let site = Self::line(ui, &[("docs.urbit.org", pal.dim)], 11.5, 200.0);
        let site_rect = Rect::from_min_max(
            pos2(bar.right() - site.size().x - 38.0, bar.top() + 4.0),
            pos2(bar.right() - 8.0, bar.bottom() - 3.0),
        );
        let open = ui
            .interact(site_rect, ui.scope_id().with("docs-site"), Sense::click())
            .on_hover_text(&url);
        let ink = if open.hovered() {
            pal.ink.blue
        } else {
            pal.dim
        };
        if open.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let site = Self::line(ui, &[("docs.urbit.org", ink)], 11.5, 200.0);
        ui.painter().galley(
            pos2(site_rect.left() + 6.0, mid - site.size().y / 2.0),
            site,
            ink,
        );
        icons::glyph(
            ui.painter(),
            Glyph::Out,
            Rect::from_center_size(pos2(site_rect.right() - 10.0, mid), vec2(9.0, 9.0)),
            ink,
        );
        if open.clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(&url));
        }
        let mut right = site_rect.left() - 6.0;
        if self.docs_pin.is_some() {
            let back = Rect::from_center_size(pos2(right - 11.0, mid), vec2(22.0, 22.0));
            if self.icon_button(ui, back, Glyph::Back, true, "Back to the selection") {
                self.docs_pin = None;
            }
            right = back.left() - 4.0;
        }

        let mut parts: Vec<(&str, Color32)> = vec![("Documentation", pal.text)];
        if !title.is_empty() {
            parts.push(("    ", pal.dim));
            parts.push((&title, pal.dim));
        }
        if let Some(heading) = &heading {
            parts.push(("  ›  ", pal.faint));
            parts.push((heading, pal.dim));
        }
        let left = bar.left() + 30.0;
        let label = Self::line(ui, &parts, 11.5, right - left);
        ui.painter()
            .galley(pos2(left, mid - label.size().y / 2.0), label, pal.text);
        if toggle.clicked() {
            self.docs_open = !self.docs_open;
        }
        if !self.docs_open {
            return;
        }

        let body = Rect::from_min_max(pos2(rect.left(), bar.bottom()), rect.max);
        let mut followed = None;
        let mut retry = false;
        let note = |ui: &mut Ui, text: &str| {
            ui.add(egui::Label::new(RichText::new(text).size(12.5).color(pal.dim)).wrap());
        };
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            let margin = Margin {
                left: 16,
                right: 16,
                top: 4,
                bottom: 12,
            };
            match &view {
                View::Ready {
                    page,
                    section,
                    topic,
                } => {
                    ScrollArea::vertical()
                        .id_salt(("docs", &topic.page, &topic.section))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            Frame::new().inner_margin(margin).show(ui, |ui| {
                                ui.set_max_width(ui.available_width().min(780.0));
                                ui.spacing_mut().item_spacing = vec2(0.0, 8.0);
                                let blocks = &page.sections[*section].blocks;
                                if let Some(href) = Self::docs_blocks(ui, blocks, pal) {
                                    followed = Some((topic.page.clone(), href));
                                }
                            });
                        });
                }
                other => {
                    Frame::new().inner_margin(margin).show(ui, |ui| {
                        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                        match other {
                            View::Loading => {
                                ui.horizontal(|ui| {
                                    ui.add(egui::Spinner::new().size(13.0).color(pal.dim));
                                    note(ui, "Loading from docs.urbit.org…");
                                });
                            }
                            View::Failed(err) => {
                                note(ui, "Could not load this from docs.urbit.org.");
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(err).size(11.5).color(pal.faint),
                                    )
                                    .wrap(),
                                );
                                retry = ui.button("Try Again").clicked();
                            }
                            _ => note(ui, "The documentation has no page for this."),
                        }
                    });
                }
            }
        });
        if retry {
            self.docs.retry();
        }
        if let Some((page, href)) = followed {
            match Topic::from_link(&page, &href) {
                Some(topic) => self.docs_pin = Some(topic),
                None if href.starts_with("https://") || href.starts_with("http://") => {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(href));
                }
                None => {}
            }
        }
    }

    /// Where on the site a section of a page is.
    fn docs_url(page: &docs::Page, section: usize, topic: &Topic) -> String {
        let anchor = page.sections[section].id.as_ref();
        let anchor = anchor.map(|id| format!("#{id}")).unwrap_or_default();
        format!("{}/{}{anchor}", docs::SITE, topic.page)
    }

    /// Draw blocks one under another. Gives back a link if one was clicked.
    fn docs_blocks(ui: &mut Ui, blocks: &[Block], pal: Palette) -> Option<String> {
        let mut clicked = None;
        let mut listing = false;
        for block in blocks {
            // The rows of one list sit closer than paragraphs do.
            let item = matches!(block, Block::Item(..));
            if item && listing {
                ui.add_space(-5.0);
            }
            listing = item;
            clicked = Self::docs_block(ui, block, pal).or(clicked);
        }
        clicked
    }

    /// Draw one block of a page. Gives back a link if one was clicked.
    fn docs_block(ui: &mut Ui, block: &Block, pal: Palette) -> Option<String> {
        match block {
            Block::Head(title) => {
                let width = ui.available_width();
                let galley = Self::line(ui, &[(title.as_str(), pal.text)], 13.5, width);
                let size = vec2(width, galley.size().y + 4.0);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                // The font is loaded in one weight; see the toolbar's title.
                let at = rect.min + vec2(0.0, 4.0);
                ui.painter().galley(at, galley.clone(), pal.text);
                ui.painter().galley(at + vec2(0.5, 0.0), galley, pal.text);
                None
            }
            Block::Text(spans) => Self::docs_text(ui, spans, 0.0, pal),
            Block::Item(depth, spans) => {
                let indent = 18.0 + 16.0 * *depth as f32;
                let top = ui.cursor().top();
                let left = ui.cursor().left();
                let clicked = Self::docs_text(ui, spans, indent, pal);
                ui.painter()
                    .circle_filled(pos2(left + indent - 9.0, top + 9.0), 1.7, pal.dim);
                clicked
            }
            Block::Code(code) => {
                Frame::new()
                    .fill(pal.field)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        let mut job = LayoutJob::single_section(
                            code.clone(),
                            TextFormat {
                                font_id: FontId::monospace(11.5),
                                color: pal.text,
                                ..Default::default()
                            },
                        );
                        job.wrap.max_width = ui.available_width();
                        let galley = ui.painter().layout_job(job);
                        let size = vec2(ui.available_width(), galley.size().y);
                        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                        ui.painter().galley(rect.min, galley, pal.text);
                    });
                None
            }
        }
    }

    /// A paragraph of mixed styles, in which links can be clicked.
    fn docs_text(ui: &mut Ui, spans: &[Span], indent: f32, pal: Palette) -> Option<String> {
        let mut job = LayoutJob::default();
        let mut links: Vec<(usize, usize, &str)> = Vec::new();
        let mut chars = 0;
        for span in spans {
            let mut format = TextFormat {
                font_id: FontId::proportional(12.5),
                color: pal.text,
                line_height: Some(18.0),
                ..Default::default()
            };
            match span.style {
                Style::Code => {
                    format.font_id = FontId::monospace(11.5);
                    format.background = pal.field;
                }
                Style::Em => format.italics = true,
                Style::Strong | Style::Plain => {}
            }
            let count = span.text.chars().count();
            if let Some(href) = &span.link {
                format.color = pal.ink.blue;
                links.push((chars, chars + count, href));
            }
            chars += count;
            job.append(&span.text, 0.0, format);
        }
        job.wrap.max_width = (ui.available_width() - indent).max(80.0);
        let galley = ui.painter().layout_job(job);
        let sense = if links.is_empty() {
            Sense::hover()
        } else {
            Sense::click()
        };
        let size = vec2(indent + galley.size().x, galley.size().y);
        let (rect, response) = ui.allocate_exact_size(size, sense);
        let origin = rect.min + vec2(indent, 0.0);
        let mut clicked = None;
        if let Some(pointer) = response.hover_pos() {
            let cursor = galley.cursor_from_pos(pointer - origin);
            // The nearest character is found even from far off, past the end
            // of a line; only count the pointer when it is really on it.
            let caret = galley.pos_from_cursor(cursor).center().x + origin.x;
            let index = cursor.index.0;
            let link = links
                .iter()
                .find(|(from, to, _)| (*from..=*to).contains(&index));
            if let (true, Some((_, _, href))) = ((caret - pointer.x).abs() < 9.0, link) {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                if response.clicked() {
                    clicked = Some(href.to_string());
                }
            }
        }
        ui.painter().galley(origin, galley, pal.text);
        clicked
    }

    // ---- frame -----------------------------------------------------------

    /// While watching, ask the ship again once it has had a rest. The rest is
    /// a few times as long as the last check took, so a ship that is slow to
    /// answer is asked less often.
    fn watch(&mut self, ctx: &egui::Context) {
        if !self.live || self.model.busy() || self.chat.busy(false) {
            return;
        }
        let now = Instant::now();
        if let Some(began) = self.poll_began.take() {
            self.poll_due = now + (4 * (now - began)).max(Duration::from_secs(2));
        }
        if now < self.poll_due {
            ctx.request_repaint_after(self.poll_due - now);
            return;
        }
        self.model.poll();
        self.poll_began = Some(now);
    }

    fn after_change(&mut self) {
        self.reveal = true;
        self.confirm = None;
    }

    /// What the rows of the last column are inside.
    fn last_parent(&self) -> NodeId {
        self.model
            .column_parent(self.model.columns().saturating_sub(1))
    }

    /// Once a typed key has been found, the filter has done its work.
    fn jumped(&mut self) {
        if self.model.jumped.take() == Some(true) {
            self.filter.clear();
            self.after_change();
            if let Some(col) = self.model.path.len().checked_sub(1) {
                let found = self.model.path[col];
                if let Some(row) = self.rows(col).iter().position(|&id| id == found) {
                    self.ensure = Some((col, row));
                }
            }
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        let typing = ctx.text_edit_focused();
        let pressed = |key: Key| ctx.input(|i| i.key_pressed(key));
        let command = ctx.input(|i| i.modifiers.command);
        let shift = ctx.input(|i| i.modifiers.shift);
        if command && pressed(Key::R) {
            self.model.refresh(shift);
            self.after_change();
        }
        if command && pressed(Key::F) {
            self.focus_search = true;
        }
        if command && pressed(Key::OpenBracket) {
            self.model.back();
            self.after_change();
        }
        if command && pressed(Key::CloseBracket) {
            self.model.forward();
            self.after_change();
        }
        if command && pressed(Key::I) {
            self.inspector = !self.inspector;
        }
        if command && pressed(Key::D) {
            self.docs_open = !self.docs_open;
        }
        if command && pressed(Key::L) {
            self.chat.toggle();
        }
        if command && pressed(Key::Comma) {
            self.open_settings(ctx);
        }
        if typing || command {
            return;
        }
        let depth = self.model.path.len();
        let step = if pressed(Key::ArrowDown) {
            1
        } else if pressed(Key::ArrowUp) {
            -1
        } else {
            0
        };
        if step != 0 {
            let col = depth.saturating_sub(1);
            let rows = self.rows(col);
            let current = self
                .model
                .path
                .get(col)
                .and_then(|id| rows.iter().position(|r| r == id));
            let next = match current {
                Some(i) => (i as i64 + step).clamp(0, rows.len() as i64 - 1) as usize,
                None => 0,
            };
            if let Some(&id) = rows.get(next) {
                self.model.select(col, id);
                self.ensure = Some((col, next));
                self.after_change();
            }
        }
        if pressed(Key::ArrowRight) && depth < self.model.columns() {
            if let Some(&first) = self.rows(depth).first() {
                self.model.select(depth, first);
                self.ensure = Some((depth, 0));
                self.after_change();
            }
        }
        if pressed(Key::ArrowLeft) && depth > 1 {
            self.model.truncate(depth - 1);
            self.after_change();
        }
    }

    /// The rows of a column, after the filter.
    fn rows(&self, col: usize) -> Vec<NodeId> {
        if col >= self.model.columns() {
            return Vec::new();
        }
        let all = self.model.children(self.model.column_parent(col));
        let needle = self.filter.trim().to_lowercase();
        if needle.is_empty() || col + 1 != self.model.columns() {
            return all.to_vec();
        }
        all.iter()
            .copied()
            .filter(|&id| {
                let node = self.model.node(id);
                self.model.path.get(col) == Some(&id)
                    || node.name.to_lowercase().contains(&needle)
                    || node.detail.to_lowercase().contains(&needle)
            })
            .collect()
    }

    fn screenshot(&mut self, ctx: &egui::Context) {
        let Some(shot) = &mut self.shot else { return };
        if shot.done.load(Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(60));
        if self.model.busy()
            || self.pending_go.is_some()
            || self.docs_busy
            || self.chat.busy(shot.impatient)
            || !shot.feed.is_empty()
        {
            shot.calm = 0;
            return;
        }
        shot.calm += 1;
        let waited = shot
            .calm_since
            .get_or_insert_with(Instant::now)
            .elapsed()
            .as_secs_f32();
        if shot.calm <= 12 || waited < shot.wait {
            return;
        }
        if let Some(act) = shot.acts.pop_front() {
            shot.feed = match act {
                Act::Click(x, y) => {
                    let pos = pos2(x, y);
                    let button = |pressed| egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    };
                    VecDeque::from([egui::Event::PointerMoved(pos), button(true), button(false)])
                }
                Act::Type(text) => {
                    let enter = |pressed| egui::Event::Key {
                        key: Key::Enter,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    };
                    VecDeque::from([egui::Event::Text(text), enter(true), enter(false)])
                }
            };
            shot.calm = 0;
            return;
        }
        if !shot.requested {
            shot.requested = true;
            let (path, done, wake) = (shot.path.clone(), shot.done.clone(), ctx.clone());
            ctx.request_screenshot(move |image| {
                if let Err(err) = save_png(&path, &image) {
                    eprintln!("could not save {path}: {err}");
                }
                done.store(true, Ordering::Relaxed);
                wake.request_repaint();
            });
        }
    }

    // ---- connect sheet ---------------------------------------------------

    /// The app's icon for drawing `points` across on this screen.
    fn emblem(&mut self, ctx: &egui::Context, points: f32) -> egui::TextureId {
        let pixels = (points * ctx.pixels_per_point()).round() as usize;
        match &self.emblem {
            Some((made, texture)) if *made == pixels => texture.id(),
            _ => {
                let texture =
                    ctx.load_texture("emblem", icons::emblem(pixels), TextureOptions::LINEAR);
                let id = texture.id();
                self.emblem = Some((pixels, texture));
                id
            }
        }
    }

    fn connect_sheet(&mut self, ui: &mut Ui) {
        const EMBLEM: f32 = 96.0;
        let pal = self.pal;
        let emblem = self.emblem(ui.ctx(), EMBLEM);
        ui.painter().rect_filled(ui.max_rect(), 0.0, pal.sidebar);
        let card = Rect::from_center_size(ui.max_rect().center(), vec2(380.0, 420.0));
        ui.painter().rect_filled(
            card.translate(vec2(0.0, 3.0)).expand(2.0),
            14.0,
            Color32::from_black_alpha(24),
        );
        ui.painter().rect_filled(card, 12.0, pal.window);
        ui.painter().rect_stroke(
            card,
            12.0,
            Stroke::new(1.0, pal.separator),
            StrokeKind::Outside,
        );
        let connecting = matches!(self.model.conn, Conn::Connecting);
        let mut go = false;
        ui.scope_builder(
            UiBuilder::new().max_rect(card.shrink2(vec2(36.0, 28.0))),
            |ui| {
                ui.vertical_centered(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(EMBLEM), Sense::hover());
                    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    ui.painter().image(emblem, rect, whole, Color32::WHITE);
                    ui.add_space(10.0);
                    ui.label(RichText::new("Ship Inspector").size(20.0).color(pal.text));
                    ui.label(
                        RichText::new("Browse a running ship's agents and vanes.")
                            .size(12.5)
                            .color(pal.dim),
                    );
                });
                ui.add_space(18.0);
                let field =
                    |ui: &mut Ui, label: &str, text: &mut String, hint: &str, secret: bool| {
                        ui.label(RichText::new(label).size(11.5).color(pal.dim));
                        let edit = egui::TextEdit::singleline(text)
                            .hint_text(hint.to_string())
                            .password(secret)
                            .desired_width(f32::INFINITY)
                            .margin(Margin::symmetric(8, 6));
                        let response = ui.add_enabled(!connecting, edit);
                        ui.add_space(4.0);
                        response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
                    };
                go |= field(ui, "Address", &mut self.url, "http://localhost:8080", false);
                go |= field(
                    ui,
                    "Access code",
                    &mut self.code,
                    "+code in the ship's dojo",
                    true,
                );
                if self.url.trim_start().starts_with("https://") {
                    ui.checkbox(
                        &mut self.insecure,
                        RichText::new("Accept a certificate that cannot be verified").size(12.0),
                    );
                }
                ui.add_space(8.0);
                ui.vertical_centered(|ui| {
                    if connecting {
                        ui.spinner();
                    } else {
                        let button = egui::Button::new(
                            RichText::new("Connect").size(13.5).color(pal.on_accent),
                        )
                        .fill(pal.accent)
                        .stroke(Stroke::NONE)
                        .min_size(vec2(120.0, 30.0));
                        go |= ui.add(button).clicked();
                    }
                    if let Conn::Offline(Some(err)) = &self.model.conn {
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(RichText::new(err).size(12.0).color(pal.danger))
                                .wrap(),
                        );
                    }
                });
            },
        );
        if go && !connecting && !self.code.trim().is_empty() {
            self.model.connect(&self.url, &self.code, self.insecure);
        }
    }

    // ---- sidebar ---------------------------------------------------------

    fn sidebar(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let frame = Frame::new().fill(pal.sidebar);
        Panel::bottom("ship")
            .exact_size(46.0)
            .frame(frame)
            .show_separator_line(false)
            .show(ui, |ui| {
                let rect = ui.max_rect();
                ui.painter().hline(
                    rect.x_range().shrink(12.0),
                    rect.top(),
                    Stroke::new(1.0, pal.separator),
                );
                let button = Rect::from_center_size(
                    pos2(rect.right() - 20.0, rect.center().y),
                    vec2(22.0, 22.0),
                );
                if let Conn::Online { name, base } = &self.model.conn {
                    let left = rect.left() + 18.0;
                    ui.painter().circle_filled(
                        pos2(left, rect.center().y - 7.0),
                        4.0,
                        pal.ink.green,
                    );
                    let width = button.left() - 4.0 - (left + 12.0);
                    let title = Self::line(ui, &[(&format!("~{name}"), pal.text)], 13.0, width);
                    ui.painter()
                        .galley(pos2(left + 12.0, rect.center().y - 15.0), title, pal.text);
                    let host = base.split("://").nth(1).unwrap_or(base);
                    let sub = Self::line(ui, &[(host, pal.dim)], 11.0, width);
                    ui.painter()
                        .galley(pos2(left + 12.0, rect.center().y + 1.0), sub, pal.dim);
                }
                let response = ui.interact(button, ui.scope_id().with("eject"), Sense::click());
                let color = if response.hovered() {
                    pal.text
                } else {
                    pal.dim
                };
                // An eject mark: a triangle over a bar.
                let c = button.center();
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![c + vec2(0.0, -5.0), c + vec2(5.0, 1.0), c + vec2(-5.0, 1.0)],
                    color,
                    Stroke::NONE,
                ));
                ui.painter().rect_filled(
                    Rect::from_center_size(c + vec2(0.0, 4.5), vec2(10.0, 2.0)),
                    1.0,
                    color,
                );
                if response.on_hover_text("Disconnect").clicked() {
                    self.model.disconnect();
                    self.code.clear();
                }
            });
        ui.add_space(if MAC { 44.0 } else { 8.0 });
        let mut chosen = None;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (section, ids) in &self.model.sections {
                    let (rect, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
                    ui.painter().text(
                        rect.left_bottom() + vec2(18.0, -5.0),
                        Align2::LEFT_BOTTOM,
                        section,
                        FontId::proportional(11.0),
                        pal.faint,
                    );
                    for &id in ids {
                        let node = self.model.node(id);
                        let (rect, response) = ui.allocate_exact_size(
                            vec2(ui.available_width(), SIDE_ROW),
                            Sense::click(),
                        );
                        let inner = rect.shrink2(vec2(10.0, 0.5));
                        if self.model.place == id {
                            ui.painter().rect_filled(inner, 6.0, pal.select_side);
                        } else if response.hovered() {
                            ui.painter().rect_filled(
                                inner,
                                6.0,
                                pal.select_side.gamma_multiply(0.45),
                            );
                        }
                        let icon = Rect::from_center_size(
                            pos2(inner.left() + 17.0, inner.center().y),
                            vec2(16.0, 16.0),
                        );
                        icons::draw(ui.painter(), node.icon, icon, &pal.ink);
                        let text =
                            Self::line(ui, &[(&node.name, pal.text)], 13.0, inner.width() - 40.0);
                        let y = inner.center().y - text.size().y / 2.0;
                        ui.painter()
                            .galley(pos2(inner.left() + 32.0, y), text, pal.text);
                        if response.clicked() {
                            chosen = Some(id);
                        }
                    }
                    ui.add_space(4.0);
                }
            });
        if let Some(id) = chosen {
            self.model.select_place(id);
            self.filter.clear();
            self.after_change();
        }
    }

    // ---- toolbar ---------------------------------------------------------

    fn toolbar(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let rect = ui.max_rect();
        let mid = rect.center().y;
        ui.painter().hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(1.0, pal.separator),
        );
        let square = |x: f32| Rect::from_center_size(pos2(x, mid), vec2(28.0, 28.0));
        let mut x = rect.left() + 26.0;
        if self.icon_button(ui, square(x), Glyph::Back, self.model.can_go_back(), "Back") {
            self.model.back();
            self.after_change();
        }
        x += 30.0;
        if self.icon_button(
            ui,
            square(x),
            Glyph::Forward,
            self.model.can_go_forward(),
            "Forward",
        ) {
            self.model.forward();
            self.after_change();
        }
        x += 30.0;

        // Right to left: search, assistant, inspector, refresh.
        let search = Rect::from_min_max(
            pos2(rect.right() - 206.0, mid - 13.0),
            pos2(rect.right() - 14.0, mid + 13.0),
        );
        ui.painter().rect_filled(search, 7.0, pal.field);
        ui.painter().rect_stroke(
            search,
            7.0,
            Stroke::new(1.0, pal.separator),
            StrokeKind::Inside,
        );
        icons::glyph(
            ui.painter(),
            Glyph::Search,
            Rect::from_center_size(pos2(search.left() + 14.0, mid), vec2(13.0, 13.0)),
            pal.dim,
        );
        let edit_rect = Rect::from_min_max(
            pos2(search.left() + 26.0, search.top() + 1.0),
            pos2(search.right() - 22.0, search.bottom() - 1.0),
        );
        // The padding goes in the frame: a field with a frame of its own
        // takes no margin.
        let keyed = self.model.keyed(self.last_parent());
        let edit = egui::TextEdit::singleline(&mut self.filter)
            .hint_text(if keyed { "Filter or key" } else { "Filter" })
            .frame(Frame::NONE.inner_margin(Margin::symmetric(0, 4)))
            .desired_width(edit_rect.width());
        let response = ui.put(edit_rect, edit);
        if std::mem::take(&mut self.focus_search) {
            response.request_focus();
        }
        // Return takes what was typed as a key of the map or set in the last
        // column, which finds an entry that is not among the rows loaded.
        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            self.model
                .jump(self.model.columns().saturating_sub(1), &self.filter);
            self.jumped();
        }
        if response.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.filter.clear();
            response.surrender_focus();
        }
        if !self.filter.is_empty() {
            let clear = Rect::from_center_size(pos2(search.right() - 12.0, mid), vec2(14.0, 14.0));
            icons::glyph(ui.painter(), Glyph::Clear, clear, pal.faint);
            if ui
                .interact(clear, ui.scope_id().with("clear"), Sense::click())
                .clicked()
            {
                self.filter.clear();
            }
        }
        let mut right = search.left() - 24.0;
        if self.icon_button(
            ui,
            square(right),
            Glyph::Chat,
            true,
            "Show or hide the assistant",
        ) {
            self.chat.toggle();
        }
        right -= 32.0;
        if self.icon_button(
            ui,
            square(right),
            Glyph::Inspector,
            true,
            "Show or hide the inspector",
        ) {
            self.inspector = !self.inspector;
        }
        right -= 32.0;
        let tip = if self.live {
            "Stop watching the ship for changes"
        } else {
            "Watch the ship for changes"
        };
        if self.icon_button(ui, square(right), Glyph::Live, true, tip) {
            self.live = !self.live;
            self.poll_due = Instant::now();
        }
        if self.live {
            icons::glyph(
                ui.painter(),
                Glyph::Live,
                square(right).shrink(6.0),
                pal.accent,
            );
        }
        right -= 32.0;
        // A check made on its own account comes and goes without a spinner.
        if self.model.loading() && !self.model.polling() {
            let spinner = Rect::from_center_size(pos2(right, mid), vec2(16.0, 16.0));
            ui.put(spinner, egui::Spinner::new().size(14.0).color(pal.dim));
        } else if self.icon_button(
            ui,
            square(right),
            Glyph::Refresh,
            true,
            "Refresh from the ship",
        ) {
            let types = ui.input(|i| i.modifiers.shift);
            self.model.refresh(types);
            self.after_change();
        }

        let folder = self
            .model
            .column_parent(self.model.columns().saturating_sub(1));
        let title = Self::line(
            ui,
            &[(self.model.node(folder).title(), pal.text)],
            15.0,
            right - x - 40.0,
        );
        let y = mid - title.size().y / 2.0;
        // The font is loaded in one weight; a half-pixel double strike reads as semibold.
        ui.painter()
            .galley(pos2(x + 6.0, y), title.clone(), pal.text);
        ui.painter().galley(pos2(x + 6.5, y), title, pal.text);
    }

    // ---- columns ---------------------------------------------------------

    fn columns(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let count = self.model.columns();
        let width = self.column_width;
        let reveal = std::mem::take(&mut self.reveal);
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        ScrollArea::horizontal()
            .id_salt("columns")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let height = ui.available_height();
                let wanted = count as f32 * (width + 1.0) + 40.0;
                let (outer, background) = ui.allocate_exact_size(
                    vec2(wanted.max(ui.available_width()), height),
                    Sense::click(),
                );
                if background.clicked() {
                    self.model
                        .truncate(count.saturating_sub(1).min(self.model.path.len()));
                }
                for col in 0..count {
                    // A click in an earlier column has just shortened the
                    // path, and the columns past it are gone.
                    if col >= self.model.columns() {
                        break;
                    }
                    let rect = Rect::from_min_size(
                        outer.min + vec2(col as f32 * (width + 1.0), 0.0),
                        vec2(width, height),
                    );
                    let mut child =
                        ui.new_child(UiBuilder::new().max_rect(rect).id_salt(("column", col)));
                    child.set_clip_rect(rect.intersect(ui.clip_rect()));
                    self.column(&mut child, col);
                    let x = rect.right() + 0.5;
                    ui.painter()
                        .vline(x, rect.y_range(), Stroke::new(1.0, pal.separator));
                    let handle =
                        Rect::from_center_size(pos2(x, rect.center().y), vec2(7.0, height));
                    let drag =
                        ui.interact(handle, ui.scope_id().with(("divider", col)), Sense::drag());
                    if drag.hovered() || drag.dragged() {
                        ui.ctx().set_cursor_icon(CursorIcon::ResizeColumn);
                    }
                    if drag.dragged() {
                        self.column_width =
                            (self.column_width + drag.drag_delta().x).clamp(150.0, 560.0);
                    }
                    if reveal && col + 1 == count {
                        ui.scroll_to_rect(rect.expand2(vec2(12.0, 0.0)), Some(Align::Max));
                    }
                }
            });
    }

    fn column(&mut self, ui: &mut Ui, col: usize) {
        let pal = self.pal;
        let parent = self.model.column_parent(col);
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let message = |ui: &mut Ui, text: &str, color: Color32| {
            ui.add_space(14.0);
            Frame::new()
                .inner_margin(Margin::symmetric(14, 0))
                .show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(color)).wrap());
                });
        };
        match &self.model.node(parent).kids {
            Kids::Loading => {
                ui.add_space(18.0);
                ui.vertical_centered(|ui| ui.add(egui::Spinner::new().size(16.0).color(pal.dim)));
                return;
            }
            Kids::Failed(err) => {
                let err = err.clone();
                message(ui, &err, pal.danger);
                ui.add_space(10.0);
                let mut retry = false;
                ui.vertical_centered(|ui| retry = ui.button("Try Again").clicked());
                if retry {
                    // The failed node may sit above the nearest scry; reload from there.
                    self.model.path.truncate(col);
                    self.model.refresh(true);
                }
                return;
            }
            Kids::Unloaded => {
                self.model.expand(parent);
                return;
            }
            Kids::Leaf => return,
            Kids::Loaded { .. } => {}
        }
        if let What::Events { live, .. } = &self.model.node(parent).what {
            if self.model.children(parent).is_empty() {
                let text = if live.is_some() {
                    "Listening. Events appear here as the agent handles them."
                } else {
                    "Not listening."
                };
                message(ui, text, pal.dim);
                return;
            }
        }
        let rows = self.rows(col);
        let (more, loading_more) = match &self.model.node(parent).kids {
            Kids::Loaded {
                more, loading_more, ..
            } => (more.is_some(), *loading_more),
            _ => (false, false),
        };
        if rows.is_empty() && !more {
            let text = if self.filter.trim().is_empty() {
                "Empty"
            } else {
                "No matches"
            };
            message(ui, text, pal.faint);
            return;
        }
        let total = rows.len() + more as usize;
        let selected = self.model.path.get(col).copied();
        let is_last_selection = col + 1 == self.model.path.len();
        let mut clicked = None;
        let mut load_more = false;
        let mut area = ScrollArea::vertical()
            .id_salt(("rows", col))
            .auto_shrink([false, false]);
        if let Some((_, row)) = self.ensure.take_if(|(c, _)| *c == col) {
            let (offset, view) = self.offsets.get(&col).copied().unwrap_or((0.0, 400.0));
            let top = row as f32 * ROW;
            if top < offset {
                area = area.vertical_scroll_offset(top);
            } else if top + ROW > offset + view - 6.0 {
                area = area.vertical_scroll_offset(top + ROW - view + 6.0);
            }
        }
        if matches!(self.model.node(parent).what, What::Events { .. }) {
            area = area.stick_to_bottom(true);
        }
        let output = area.show_rows(ui, ROW, total, |ui, range| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            ui.add_space(if range.start == 0 { 4.0 } else { 0.0 });
            for index in range {
                let Some(&id) = rows.get(index) else {
                    load_more = self.more_row(ui, parent, loading_more);
                    continue;
                };
                let highlight = match selected == Some(id) {
                    true if is_last_selection => Highlight::Active,
                    true => Highlight::Idle,
                    false => Highlight::None,
                };
                if self.row(ui, id, highlight).clicked() {
                    clicked = Some(id);
                }
            }
        });
        self.offsets.insert(
            col,
            (output.state.clamped_offset().y, output.inner_rect.height()),
        );
        if let Some(id) = clicked {
            self.model.select(col, id);
            self.filter.clear();
            self.after_change();
        }
        if load_more {
            self.model.load_more(parent);
        }
    }

    fn row(&self, ui: &mut Ui, id: NodeId, highlight: Highlight) -> egui::Response {
        let pal = self.pal;
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let node = self.model.node(id);
        let inner = rect.shrink2(vec2(7.0, 0.5));
        let (text, dim, ink) = match highlight {
            Highlight::Active => {
                ui.painter().rect_filled(inner, 5.0, pal.accent);
                (
                    pal.on_accent,
                    pal.on_accent.gamma_multiply(0.78),
                    Ink::flat(pal.on_accent),
                )
            }
            Highlight::Idle => {
                ui.painter().rect_filled(inner, 5.0, pal.select_idle);
                (pal.text, pal.dim, pal.ink)
            }
            Highlight::None => {
                if response.hovered() {
                    ui.painter()
                        .rect_filled(inner, 5.0, pal.hover.gamma_multiply(0.7));
                }
                (pal.text, pal.dim, pal.ink)
            }
        };
        let icon = Rect::from_center_size(
            pos2(inner.left() + 14.0, inner.center().y),
            vec2(15.0, 15.0),
        );
        icons::draw(ui.painter(), node.icon, icon, &ink);
        let opens = !matches!(node.kids, Kids::Leaf);
        if opens {
            let chevron = Rect::from_center_size(
                pos2(inner.right() - 10.0, inner.center().y),
                vec2(9.0, 9.0),
            );
            icons::glyph(ui.painter(), Glyph::Chevron, chevron, dim);
        }
        let mut width = inner.width() - 28.0 - if opens { 20.0 } else { 6.0 };
        if self.model.changed(id) {
            width -= 12.0;
            let dot = pos2(inner.left() + 27.0 + width + 7.0, inner.center().y);
            let color = match highlight {
                Highlight::Active => pal.on_accent,
                _ => pal.changed,
            };
            ui.painter().circle_filled(dot, 3.0, color);
        }
        let detail = if node.detail.is_empty() {
            String::new()
        } else {
            format!("   {}", node.detail)
        };
        let line = Self::line(ui, &[(&node.name, text), (&detail, dim)], 13.0, width);
        let y = inner.center().y - line.size().y / 2.0;
        ui.painter()
            .galley(pos2(inner.left() + 27.0, y), line, text);
        response
    }

    fn more_row(&self, ui: &mut Ui, parent: NodeId, loading: bool) -> bool {
        let pal = self.pal;
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
        let inner = rect.shrink2(vec2(7.0, 0.5));
        if response.hovered() && !loading {
            ui.painter().rect_filled(inner, 5.0, pal.hover);
        }
        let text = if loading {
            "Loading…".to_string()
        } else {
            format!("Load more  ·  {}", self.model.status(parent))
        };
        let line = Self::line(ui, &[(&text, pal.accent)], 12.5, inner.width() - 30.0);
        ui.painter().galley(
            pos2(inner.left() + 27.0, inner.center().y - line.size().y / 2.0),
            line,
            pal.accent,
        );
        // Reaching the end of what is loaded fetches the next page, as scrolling would.
        !loading && (response.clicked() || ui.is_rect_visible(rect))
    }

    // ---- inspector -------------------------------------------------------

    fn inspector(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let id = self.model.selected();
        let info = self.model.info(id);
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        ScrollArea::vertical()
            .id_salt("inspector")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                Frame::new()
                    .inner_margin(Margin::symmetric(16, 14))
                    .show(ui, |ui| {
                        self.inspector_body(ui, id, &info, pal);
                    });
            });
    }

    fn inspector_body(&mut self, ui: &mut Ui, id: NodeId, info: &Info, pal: Palette) {
        let width = ui.available_width();
        if let Some(icon) = info.icon {
            let (rect, _) = ui.allocate_exact_size(vec2(width, 76.0), Sense::hover());
            icons::draw(
                ui.painter(),
                icon,
                Rect::from_center_size(rect.center(), vec2(64.0, 64.0)),
                &pal.ink,
            );
        }
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(&info.title).size(15.0).color(pal.text)).wrap());
        if !info.subtitle.is_empty() {
            ui.label(RichText::new(&info.subtitle).size(12.0).color(pal.dim));
        }
        if let Some(err) = &info.error {
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(err).size(12.0).color(pal.danger)).wrap());
        }

        if !info.rows.is_empty() {
            ui.add_space(10.0);
            ui.label(RichText::new("Information").size(12.5).color(pal.text));
            ui.spacing_mut().item_spacing.y = 0.0;
            for (key, value) in &info.rows {
                let shown: String = if value.chars().count() > 420 {
                    value
                        .chars()
                        .take(420)
                        .chain(std::iter::once('…'))
                        .collect()
                } else {
                    value.clone()
                };
                let mut job = LayoutJob::single_section(
                    shown,
                    TextFormat {
                        font_id: FontId::proportional(12.0),
                        color: pal.text,
                        ..Default::default()
                    },
                );
                job.wrap = TextWrapping {
                    max_width: (width - 78.0).max(40.0),
                    ..Default::default()
                };
                let galley = ui.painter().layout_job(job);
                let height = galley.size().y.max(15.0) + 10.0;
                let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
                ui.painter().hline(
                    rect.x_range(),
                    rect.top(),
                    Stroke::new(1.0, pal.separator.gamma_multiply(0.7)),
                );
                ui.painter().text(
                    rect.left_top() + vec2(0.0, 5.0),
                    Align2::LEFT_TOP,
                    key,
                    FontId::proportional(12.0),
                    pal.dim,
                );
                ui.painter()
                    .galley(rect.left_top() + vec2(78.0, 5.0), galley, pal.text);
                if response.on_hover_text("Click to copy").clicked() {
                    ui.ctx().copy_text(value.clone());
                    self.toast = Some((
                        format!("Copied {}", key.to_lowercase()),
                        false,
                        Instant::now(),
                    ));
                }
            }
            ui.spacing_mut().item_spacing.y = 6.0;
        }

        if let Some(preview) = &info.preview {
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Preview").size(12.5).color(pal.text));
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("Copy").clicked() {
                        ui.ctx().copy_text(info.copy.clone().unwrap_or_default());
                        self.toast = Some(("Copied".into(), false, Instant::now()));
                    }
                });
            });
            let shown: String = if preview.chars().count() > 24_000 {
                preview
                    .chars()
                    .take(24_000)
                    .chain(std::iter::once('…'))
                    .collect()
            } else {
                preview.clone()
            };
            Frame::new()
                .fill(pal.field)
                .corner_radius(6)
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    let text = if info.preview_is_text {
                        RichText::new(shown).size(12.5).color(pal.text)
                    } else {
                        RichText::new(shown).monospace().size(11.5).color(pal.text)
                    };
                    ui.add(egui::Label::new(text).wrap());
                });
            if let Some(label) = &info.more_bytes {
                if ui.button(label).clicked() {
                    self.model.load_bytes(id);
                }
            }
        }

        if let Some(action) = &info.action {
            ui.add_space(12.0);
            if self.confirm == Some(id) {
                ui.label(
                    RichText::new("This cannot be undone.")
                        .size(12.0)
                        .color(pal.dim),
                );
                ui.horizontal(|ui| {
                    let confirm =
                        egui::Button::new(RichText::new(action.label()).color(Color32::WHITE))
                            .fill(pal.danger)
                            .stroke(Stroke::NONE);
                    if ui.add(confirm).clicked() {
                        self.model.act(id);
                        self.confirm = None;
                    }
                    if ui.button("Cancel").clicked() {
                        self.confirm = None;
                    }
                });
            } else if ui.button(format!("{}…", action.label())).clicked() {
                self.confirm = Some(id);
            }
        }

        if let What::Events { live, .. } = &self.model.node(id).what {
            ui.add_space(12.0);
            let label = if live.is_some() {
                "Stop Listening"
            } else {
                "Listen"
            };
            if ui.button(label).clicked() {
                self.model.toggle_events(id);
            }
        }

        if let Some(app) = &info.query_app {
            ui.add_space(14.0);
            ui.label(RichText::new("Query").size(12.5).color(pal.text));
            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "Hoon, evaluated against %{app}'s state as %dbug does: `-` is the state and `bowl` is in scope."
                    ))
                    .size(11.5)
                    .color(pal.dim),
                )
                .wrap(),
            );
            let edit = egui::TextEdit::multiline(&mut self.query)
                .font(egui::TextStyle::Monospace)
                .hint_text("-")
                .desired_rows(3)
                .desired_width(f32::INFINITY);
            let response = ui.add(edit);
            let submit = response.has_focus()
                && ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter));
            let run = egui::Button::new(RichText::new("Run").color(pal.on_accent))
                .fill(pal.accent)
                .stroke(Stroke::NONE);
            if (ui.add(run).clicked() || submit) && !self.query.trim().is_empty() {
                let query = self.query.clone();
                self.model.run_query(id, &query);
                self.after_change();
            }
        }
    }

    // ---- bars ------------------------------------------------------------

    fn path_bar(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let rect = ui.max_rect();
        ui.painter()
            .hline(rect.x_range(), rect.top(), Stroke::new(1.0, pal.separator));
        let mut x = rect.left() + 12.0;
        let mid = rect.center().y;
        let mut crumbs: Vec<(Option<usize>, Icon, String)> = Vec::new();
        if let Conn::Online { name, .. } = &self.model.conn {
            crumbs.push((None, Icon::Disk, format!("~{name}")));
        }
        crumbs.push((
            Some(0),
            self.model.node(self.model.place).icon,
            self.model.node(self.model.place).name.clone(),
        ));
        for (i, &id) in self.model.path.iter().enumerate() {
            crumbs.push((
                Some(i + 1),
                self.model.node(id).icon,
                self.model.node(id).title().to_string(),
            ));
        }
        let mut cut = None;
        for (i, (depth, icon, name)) in crumbs.iter().enumerate() {
            if x > rect.right() - 40.0 {
                break;
            }
            if i != 0 {
                icons::glyph(
                    ui.painter(),
                    Glyph::Chevron,
                    Rect::from_center_size(pos2(x + 3.0, mid), vec2(7.0, 7.0)),
                    pal.faint,
                );
                x += 12.0;
            }
            let text = Self::line(ui, &[(name, pal.dim)], 11.5, 170.0);
            let width = 16.0 + text.size().x;
            let hit = Rect::from_min_size(
                pos2(x - 2.0, rect.top() + 2.0),
                vec2(width + 4.0, rect.height() - 4.0),
            );
            let response = ui.interact(hit, ui.scope_id().with(("crumb", i)), Sense::click());
            if response.hovered() && depth.is_some() {
                ui.painter().rect_filled(hit, 4.0, pal.hover);
            }
            icons::draw(
                ui.painter(),
                *icon,
                Rect::from_center_size(pos2(x + 6.0, mid), vec2(12.0, 12.0)),
                &pal.ink,
            );
            ui.painter()
                .galley(pos2(x + 16.0, mid - text.size().y / 2.0), text, pal.dim);
            if response.clicked() {
                cut = *depth;
            }
            x += width + 8.0;
        }
        if let Some(depth) = cut {
            self.model.truncate(depth);
            self.after_change();
        }
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let rect = ui.max_rect();
        ui.painter()
            .hline(rect.x_range(), rect.top(), Stroke::new(1.0, pal.separator));
        let folder = self.last_parent();
        let mut text = self.model.status(folder);
        if !self.filter.trim().is_empty() {
            let shown = self.rows(self.model.columns().saturating_sub(1)).len();
            text = format!("{shown} shown of {text}");
            if self.model.keyed(folder) {
                text.push_str("   ·   Return finds this key on the ship");
            }
        }
        if let Some(cost) = &self.model.last {
            if !text.is_empty() {
                text.push_str("   ·   ");
            }
            text.push_str(&format!(
                "last request {} ms, {} returned",
                cost.millis,
                crate::wine::byte_size(cost.received as u64)
            ));
        }
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(11.5),
            pal.dim,
        );
    }

    fn toasts(&mut self, ctx: &egui::Context) {
        if let Some((text, error)) = self.model.notice.take() {
            self.toast = Some((text, error, Instant::now()));
        }
        let Some((text, error, since)) = &self.toast else {
            return;
        };
        let life = if *error { 9.0 } else { 3.0 };
        if since.elapsed().as_secs_f32() > life {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        let pal = self.pal;
        let fill = if *error {
            pal.danger
        } else {
            Color32::from_rgb(52, 52, 56)
        };
        egui::Area::new(egui::Id::unique("toast"))
            .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -64.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(fill)
                    .corner_radius(10)
                    .inner_margin(Margin::symmetric(14, 8))
                    .show(ui, |ui| {
                        ui.set_max_width(520.0);
                        ui.add(
                            egui::Label::new(RichText::new(text).size(12.5).color(Color32::WHITE))
                                .wrap(),
                        );
                    });
            });
    }
}

impl eframe::App for App {
    fn on_exit(&mut self) {
        self.chat.clear();
        self.model.shutdown();
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        let Some(shot) = &mut self.shot else { return };
        // Nothing gives a window focus where there is no display to see it
        // on, and a field in a window without it takes no keys.
        raw.focused = true;
        raw.events.extend(shot.feed.pop_front());
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.model.pump();
        self.jumped();
        self.pal = Palette::of(ui.visuals().dark_mode);
        let pal = self.pal;
        if !self.model.online() {
            // A conversation is about one ship, and ends with the connection.
            self.chat.clear();
            self.connect_sheet(ui);
            self.screenshot(&ctx);
            return;
        }
        if let Some(mut names) = self.pending_go.take() {
            let place = names.remove(0);
            if let Some(place) = self.model.place_named(&place) {
                self.model.go(place, names);
                self.reveal = true;
            }
        }
        self.chat_tick(&ctx);
        self.watch(&ctx);
        if !self.chat.in_settings() {
            self.keys(&ctx);
        }
        if self.seen_path != self.model.path {
            self.seen_path = self.model.path.clone();
            self.reveal = true;
        }

        let plain = |fill: Color32| Frame::new().fill(fill);
        Panel::left("sidebar")
            .default_size(178.0)
            .size_range(150.0..=300.0)
            .frame(plain(pal.sidebar))
            .show(ui, |ui| self.sidebar(ui));
        if self.chat.open {
            Panel::right("assistant")
                .default_size(340.0)
                .size_range(280.0..=560.0)
                .frame(plain(pal.window))
                .show(ui, |ui| self.chat_panel(ui));
        }
        Panel::top("toolbar")
            .exact_size(TOOLBAR)
            .frame(plain(pal.toolbar))
            .show_separator_line(false)
            .show(ui, |ui| self.toolbar(ui));
        Panel::bottom("status")
            .exact_size(22.0)
            .frame(plain(pal.toolbar))
            .show_separator_line(false)
            .show(ui, |ui| self.status_bar(ui));
        Panel::bottom("path")
            .exact_size(24.0)
            .frame(plain(pal.window))
            .show_separator_line(false)
            .show(ui, |ui| self.path_bar(ui));
        if self.inspector {
            Panel::right("inspector")
                .default_size(292.0)
                .size_range(230.0..=520.0)
                .frame(plain(pal.window))
                .show(ui, |ui| self.inspector(ui));
        }
        // Two panels, so that the height chosen for the open one is kept
        // while it is closed.
        let docs = if self.docs_open {
            Panel::bottom("docs")
                .resizable(true)
                .default_size(196.0)
                .size_range(96.0..=480.0)
        } else {
            Panel::bottom("docs-closed").exact_size(DOCS_BAR)
        };
        docs.frame(plain(pal.window))
            .show_separator_line(false)
            .show(ui, |ui| self.docs_panel(ui));
        egui::CentralPanel::default()
            .frame(plain(pal.window))
            .show(ui, |ui| self.columns(ui));
        self.settings_dialog(&ctx);
        self.toasts(&ctx);
        self.screenshot(&ctx);
    }
}

fn save_png(path: &str, image: &egui::ColorImage) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut encoder = png::Encoder::new(
        std::io::BufWriter::new(file),
        image.resolution()[0] as u32,
        image.resolution()[1] as u32,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    let bytes: Vec<u8> = image
        .pixels()
        .iter()
        .flat_map(|p| p.to_srgba_unmultiplied())
        .collect();
    writer.write_image_data(&bytes).map_err(|e| e.to_string())
}
