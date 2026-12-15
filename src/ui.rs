use crate::{
    Result, assets, logging,
    market::{self, Prices, unit_name},
    rumours::Ratings,
    settings::{self, Settings},
    windows::OverlayRates,
};
use eframe::egui::{self, Color32, RichText, Stroke, Ui};
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const BACK: Color32 = Color32::from_rgb(18, 19, 21);
const PANEL: Color32 = Color32::from_rgb(25, 26, 29);
const INPUT: Color32 = Color32::from_rgb(33, 34, 38);
const LINE: Color32 = Color32::from_rgb(113, 117, 126);
const TEXT: Color32 = Color32::from_rgb(240, 239, 235);
const MUTED: Color32 = Color32::from_rgb(176, 179, 186);
const GOLD: Color32 = Color32::from_rgb(231, 194, 122);
const ERROR: Color32 = Color32::from_rgb(255, 158, 150);
const GUTTER: i8 = 24;
const RUNE_ROW_HEIGHT: f32 = 38.;
const RUNE_TILE: Color32 = Color32::from_rgb(222, 207, 182);
const TIERS: [&str; 9] = ["S+", "S", "A+", "A", "B+", "B", "C", "D", "F"];

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Settings,
    Rumours,
    Runes,
    Info,
    Logs,
}

#[derive(Deserialize)]
struct RuneBook {
    runes: Vec<Rune>,
}
#[derive(Deserialize)]
struct Rune {
    id: String,
    class: String,
    name: HashMap<String, String>,
    effect: HashMap<String, Vec<String>>,
}

struct RuneRow {
    name: String,
    effect: String,
    class: &'static str,
    icon: Option<egui::TextureHandle>,
}

struct Window {
    runes: Option<Result<Vec<RuneRow>>>,
    rune_job: Option<mpsc::Receiver<Result<Vec<RuneRow>>>>,
    logs: Option<Result<Vec<String>>>,
    log_job: Option<mpsc::Receiver<Result<Vec<String>>>>,
    next_log_read: Instant,
    logo: egui::TextureHandle,
    app_name: egui::TextureHandle,
    tab: Tab,
    settings_file: PathBuf,
    settings: Settings,
    loaded: Option<String>,
    load_error: Option<String>,
    notice: Option<(String, bool)>,
    updates: crate::update::Updates,
    league_job: Option<mpsc::Receiver<Result<Vec<String>>>>,
    leagues: Option<Result<Vec<String>>>,
    currency_job: Option<mpsc::Receiver<Result<Prices>>>,
    currency_league: Option<String>,
    currency: Option<Result<Prices>>,
    saved_league: Option<String>,
    rumour_job: Option<mpsc::Receiver<Result<Ratings>>>,
    rumours: Option<Ratings>,
    rumour_error: Option<String>,
    custom_name: String,
    custom_tier: String,
}

pub fn run() -> Result<()> {
    let file = settings::directory()
        .ok_or("LOCALAPPDATA is not set")?
        .join("settings.json");
    let logo = assets::image("app-icon.png")?.into_rgba8();
    let pixels = egui::ColorImage::from_rgba_unmultiplied(
        [logo.width() as usize, logo.height() as usize],
        logo.as_raw(),
    );
    let app_name = assets::image("app-name.png")?.into_rgba8();
    let app_name = egui::ColorImage::from_rgba_unmultiplied(
        [app_name.width() as usize, app_name.height() as usize],
        app_name.as_raw(),
    );
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900., 936.])
            .with_resizable(false)
            .with_maximize_button(false)
            .with_icon(egui::IconData {
                rgba: logo.as_raw().clone(),
                width: logo.width(),
                height: logo.height(),
            }),
        ..Default::default()
    };
    eframe::run_native(
        "Price Oxide",
        options,
        Box::new(move |cc| {
            crate::windows::configure_settings_window();
            theme(&cc.egui_ctx);
            let logo = cc
                .egui_ctx
                .load_texture("app-icon", pixels, egui::TextureOptions::LINEAR);
            let (loaded, settings, load_error) = match settings::snapshot(&file).and_then(|raw| {
                let parsed = raw
                    .as_deref()
                    .map(Settings::parse)
                    .transpose()?
                    .unwrap_or_default();
                Ok((raw, parsed))
            }) {
                Ok((raw, parsed)) => (raw, parsed, None),
                Err(error) => (
                    None,
                    Settings::default(),
                    Some(format!(
                        "Cannot read settings: {error}. Repair the file before saving."
                    )),
                ),
            };
            if load_error.is_some() {
                log::warn!(
                    "Settings could not be loaded. Saving is disabled until the file is repaired."
                );
            }
            log::info!("Settings window ready.");
            Ok(Box::new(Window {
                runes: None,
                rune_job: None,
                logs: None,
                log_job: None,
                next_log_read: Instant::now(),
                logo,
                app_name: cc.egui_ctx.load_texture(
                    "app-name",
                    app_name,
                    egui::TextureOptions::LINEAR,
                ),
                tab: Tab::Settings,
                settings_file: file,
                saved_league: settings.league.clone(),
                settings,
                loaded,
                load_error,
                notice: None,
                updates: crate::update::Updates::for_settings(),
                league_job: Some(background(&cc.egui_ctx, |_| market::league_choices())),
                leagues: None,
                currency_job: None,
                currency_league: None,
                currency: None,
                rumour_job: None,
                rumours: None,
                rumour_error: None,
                custom_name: String::new(),
                custom_tier: "A".into(),
            }))
        }),
    )
    .map_err(|error| format!("Cannot open the settings window: {error}").into())
}

