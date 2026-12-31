use std::time::Instant;

use eframe::egui::{Checkbox, Frame, Image, Label, Margin, Rect, RichText, ScrollArea, Ui, load::Bytes, pos2, vec2};
use url::Url;

use super::{
    Acts, App,
    code::CodeView,
    theme::{look, mono, strong, text as text_font},
    widgets::{button, code, empty, heading, primary, quiet, strip, tabs},
};
use crate::{
    address::host_of,
    json,
    model::{BodyView, Failure, Outcome, Response, Settings, Stage},
};

pub fn size(bytes: u64) -> String {
    match bytes as f64 {
        b if b < 1024.0 => format!("{bytes} B"),
        b if b < 1024.0 * 1024.0 => format!("{:.1} KB", b / 1024.0),
        b => format!("{:.1} MB", b / 1024.0 / 1024.0),
    }
}
pub fn time(ms: f64) -> String {
    match ms {
        ms if ms < 10.0 => format!("{ms:.1} ms"),
        ms if ms < 10_000.0 => format!("{ms:.0} ms"),
        ms => format!("{:.1} s", ms / 1000.0),
    }
}

const STAGES: [(Stage, &str); 6] = [
    (Stage::Prepare, "Prepare"),
    (Stage::Dns, "Host"),
    (Stage::Connect, "Connect"),
    (Stage::Tls, "Secure"),
    (Stage::Response, "Response"),
    (Stage::Download, "Download"),
];

fn title(failure: &Failure) -> &'static str {
    match failure.stage {
        Stage::Variables => "A variable has no value",
        Stage::Prepare => "This request is not ready to send",
        Stage::Dns => "The host name was not found",
        Stage::Connect => "The server did not accept a connection",
        Stage::Tls if failure.code.starts_with("CERT") => "The server’s certificate is not trusted",
        Stage::Tls => "A secure connection could not be made",
        Stage::Response => "The server did not answer",
        Stage::Download => "The response stopped before the end",
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Body,
    Headers,
    Timing,
    Sent,
}

/// What came back from one send, with how the user is looking at it.
pub struct Panel {
    pub outcome: Outcome,
    pub tab: Tab,
    pub raw: bool,
    text: Option<CodeView>,
    formatted: Option<CodeView>,
}

impl Panel {
    /// Prepares an outcome for display. Formatting a large body takes a moment, so this suits a worker thread.
    pub fn new(mut outcome: Outcome) -> Self {
        let text = match &mut outcome {
            Outcome::Response(Response { body: BodyView::Text { text, .. }, .. }) => Some(std::mem::take(text)),
            _ => None,
        };
        let formatted = text.as_deref().and_then(json::format).map(|text| CodeView::new(text, true));
        let text = text.map(|text| CodeView::new(text, formatted.is_some()));
        Self { outcome, tab: Tab::Body, raw: false, text, formatted }
    }

    pub fn keep_view_of(&mut self, old: &Self) {
        (self.tab, self.raw) = (old.tab, old.raw);
    }

    fn code(&mut self) -> Option<&mut CodeView> {
        if self.raw || self.formatted.is_none() { self.text.as_mut() } else { self.formatted.as_mut() }
    }

    pub fn open_find(&mut self) {
        if let Some(code) = self.code() {
            code.open_find();
            self.tab = Tab::Body;
        }
    }