fn load_runes(ctx: &egui::Context) -> Result<Vec<RuneRow>> {
    let path = "runes/runes.json";
    let book: RuneBook =
        serde_json::from_slice(assets::bytes(path)?).map_err(|error| format!("{path}: {error}"))?;
    let mut runes: Vec<_> = book
        .runes
        .into_iter()
        .map(|mut rune| {
            let icon = assets::image(&format!("runes/tome/{}.png", rune.id))
                .ok()
                .map(|img| {
                    let img = img.into_rgba8();
                    let rgba = egui::ColorImage::from_rgba_unmultiplied(
                        [img.width() as usize, img.height() as usize],
                        img.as_raw(),
                    );
                    ctx.load_texture(&rune.id, rgba, egui::TextureOptions::LINEAR)
                });
            RuneRow {
                name: rune.name.remove("en").unwrap_or(rune.id),
                effect: rune
                    .effect
                    .remove("en")
                    .map(|e| e.join(" · "))
                    .unwrap_or_default(),
                class: match rune.class.as_str() {
                    "loot" => "Loot",
                    "weaker" => "Weaker",
                    "neutral" => "Neutral",
                    _ => "Danger",
                },
                icon,
            }
        })
        .collect();
    runes.sort_by_key(|rune| match rune.class {
        "Loot" => 0,
        "Weaker" => 1,
        "Neutral" => 2,
        _ => 3,
    });
    Ok(runes)
}

fn background<T: Send + 'static>(
    ctx: &egui::Context,
    work: impl FnOnce(&egui::Context) -> Result<T> + Send + 'static,
) -> mpsc::Receiver<Result<T>> {
    let ctx = ctx.clone();
    let (send, recv) = mpsc::channel();
    thread::spawn(move || {
        let _ = send.send(work(&ctx));
        ctx.request_repaint();
    });
    recv
}

fn take_result<T>(job: &mut Option<mpsc::Receiver<Result<T>>>) -> Option<Result<T>> {
    let result = match job.as_ref()?.try_recv() {
        Ok(result) => result,
        Err(mpsc::TryRecvError::Empty) => return None,
        Err(mpsc::TryRecvError::Disconnected) => Err("The background task stopped.".into()),
    };
    *job = None;
    Some(result)
}

fn theme(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Some(root) = std::env::var_os("SystemRoot") {
        let directory = PathBuf::from(root).join("Fonts");
        if let Ok(font) = fs::read(directory.join("segoeui.ttf")) {
            fonts
                .font_data
                .insert("Segoe UI".into(), egui::FontData::from_owned(font).into());
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "Segoe UI".into());
        }
    }
    ctx.set_fonts(fonts);
    let mut style = (*ctx.global_style()).clone();
    style.spacing.item_spacing = egui::vec2(10., 8.);
    style.spacing.interact_size.y = 30.;
    style.spacing.button_padding = egui::vec2(11., 5.);
    style.animation_time = 0.;
    style.visuals = egui::Visuals::dark();
    let v = &mut style.visuals;
    v.panel_fill = BACK;
    v.window_fill = PANEL;
    v.extreme_bg_color = INPUT;
    v.faint_bg_color = PANEL;
    v.override_text_color = Some(TEXT);
    v.hyperlink_color = GOLD;
    v.selection.bg_fill = Color32::from_rgb(84, 66, 36);
    v.selection.stroke = Stroke::new(1.0_f32, GOLD);
    for (widget, color, border) in [
        (&mut v.widgets.inactive, INPUT, LINE),
        (&mut v.widgets.hovered, Color32::from_rgb(45, 47, 52), MUTED),
        (&mut v.widgets.active, PANEL, GOLD),
        (&mut v.widgets.open, PANEL, GOLD),
    ] {
        widget.bg_fill = color;
        widget.weak_bg_fill = color;
        widget.bg_stroke = Stroke::new(1.0_f32, border);
        widget.corner_radius = egui::CornerRadius::same(6);
        widget.fg_stroke = Stroke::new(1.0_f32, TEXT);
        widget.expansion = 0.;
    }
    ctx.set_global_style(style);
}

fn section(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) -> egui::Rect {
    egui::Frame::new()
        .fill(PANEL)
        .corner_radius(8.)
        .inner_margin(14.)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(title).strong().size(15.));
            ui.add_space(2.);
            body(ui);
        })
        .response
        .rect
}

fn section_row(ui: &mut Ui, draw: impl FnOnce(&mut [Ui]) -> [egui::Rect; 2]) {
    let backgrounds: [_; 2] = std::array::from_fn(|_| ui.painter().add(egui::Shape::Noop));
    let mut cards = ui.columns(2, draw);
    let bottom = cards[0].bottom().max(cards[1].bottom());
    for (card, background) in cards.iter_mut().zip(backgrounds) {
        card.max.y = bottom;
        ui.painter()
            .set(background, egui::Shape::rect_filled(*card, 8., PANEL));
    }
}

fn caption(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).size(12.).color(MUTED));
}
fn label(ui: &mut Ui, text: &str, width: f32) -> egui::Response {
    ui.allocate_ui_with_layout(
        egui::vec2(width, 22.),
        egui::Layout::left_to_right(egui::Align::Center),
        |cell| {
            cell.set_width(width);
            cell.add(
                egui::Label::new(text)
                    .truncate()
                    .show_tooltip_when_elided(false),
            )
            .on_hover_text(text)
        },
    )
    .inner
}
fn toggle(ui: &mut Ui, value: &mut bool, name: &str) -> bool {
    let (row, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
        egui::Sense::click(),
    );
    if response.clicked() {
        *value = !*value;
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *value, name)
    });

    let track = egui::Rect::from_min_size(
        egui::pos2(row.left() + 3., row.center().y - 11.),
        egui::vec2(40., 22.),
    );
    let style = ui.style().interact(&response);
    let painter = ui.painter();
    painter.rect_filled(track, 11., style.bg_fill);
    let progress = ui.ctx().animate_bool_with_time_and_easing(
        response.id,
        *value,
        0.16,
        egui::emath::easing::cubic_in_out,
    );
    let knob_x = egui::lerp(track.left() + 11. ..=track.right() - 11., progress);
    painter.circle(
        egui::pos2(knob_x, track.center().y),
        8.,
        PANEL,
        Stroke::new(1.5_f32, if *value { GOLD } else { MUTED }),
    );
    if response.has_focus() {
        painter.rect_stroke(
            track.expand(2.),
            13.,
            Stroke::new(1.0_f32, TEXT),
            egui::StrokeKind::Outside,
        );
    }
    painter.text(
        egui::pos2(track.right() + ui.spacing().item_spacing.x, row.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        egui::TextStyle::Button.resolve(ui.style()),
        style.text_color(),
    );
    response.clicked()
}

fn page_title(ui: &mut Ui, title: &str, description: &str) {
    ui.label(RichText::new(title).size(27.).strong());
    caption(ui, description);
    ui.add_space(6.);
}

impl eframe::App for Window {
    fn ui(&mut self, root: &mut Ui, _: &mut eframe::Frame) {
        self.poll();
        let live = crate::windows::active_currency(self.saved_league.as_deref());
        let waiting = matches!(&live, Some(Ok(None)))
            || matches!(&live, Some(Ok(Some(rates))) if rates.book.is_none());
        root.ctx().request_repaint_after(Duration::from_millis(500));
        egui::Panel::top("masthead")
            .frame(egui::Frame::new().fill(PANEL).inner_margin(egui::Margin {
                left: GUTTER,
                right: GUTTER,
                top: 14,
                bottom: 0,
            }))
            .show_inside(root, |ui| {
                ui.vertical_centered(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.;
                    ui.image((self.logo.id(), egui::Vec2::splat(112.)));
                    ui.add(
                        egui::Image::from_texture(&self.app_name)
                            .max_width(216.)
                            .alt_text("Price Oxide"),
                    );
                    caption(ui, concat!("v", env!("CARGO_PKG_VERSION")));
                });
                ui.add_space(4.);
                ui.horizontal(|ui| {
                    let tabs = [
                        (Tab::Settings, "Settings"),
                        (Tab::Rumours, "Rumours"),
                        (Tab::Runes, "Runes"),
                        (Tab::Info, "Info"),
                        (Tab::Logs, "Logs"),
                    ];
                    let count = tabs.len() as f32;
                    let tab_width =
                        (ui.available_width() - ui.spacing().item_spacing.x * (count - 1.)) / count;
                    let corners = egui::CornerRadius {
                        sw: 0,
                        se: 0,
                        ..ui.visuals().widgets.inactive.corner_radius
                    };
                    let inactive_text = TEXT.lerp_to_gamma(GOLD, 0.2);
                    for (tab, text) in tabs {
                        let selected = self.tab == tab;
                        let label =
                            RichText::new(text).color(if selected { GOLD } else { inactive_text });
                        let response = ui.add_sized(
                            [tab_width, 32.],
                            egui::Button::selectable(selected, label)
                                .frame_when_inactive(true)
                                .corner_radius(corners),
                        );
                        if selected {
                            ui.painter().hline(
                                response.rect.x_range(),
                                response.rect.bottom() - 1.,
                                Stroke::new(2.0_f32, GOLD),
                            );
                        }
                        if response.clicked() && !selected {
                            self.tab = tab;
                            log::debug!("Opened {text} tab.");
                            match tab {
                                Tab::Rumours
                                    if self.rumours.is_none()
                                        && self.rumour_job.is_none()
                                        && self.rumour_error.is_none() =>
                                {
                                    self.refresh_rumours(ui.ctx())
                                }
                                Tab::Runes if self.runes.is_none() && self.rune_job.is_none() => {
                                    self.refresh_runes(ui.ctx())
                                }
                                Tab::Logs => self.next_log_read = Instant::now(),
                                _ => {}
                            }
                        }
                    }
                });
            });
        egui::Panel::bottom("settings_status")
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(GUTTER, 10)),
            )
            .show_inside(root, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let updates = &mut self.updates;
                    updates.poll();
                    let install = updates.can_install();
                    let action = if install {
                        "Update now"
                    } else {
                        "Check for updates"
                    };
                    if ui
                        .add_enabled(
                            !updates.checking() && !updates.busy(),
                            egui::Button::new(action),
                        )
                        .clicked()
                    {
                        if install {
                            updates.install();
                        } else {
                            updates.request_check();
                        }
                    }
                    if updates.busy() {
                        caption(ui, "Preparing update…");
                        ui.add(egui::Spinner::new().size(15.).color(GOLD));
                    } else if let Some(status) = updates.status() {
                        caption(ui, status);
                    } else if let Some(tag) = updates.tag() {
                        caption(ui, &format!("Version {tag} available"));
                    }
                    if waiting {
                        caption(ui, "Waiting for overlay rates…");
                        ui.add(egui::Spinner::new().size(15.).color(GOLD));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        if self.tab == Tab::Logs {
                            caption(ui, "Local history · Up to 256 KiB · Updates automatically");
                        } else if let Some(error) = &self.load_error {
                            ui.colored_label(ERROR, error);
                        } else if let Some((message, error)) = &self.notice {
                            ui.colored_label(if *error { ERROR } else { TEXT }, message);
                        } else {
                            caption(ui, "Changes save automatically.");
                        }
                    });
                });
            });
        let changed = egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BACK)
                    .inner_margin(egui::Margin::symmetric(GUTTER, 16)),
            )
            .show_inside(root, |ui| {
                if self.tab == Tab::Runes {
                    self.runes(ui);
                    false
                } else if self.tab == Tab::Logs {
                    self.logs(ui);
                    false
                } else {
                    let height = ui.available_height();
                    egui::ScrollArea::vertical()
                        .id_salt(self.tab as u8)
                        .auto_shrink([false, false])
                        .show(ui, |ui| match self.tab {
                            Tab::Settings => self.settings(ui, height, live.as_ref()),
                            Tab::Rumours => self.rumours(ui, height),
                            Tab::Info => {
                                Self::info(ui);
                                false
                            }
                            Tab::Runes | Tab::Logs => unreachable!(),
                        })
                        .inner
                }
            })
            .inner;
        if changed && self.load_error.is_none() {
            self.save();
            root.ctx().request_repaint();
        }
    }
}