    pub fn show(&mut self, ui: &mut Ui, settings: &Settings, retry: fn(&mut App), acts: &mut Acts) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let response = match &self.outcome {
            Outcome::Response(response) => response.clone_without_body(),
            Outcome::Failure(failure) => return show_failure(ui, failure, retry, acts),
        };
        summary(ui, &response, settings);
        let count = response.headers.len().to_string();
        let options = [
            (Tab::Body, "Body", String::new()),
            (Tab::Headers, "Headers", count),
            (Tab::Timing, "Timing", String::new()),
            (Tab::Sent, "Sent", String::new()),
        ];
        tabs(ui, &options, &mut self.tab);
        let frame = Frame::new().inner_margin(Margin::symmetric(16, 12));
        if self.tab == Tab::Body {
            frame.show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                self.show_body(ui, &response, acts);
            });
            return;
        }
        ScrollArea::vertical().id_salt(self.tab as u8).auto_shrink(false).show(ui, |ui| {
            frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 10.0;
                match self.tab {
                    Tab::Timing => timing(ui, &response),
                    Tab::Sent => sent(ui, &response),
                    _ => header_table(ui, &response.headers),
                }
            });
        });
    }

    fn show_body(&mut self, ui: &mut Ui, response: &Response, acts: &mut Acts) {
        let body = match &self.outcome {
            Outcome::Response(r) => &r.body,
            Outcome::Failure(_) => return,
        };
        let truncated = matches!(body, BodyView::Text { truncated: true, .. });
        let is_empty = *body == BodyView::Empty;
        let is_text = self.text.is_some();
        let id = response.history_id;
        ui.horizontal(|ui| {
            if self.formatted.is_some() {
                let mut on = !self.raw;
                if ui.add(Checkbox::new(&mut on, "Format JSON")).changed() {
                    self.raw = !on;
                }
            }
            if is_text
                && button(ui, "Copy")
                && let Some(code) = self.code()
            {
                let text = code.text.clone();
                acts.run(move |app| app.copy(text, "Response copied"));
            }
            if !is_empty && id != 0 && button(ui, "Save to file") {
                acts.run(move |app| app.save_body(id));
            }
            if is_text && ui.button("Find").on_hover_text("Ctrl+F").clicked() {
                self.open_find();
            }
        });
        if truncated {
            ui.label(quiet(ui, "Showing the first 5 MB. Saving keeps all of it."));
        }
        let words = match &self.outcome {
            Outcome::Response(Response { body: BodyView::Image(bytes), .. }) => {
                let kind = if bytes.starts_with(b"<") { ".svg" } else { "" };
                let uri = format!("bytes://response-{id}{kind}");
                let image = Image::from_bytes(uri, Bytes::from(bytes.clone())).alt_text("Response body").max_size(ui.available_size());
                ScrollArea::both().auto_shrink(false).show(ui, |ui| ui.add(image.shrink_to_fit()));
                return;
            }
            _ if is_empty => "The response has no body.",
            _ if !is_text => "This is binary data, so there is nothing to read here. Save it to open it in another app.",
            _ => "",
        };
        match self.code() {
            Some(code) => code.show(ui),
            None => drop(ui.label(quiet(ui, words))),
        }
    }
}

impl Response {
    /// Copies everything but the body, which may be large.
    fn clone_without_body(&self) -> Self {
        Self {
            headers: self.headers.clone(),
            status_text: self.status_text.clone(),
            redirects: self.redirects.clone(),
            sent: self.sent.clone(),
            body: BodyView::Empty,
            ..*self
        }
    }
}

fn summary(ui: &mut Ui, response: &Response, settings: &Settings) {
    let look = look(ui);
    strip(ui, look.panel, Margin::symmetric(16, 10), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(18.0, 4.0);
            let color = if response.status >= 400 { look.accent } else { look.ink };
            let status = format!("{} {}", response.status, response.status_text);
            ui.label(RichText::new(status.trim()).font(strong(24.0)).color(color));
            ui.label(time(response.timing.total));
            ui.label(size(response.body_bytes));
            match response.redirects.len() {
                0 => {}
                1 => drop(ui.label("1 redirect")),
                n => drop(ui.label(format!("{n} redirects"))),
            }
            let url = Url::parse(&response.sent.url).ok().filter(|url| url.scheme() == "https");
            if url.is_some_and(|url| settings.insecure_hosts.contains(&host_of(&url))) {
                ui.label(RichText::new(" Certificate not checked ").background_color(look.blush));
            }
        });
    });
}

fn show_failure(ui: &mut Ui, failure: &Failure, retry: fn(&mut App), acts: &mut Acts) {
    let look = look(ui);
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        Frame::new().inner_margin(Margin::symmetric(16, 22)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 14.0;
            heading(ui, title(failure), 24.0);
            ui.add(Label::new(&failure.message).selectable(true).wrap());

            let secure = failure.sent.as_ref().is_none_or(|sent| sent.url.starts_with("https:"));
            let stage = if failure.stage == Stage::Variables { Stage::Prepare } else { failure.stage };
            let stages: Vec<_> = STAGES.iter().filter(|(s, _)| secure || *s != Stage::Tls).collect();
            let gap = 4.0;
            let per_row = ((ui.available_width() / 72.0) as usize).clamp(1, stages.len());
            for row in stages.chunks(per_row) {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), eframe::egui::Sense::hover());
                let width = (rect.width() - gap * (per_row - 1) as f32) / per_row as f32;
                for (index, (at, name)) in row.iter().enumerate() {
                    let (fill, ink, state) = if *at < stage {
                        (look.ink, look.bg, "Done")
                    } else if *at == stage {
                        (look.accent, look.on_accent, "Failed")
                    } else {
                        (look.panel, look.quiet, "Not run")
                    };
                    let min = rect.min + vec2(index as f32 * (width + gap), 0.0);
                    let cell = Rect::from_min_size(min, vec2(width, 52.0));
                    ui.painter().rect_filled(cell, 0.0, fill);
                    let line = |top: f32| Rect::from_min_size(min + vec2(4.0, top), vec2(width - 8.0, 20.0));
                    ui.put(
                        line(6.0),
                        Label::new(RichText::new(*name).font(strong(14.0)).color(ink)).truncate().halign(eframe::egui::Align::Min),
                    );
                    ui.put(
                        line(26.0),
                        Label::new(RichText::new(state).font(text_font(13.0)).color(ink)).truncate().halign(eframe::egui::Align::Min),
                    );
                }
            }
            ui.horizontal_wrapped(|ui| {
                if failure.stage == Stage::Variables && primary(ui, true, "Set variables").clicked() {
                    acts.run(App::show_environments);
                }
                if failure.stage == Stage::Tls && failure.code.starts_with("CERT") {
                    if primary(ui, true, "Choose a CA certificate").clicked() {
                        acts.run(move |app| {
                            if app.pick_ca() {
                                retry(app);
                            }
                        });
                    }
                    if button(ui, &format!("Skip checks for {}", failure.host)) {
                        let host = failure.host.clone();
                        acts.run(move |app| {
                            app.change(|s| {
                                if !s.insecure_hosts.contains(&host) {
                                    s.insecure_hosts.push(host);
                                }
                            });
                            retry(app);
                        });
                    }
                }
                if (failure.code == "TIMEOUT" || matches!(failure.stage, Stage::Connect | Stage::Dns))
                    && button(ui, "Timeout and proxy settings")
                {
                    acts.run(App::show_settings);
                }
                if button(ui, "Copy details") {
                    let sent = failure.sent.as_ref().map(|sent| format!("{} {}", sent.method, sent.url)).unwrap_or_default();
                    let details = format!("{}\n{}\n{}\n{sent}", title(failure), failure.message, failure.code);
                    acts.run(move |app| app.copy(details, "Details copied"));
                }
            });
            ui.label(quiet(ui, &failure.code));
        });
    });
}