impl Window {
    fn logs(&mut self, ui: &mut Ui) {
        if self.log_job.is_none() && Instant::now() >= self.next_log_read {
            self.next_log_read = Instant::now() + Duration::from_secs(1);
            let path = self.settings_file.with_file_name(logging::FILE_NAME);
            self.log_job = Some(background(ui.ctx(), move |_| Ok(logging::recent(&path)?)));
        }
        page_title(
            ui,
            "Logs",
            "Recent app activity · Newest first · Local time unless marked Z (UTC)",
        );
        if logging::write_failed() {
            ui.colored_label(
                ERROR,
                "Some activity from this Settings window could not be saved.",
            );
        }
        let dropped = logging::dropped_events();
        if dropped > 0 {
            ui.colored_label(
                GOLD,
                format!("The Settings log queue was full. Lost entries: {dropped}."),
            );
        }
        match &self.logs {
            None => caption(ui, "Loading activity…"),
            Some(Err(error)) => {
                ui.colored_label(ERROR, format!("Cannot read activity: {error}"));
                caption(ui, "The app will try again automatically.");
            }
            Some(Ok(lines)) if lines.is_empty() => caption(ui, "No activity recorded yet."),
            Some(Ok(lines)) => {
                let row_height = ui.text_style_height(&egui::TextStyle::Monospace);
                egui::ScrollArea::vertical()
                    .id_salt("activity_rows")
                    .auto_shrink([false, false])
                    .show_rows(ui, row_height, lines.len(), |ui, rows| {
                        for line in &lines[rows] {
                            ui.add(egui::Label::new(RichText::new(line).monospace()).truncate())
                                .on_hover_text(line);
                        }
                    });
            }
        }
    }

    fn poll(&mut self) {
        if let Some(result) = take_result(&mut self.log_job) {
            self.logs = Some(result);
        }
        if let Some(result) = take_result(&mut self.league_job) {
            if result.is_err() {
                log::warn!("Cannot load the Settings league list.");
            }
            self.leagues = Some(result);
        }
        if let Some(result) = take_result(&mut self.currency_job) {
            if result.is_err() {
                log::warn!("Cannot load currency rates for Settings.");
            }
            self.currency = Some(result);
        }
        if let Some(result) = take_result(&mut self.rumour_job) {
            match result {
                Ok(rows) => {
                    self.rumours = Some(rows);
                    self.rumour_error = None;
                }
                Err(error) => {
                    log::warn!("Cannot load Island Rumour ratings in Settings.");
                    self.rumour_error = Some(error.to_string());
                }
            }
        }
        if let Some(result) = take_result(&mut self.rune_job) {
            match &result {
                Ok(rows) => log::info!("Loaded {} rune reference rows.", rows.len()),
                Err(_) => log::warn!("Cannot load the rune reference."),
            }
            self.runes = Some(result);
        }
    }

    fn save(&mut self) {
        let result = settings::save(&self.settings_file, &self.settings, self.loaded.as_deref());
        match result {
            Ok(text) => {
                self.loaded = Some(text);
                self.saved_league.clone_from(&self.settings.league);
                self.notice = Some(match crate::windows::request_settings_reload() {
                    Ok(true) => ("Saved. Overlay reload requested.".into(), false),
                    Ok(false) => (
                        "Saved. Changes apply the next time the overlay starts.".into(),
                        false,
                    ),
                    Err(error) => {
                        log::warn!("Settings saved, but the overlay could not be notified.");
                        (
                            format!("Saved, but cannot notify the overlay: {error}"),
                            true,
                        )
                    }
                });
            }
            Err(error) => {
                log::warn!("Settings changes were not saved. Check the Settings status message.");
                self.notice = Some((format!("Changes not saved: {error}"), true));
            }
        }
    }

    fn settings(
        &mut self,
        ui: &mut Ui,
        height: f32,
        live: Option<&Result<Option<OverlayRates>>>,
    ) -> bool {
        let bottom = ui.next_widget_position().y + height;
        page_title(
            ui,
            "Overlay settings",
            "Choose what the overlay shows in Path of Exile 2.",
        );
        let mut changed = self.price_settings(ui, live);
        let spare = (bottom - ui.next_widget_position().y - 184.).max(0.);
        let s = &mut self.settings;
        section_row(ui, |cols| {
            let scanning = section(&mut cols[0], "Scanning", |ui| {
                ui.spacing_mut().item_spacing.y += spare / 5.;
                ui.add_space(spare / 5.);
                changed |= toggle(ui, &mut s.auto_scan, "Scan automatically");
                ui.separator();
                ui.columns(2, |cols| {
                    changed |= toggle(&mut cols[0], &mut s.expedition, "Expedition rewards");
                    changed |= toggle(&mut cols[0], &mut s.rumours, "Island Rumours");
                    changed |= toggle(&mut cols[1], &mut s.stash, "Stash and inventory");
                    changed |= toggle(&mut cols[1], &mut s.ritual, "Ritual Favours");
                });
            });
            let hotkeys = section(&mut cols[1], "Hotkeys", |ui| {
                ui.spacing_mut().item_spacing.y += spare / 5.;
                ui.add_space(spare / 5.);
                overlay_hotkeys(ui);
            });
            [scanning, hotkeys]
        });
        caption(
            ui,
            "Closing this window leaves the overlay in the notification area.",
        );
        changed
    }