fn header_table(ui: &mut Ui, headers: &[(String, String)]) {
    let look = look(ui);
    ui.spacing_mut().item_spacing.y = 0.0;
    let width = ui.available_width();
    for (name, value) in headers {
        let row = ui.horizontal_top(|ui| {
            let mut cell = |words: RichText, width: f32| {
                ui.allocate_ui(vec2(width, 0.0), |ui| {
                    ui.set_width(width);
                    Frame::new().inner_margin(Margin::symmetric(0, 6)).show(ui, |ui| ui.add(Label::new(words).selectable(true).wrap()));
                });
            };
            cell(RichText::new(name).font(strong(13.5)), width * 0.32);
            cell(code(value), width * 0.68 - 12.0);
        });
        ui.painter().hline(row.response.rect.x_range(), row.response.rect.bottom(), eframe::egui::Stroke::new(1.0, look.line));
    }
}

fn timing(ui: &mut Ui, response: &Response) {
    let look = look(ui);
    let t = &response.timing;
    let phases = [("Host", t.dns), ("Connect", t.connect), ("Secure", t.tls), ("Wait", t.wait), ("Download", t.download)];
    let whole = phases.iter().map(|(_, ms)| ms).sum::<f64>().max(0.001);
    let mut before = 0.0;
    for (name, ms) in phases {
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(vec2(80.0, 22.0), eframe::egui::Layout::left_to_right(eframe::egui::Align::Center), |ui| {
                ui.set_min_width(80.0);
                ui.label(name);
            });
            let width = (ui.available_width() - 78.0).max(20.0);
            let (track, _) = ui.allocate_exact_size(vec2(width, 20.0), eframe::egui::Sense::hover());
            ui.painter().rect_filled(track, 4.0, look.panel);
            let left = track.left() + track.width() * (before / whole) as f32;
            let right = (left + (track.width() * (ms / whole) as f32).max(2.0)).min(track.right());
            ui.painter().rect_filled(
                Rect::from_min_max(pos2(left.min(right - 2.0), track.top()), pos2(right, track.bottom())),
                3.0,
                look.accent,
            );
            ui.label(time(ms));
        });
        before += ms;
    }
    if !response.redirects.is_empty() {
        ui.label(format!("These phases are for the last address. The total of {} includes the redirects:", time(t.total)));
        for (index, redirect) in response.redirects.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{}. {} from", index + 1, redirect.status));
                ui.label(code(&redirect.url));
            });
        }
    }
}

fn sent(ui: &mut Ui, response: &Response) {
    let look = look(ui);
    let sent = &response.sent;
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(&sent.method).font(strong(14.0)));
        ui.add(Label::new(code(&sent.url)).selectable(true).wrap());
    });
    header_table(ui, &sent.headers);
    if !sent.body.is_empty() {
        ui.add_space(10.0);
        Frame::new().fill(look.panel).corner_radius(6).inner_margin(12).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(Label::new(RichText::new(&sent.body).font(mono(13.5))).selectable(true).wrap());
        });
    }
}

pub fn waiting(ui: &mut Ui, since: Instant) {
    let seconds = since.elapsed().as_secs_f64();
    empty(ui, "Waiting for a response", &format!("{seconds:.1} seconds. Press Esc to cancel."));
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
}