    fn price_settings(&mut self, ui: &mut Ui, live: Option<&Result<Option<OverlayRates>>>) -> bool {
        let s = &mut self.settings;
        let before = (
            s.league.clone(),
            s.price_unit.clone(),
            s.price_floor,
            s.trade_online,
        );
        let override_league = live
            .and_then(|result| result.as_ref().ok())
            .and_then(Option::as_ref)
            .and_then(|rates| rates.league_override.as_deref());
        let mut retry_currency = false;
        let mut use_overlay = false;
        section(ui, "Prices", |ui| {
            ui.columns(2, |cols| {
                let left = &mut cols[0];
                egui::Grid::new("price_settings")
                    .spacing([10., 6.])
                    .show(left, |ui| {
                        let league_label = label(ui, "League", 130.);
                        egui::ComboBox::from_id_salt("league")
                            .width(210.)
                            .truncate()
                            .selected_text(s.league.as_deref().unwrap_or("Auto"))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut s.league, None, "Auto");
                                if let Some(Ok(leagues)) = &self.leagues {
                                    for league in leagues {
                                        if ui
                                            .selectable_label(
                                                s.league.as_ref() == Some(league),
                                                league,
                                            )
                                            .clicked()
                                        {
                                            s.league = Some(league.clone());
                                        }
                                    }
                                }
                            })
                            .response
                            .labelled_by(league_label.id);
                        ui.end_row();

                        let active = live.filter(|_| self.saved_league == s.league);
                        use_overlay = active.is_some();
                        let preview = self
                            .currency
                            .as_ref()
                            .filter(|_| self.currency_league == s.league);
                        let (book, error) = match active {
                            Some(Ok(rates)) => {
                                (rates.as_ref().and_then(|rates| rates.book.as_ref()), None)
                            }
                            Some(Err(error)) => (None, Some(error)),
                            None => (
                                preview.and_then(|result| result.as_ref().ok()),
                                preview.and_then(|result| result.as_ref().err()),
                            ),
                        };
                        let unit_label = label(ui, "Prices in", 130.);
                        let ctx = ui.ctx().clone();
                        let popup_margin = egui::Frame::popup(ui.style()).total_margin().sum().y;
                        let popup_height = (900. + popup_margin).min(ctx.content_rect().height());
                        let style = ctx.global_style();
                        let mut popup_style = (*style).clone();
                        // egui caches the popup size. Use a new ID when its height budget or row count changes.
                        popup_style.spacing.default_area_size.y = popup_height;
                        ctx.set_global_style(popup_style);
                        let rate_rows = book.map_or(0, |book| book.units().count());
                        let popup_salt = ("unit", popup_height as u32, rate_rows);
                        let response = egui::ComboBox::from_id_salt(popup_salt)
                            .width(210.)
                            .height(popup_height - popup_margin)
                            .truncate()
                            .selected_text(unit_name(&s.price_unit))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut s.price_unit, "div".into(), "Divine Orb");
                                if let Some(book) = book {
                                    for unit in book.units() {
                                        if ui
                                            .selectable_label(s.price_unit == unit, unit_name(unit))
                                            .clicked()
                                        {
                                            s.price_unit = unit.into();
                                        }
                                    }
                                }
                            })
                            .response
                            .labelled_by(unit_label.id);
                        ctx.set_global_style(style);
                        let popup = egui::Popup::default_response_id(&response);
                        let popup_key = ui.make_persistent_id("unit-popup");
                        let previous = ui.data_mut(|data| {
                            let previous = data.get_temp::<egui::Id>(popup_key);
                            data.insert_temp(popup_key, popup);
                            previous
                        });
                        if let Some(previous) = previous
                            && previous != popup
                            && egui::Popup::is_id_open(&ctx, previous)
                        {
                            egui::Popup::open_id(&ctx, popup);
                            ctx.request_repaint();
                        }
                        ui.end_row();

                        let rate = if s.price_unit == "div" {
                            Some(1.)
                        } else {
                            book.and_then(|book| book.divine_per_unit(&s.price_unit))
                        };
                        let floor_label = label(ui, "Hide prices below", 130.);
                        if let Some(rate) = rate {
                            let mut floor = s.price_floor.unwrap_or(s.floor_divine / rate);
                            if !floor.is_finite() {
                                floor = f64::MAX;
                            }
                            ui.horizontal(|ui| {
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut floor)
                                            .speed(0.01)
                                            .custom_formatter(|value, _| value.to_string())
                                            .range(0.0..=f64::MAX),
                                    )
                                    .labelled_by(floor_label.id)
                                    .changed()
                                    && floor.is_finite()
                                {
                                    s.price_floor = Some(floor);
                                }
                                ui.add(egui::Label::new(unit_name(&s.price_unit)).truncate());
                            });
                            if let Some(divine) =
                                s.price_floor.map(|floor| floor * rate).filter(|value| {
                                    value.is_finite() && (override_league.is_none() || use_overlay)
                                })
                            {
                                s.floor_divine = divine;
                            }
                        } else if let Some(book) = book {
                            ui.label(book.label(s.floor_divine, "div"))
                                .labelled_by(floor_label.id);
                        } else {
                            ui.label("Rate not verified").labelled_by(floor_label.id);
                        }
                        ui.end_row();

                        if !(use_overlay && book.is_none() && error.is_none())
                            && (use_overlay
                                || self.saved_league != s.league
                                || book.is_none()
                                || rate.is_none())
                        {
                            ui.label("");
                            match (book, error) {
                                (_, Some(error)) if use_overlay => {
                                    ui.label("Cannot read overlay rates")
                                        .on_hover_text(error.to_string());
                                }
                                (_, Some(error)) => {
                                    retry_currency = ui
                                        .button("Retry currency rates")
                                        .on_hover_text(error.to_string())
                                        .clicked();
                                }
                                (None, None) => caption(ui, "Loading currency rates…"),
                                (Some(_), None) if rate.is_none() => {
                                    caption(ui, "No rate. Prices and cutoff use Divine Orbs.");
                                }
                                (Some(book), None) if use_overlay => {
                                    caption(ui, format!("Overlay rates: {}", book.league))
                                }
                                (Some(book), None) => {
                                    caption(ui, format!("Preview rates: {}", book.league))
                                }
                            }
                            ui.end_row();
                        }
                    });
                if let Some(Err(error)) = &self.leagues {
                    if left
                        .horizontal(|ui| ui.button("Retry league list"))
                        .inner
                        .on_hover_text(error.to_string())
                        .clicked()
                    {
                        self.leagues = None;
                        self.league_job =
                            Some(background(left.ctx(), |_| market::league_choices()));
                    }
                } else if self.leagues.is_none() {
                    caption(left, "Loading leagues…");
                }
                if let Some(league) = override_league {
                    caption(
                        &mut cols[1],
                        format!("Running overlay uses --league: {league}"),
                    );
                    caption(
                        &mut cols[1],
                        "Saved league changes apply after restart without --league.",
                    );
                    cols[1].add_space(6.);
                }
                toggle(
                    &mut cols[1],
                    &mut s.trade_online,
                    "Online premium stash listings",
                );
                caption(
                    &mut cols[1],
                    "Tooltip estimates always include Instant Buyout offers.",
                );
            });
        });
        if !use_overlay
            && self.currency_job.is_none()
            && (self.currency.is_none() || self.currency_league != s.league || retry_currency)
        {
            self.currency_league.clone_from(&s.league);
            self.currency = None;
            let league = self.currency_league.clone();
            self.currency_job = Some(background(ui.ctx(), move |_| {
                Prices::load_currency(league.as_deref())
            }));
        }
        before
            != (
                s.league.clone(),
                s.price_unit.clone(),
                s.price_floor,
                s.trade_online,
            )
    }

    fn info(ui: &mut Ui) {
        page_title(ui, "Info", "Check game support and how to use the overlay.");
        section_row(ui, |cols| {
            let support = section(&mut cols[0], "Game support", |ui| {
                ui.label("Path of Exile 2: Supported");
                ui.label("Path of Exile 1: Not supported");
                ui.label("Use windowed or borderless mode.");
                caption(
                    ui,
                    "Expedition, Island Rumours, and tooltip pricing require Windows English (United States) text recognition.",
                );
            });
            let hotkeys = section(&mut cols[1], "Overlay hotkeys", |ui| {
                overlay_hotkeys(ui);
                caption(ui, "Use hotkeys while the game has focus.");
            });
            [support, hotkeys]
        });
        section_row(ui, |cols| {
            let scanning = section(&mut cols[0], "Show prices in the game", |ui| {
                ui.label(
                    "1. Open your inventory, a special stash tab, Ritual Favours, or an Expedition reward list.",
                );
                ui.label("2. Press Alt+F. For Ritual, move the pointer out of the grid.");
                ui.label("3. Press Alt+F again to hide prices.");
                caption(
                    ui,
                    "Turn on Scan automatically in Settings to skip the hotkey.",
                );
            });
            let prices = section(&mut cols[1], "Read the price labels", |ui| {
                ui.label("<  Below the price cutoff.");
                ui.label("?  Recognized item with no price.");
                caption(ui, "Green marks the highest visible Ritual price.");
                caption(
                    ui,
                    "Runeshape badges show the total row value. Gold marks the highest value. Named gem rewards without a market value show No price. Rows below the cutoff have no badge.",
                );
            });
            [scanning, prices]
        });
    }

    fn refresh_rumours(&mut self, ctx: &egui::Context) {
        self.rumour_error = None;
        self.rumour_job = Some(background(ctx, |_| Ratings::community()));
    }

    fn refresh_runes(&mut self, ctx: &egui::Context) {
        log::debug!("Loading the rune reference.");
        self.runes = None;
        self.rune_job = Some(background(ctx, load_runes));
    }

    fn rumours(&mut self, ui: &mut Ui, height: f32) -> bool {
        let bottom = ui.next_widget_position().y + height;
        let before = self.settings.rumour_ratings.clone();
        page_title(
            ui,
            "Island Rumours",
            "Compare community tiers and set your own ratings.",
        );
        section(ui, "Personal rating", |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.custom_name)
                        .hint_text("Rumour name")
                        .desired_width(230.),
                );
                tier_control(ui, "new_rating", &mut self.custom_tier, false);
                if ui
                    .add_enabled(
                        self.custom_name.chars().any(char::is_alphanumeric),
                        egui::Button::new("Add custom rating"),
                    )
                    .clicked()
                {
                    self.settings
                        .rumour_ratings
                        .insert(self.custom_name.trim().into(), self.custom_tier.clone());
                    self.custom_name.clear();
                }
            });
            caption(
                ui,
                "Personal ratings override the community tier and stay on this computer.",
            );
        });
        section(ui, "Community ratings", |ui| {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        self.rumour_job.is_none(),
                        egui::Button::new("Refresh ratings"),
                    )
                    .clicked()
                {
                    self.refresh_rumours(ui.ctx());
                }
                ui.hyperlink_to(
                    "Gnejs PoE Tools",
                    "https://poe.gnejs.app/poe2/expedition/rumours",
                );
                if self.rumour_job.is_some() {
                    caption(ui, "Loading ratings…");
                }
            });
            if let Some(error) = &self.rumour_error {
                ui.colored_label(ERROR, format!("Cannot load community ratings: {error}"));
            }
            let rows = self
                .rumours
                .as_ref()
                .map(|r| r.0.as_slice())
                .unwrap_or_default();
            if rows.is_empty() && self.settings.rumour_ratings.is_empty() {
                if self.rumour_job.is_none() && self.rumour_error.is_none() {
                    caption(
                        ui,
                        "No community ratings are available. You can still add a personal rating.",
                    );
                }
                return;
            }
            let mods_width = (ui.available_width() - 485.).max(115.);
            egui::ScrollArea::vertical()
                .max_height((bottom - ui.next_widget_position().y - 14.).max(120.))
                .id_salt("rumour_rows")
                .show(ui, |ui| {
                    egui::Grid::new("rumour_table")
                        .with_row_color(|row, _| match row {
                            0 => None,
                            n if n % 2 == 1 => Some(INPUT),
                            _ => Some(BACK),
                        })
                        .spacing([10., 6.])
                        .show(ui, |ui| {
                            for (name, w) in [
                                ("Rumour", 128.),
                                ("Island", 124.),
                                ("Modifiers", mods_width),
                                ("Tier", 36.),
                                ("Your rating", 126.),
                            ] {
                                label(ui, name, w);
                            }
                            ui.end_row();
                            for row in rows {
                                label(ui, &row.name, 128.);
                                label(ui, &row.island, 124.);
                                label(ui, &row.mods, mods_width);
                                label(ui, &row.tier, 36.);
                                let mut tier = self
                                    .settings
                                    .rumour_ratings
                                    .get(&row.name)
                                    .cloned()
                                    .unwrap_or_default();
                                let previous = tier.clone();
                                tier_control(ui, &row.name, &mut tier, true);
                                if previous != tier {
                                    if tier.is_empty() {
                                        self.settings.rumour_ratings.remove(&row.name);
                                    } else {
                                        self.settings.rumour_ratings.insert(row.name.clone(), tier);
                                    }
                                }
                                ui.end_row();
                            }
                            let mut remove = None;
                            for (name, tier) in &mut self.settings.rumour_ratings {
                                if rows.iter().any(|row| row.name == *name) {
                                    continue;
                                }
                                label(ui, name, 128.);
                                label(ui, "Personal", 124.);
                                label(ui, "", mods_width);
                                label(ui, "", 36.);
                                ui.horizontal(|ui| {
                                    tier_control(ui, name, tier, false);
                                    if ui.small_button("Remove").clicked() {
                                        remove = Some(name.clone());
                                    }
                                });
                                ui.end_row();
                            }
                            if let Some(name) = remove {
                                self.settings.rumour_ratings.remove(&name);
                            }
                        });
                });
        });
        before != self.settings.rumour_ratings
    }

    fn runes(&mut self, ui: &mut Ui) {
        page_title(
            ui,
            "Expedition runes",
            "Reference for remnant effects and classes.",
        );
        let rows = match &self.runes {
            Some(Ok(rows)) if !rows.is_empty() => rows,
            state => {
                section(ui, "Rune reference", |ui| match state {
                    None => caption(ui, "Loading runes…"),
                    Some(Ok(_)) => caption(ui, "The rune reference has no entries."),
                    Some(Err(error)) => {
                        ui.colored_label(ERROR, format!("Cannot load runes: {error}"));
                    }
                });
                if matches!(state, Some(Err(_))) && ui.button("Retry").clicked() {
                    self.refresh_runes(ui.ctx());
                }
                return;
            }
        };
        section(ui, "Rune reference", |ui| {
            let effects = (ui.available_width() - 300.).max(150.);
            ui.horizontal(|ui| {
                ui.allocate_space(egui::vec2(26., 22.));
                label(ui, "Rune", 155.);
                label(ui, "Effect", effects);
                label(ui, "Class", 62.);
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("rune_rows")
                .auto_shrink([false, false])
                .show_rows(ui, RUNE_ROW_HEIGHT, rows.len(), |ui, range| {
                    for i in range {
                        let rune = &rows[i];
                        let color = match rune.class {
                            "Loot" => Color32::from_rgb(31, 56, 43),
                            "Weaker" => Color32::from_rgb(29, 48, 64),
                            "Neutral" => Color32::from_rgb(47, 48, 53),
                            _ => Color32::from_rgb(64, 35, 39),
                        };
                        ui.painter().rect_filled(
                            egui::Rect::from_min_size(
                                ui.next_widget_position(),
                                egui::vec2(ui.available_width(), RUNE_ROW_HEIGHT),
                            ),
                            5.,
                            color,
                        );
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), RUNE_ROW_HEIGHT),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                if let Some(icon) = &rune.icon {
                                    ui.add(
                                        egui::Image::new((icon.id(), egui::vec2(26., 26.)))
                                            .bg_fill(RUNE_TILE)
                                            .corner_radius(4.),
                                    );
                                } else {
                                    ui.allocate_space(egui::vec2(26., 26.));
                                }
                                label(ui, &rune.name, 155.);
                                label(ui, &rune.effect, effects);
                                label(ui, rune.class, 62.);
                            },
                        );
                    }
                });
        });
    }
}

fn overlay_hotkeys(ui: &mut Ui) {
    egui::Grid::new("hotkeys")
        .spacing([10., ui.spacing().item_spacing.y.max(9.)])
        .show(ui, |ui| {
            for (action, key) in [
                ("Toggle price scanning", "Alt+F"),
                ("Price a hovered item", "Ctrl+Shift+F10"),
            ] {
                label(ui, action, 145.);
                ui.label(RichText::new(key).monospace().color(MUTED));
                ui.end_row();
            }
        });
}

fn tier_control(ui: &mut Ui, id: &str, tier: &mut String, default: bool) {
    egui::ComboBox::from_id_salt(id)
        .width(70.)
        .selected_text(if tier.is_empty() {
            "Use tier"
        } else {
            tier.as_str()
        })
        .show_ui(ui, |ui| {
            if default {
                ui.selectable_value(tier, String::new(), "Use tier");
            }
            for value in TIERS {
                ui.selectable_value(tier, value.to_owned(), value);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rune_reference_reads_the_bundled_book_and_icons() {
        let ctx = egui::Context::default();
        let rows = load_runes(&ctx).unwrap();
        assert!(rows.iter().all(|row| row.icon.is_some()));
        assert!(
            rows.iter()
                .any(|row| row.class == "Loot" && !row.effect.is_empty())
        );
    }
}
