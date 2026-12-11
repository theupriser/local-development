//! Desktop window: choose the install directory, edit domains.json, check / issue the certificate.
//! Inter, the icon's indigo and teal and white cards on a light grey page.
use crate::{ContainerInfo, Opts, apply, is_installed, prereq, uninstall, certs, config, net, parse_args_for_dir, read_domains_lenient, save_domains, sys};
use anyhow::Result;
use eframe::egui::{self, Color32, RichText};
use std::{
    path::PathBuf,
    sync::{atomic::Ordering, mpsc::{Receiver, channel}},
};

// the colours of the app icon: indigo to teal
const ACCENT: Color32 = Color32::from_rgb(0x4f, 0x46, 0xe5);
const TEAL: Color32 = Color32::from_rgb(0x0d, 0x94, 0x88);
const GREEN: Color32 = Color32::from_rgb(0x17, 0xc6, 0x53);
const AMBER: Color32 = Color32::from_rgb(0xe0, 0x8a, 0x00);
const RED: Color32 = Color32::from_rgb(0xf5, 0x2c, 0x2d);

static DARK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn is_dark() -> bool {
    DARK.load(std::sync::atomic::Ordering::Relaxed)
}

/// Light / dark variant of a themed colour.
fn pick(light: (u8, u8, u8), dark: (u8, u8, u8)) -> Color32 {
    let (r, g, b) = if is_dark() { dark } else { light };
    Color32::from_rgb(r, g, b)
}

fn topbar() -> Color32 { pick((0x4f, 0x46, 0xe5), (0x13, 0x1c, 0x28)) }
/// Active tab pill: white on the light theme bar, the page colour on the dark bar.
fn tab_fill() -> Color32 { pick((0xff, 0xff, 0xff), (0x0f, 0x17, 0x22)) }
fn pill_fill() -> Color32 { pick((0xff, 0xff, 0xff), (0x24, 0x30, 0x42)) }
fn ink() -> Color32 { pick((0x0d, 0x21, 0x36), (0xe6, 0xea, 0xf0)) }
fn muted() -> Color32 { pick((0x62, 0x73, 0x8d), (0x9a, 0xa7, 0xba)) }
fn line() -> Color32 { pick((0xe2, 0xe6, 0xec), (0x2e, 0x3a, 0x4b)) }
fn bg() -> Color32 { pick((0xf1, 0xf3, 0xf7), (0x0f, 0x17, 0x22)) }
fn surface() -> Color32 { pick((0xff, 0xff, 0xff), (0x18, 0x22, 0x31)) }
fn inset() -> Color32 { pick((0xf8, 0xf9, 0xfc), (0x13, 0x1c, 0x28)) }
fn inset_line() -> Color32 { pick((0xe8, 0xec, 0xf2), (0x2a, 0x35, 0x45)) }
fn accent50() -> Color32 { pick((0xee, 0xf0, 0xff), (0x26, 0x25, 0x52)) }
fn info_bg() -> Color32 { pick((0xee, 0xf0, 0xff), (0x26, 0x25, 0x52)) }
fn green_bg() -> Color32 { pick((0xdf, 0xff, 0xea), (0x12, 0x3a, 0x25)) }
fn amber_bg() -> Color32 { pick((0xff, 0xf3, 0xd9), (0x40, 0x30, 0x10)) }
fn red_bg() -> Color32 { pick((0xfe, 0xea, 0xea), (0x44, 0x1c, 0x1e)) }
fn red_ink() -> Color32 { pick((0xa3, 0x1d, 0x1d), (0xff, 0xb4, 0xb4)) }
fn green_ink() -> Color32 { pick((0x0b, 0x6e, 0x30), (0x8a, 0xf0, 0xb0)) }

/// Inter (OFL, see assets/fonts). The bundled file is the variable font, which egui can
/// only draw at regular weight, so headings are faux-bolded in `bold()`.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("inter".into(), std::sync::Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/Inter.ttf"))));
    // egui's built-in fonts stay behind it as fallback for symbols
    fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "inter".into());
    ctx.set_fonts(fonts);
}

/// Width reserved at the right of every input row so all inputs end at the same x.
const BTN_ZONE: f32 = 130.0;

/// The folder itself when it exists, else its closest existing parent (a file dialog crashes on a missing start folder).
fn nearest_existing(p: &std::path::Path) -> PathBuf {
    let mut cur = p;
    loop {
        if cur.is_dir() {
            return cur.to_path_buf();
        }
        match cur.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => cur = parent,
            _ => return std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/")),
        }
    }
}

fn edit_width(ui: &egui::Ui) -> f32 {
    (ui.available_width() - BTN_ZONE - ui.spacing().item_spacing.x).max(160.0)
}

fn apply_theme(ctx: &egui::Context, dark: bool) {
    DARK.store(dark, std::sync::atomic::Ordering::Relaxed);
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = bg();
    v.window_fill = surface();
    v.override_text_color = Some(ink());
    v.selection.bg_fill = ACCENT.gamma_multiply(0.25);
    v.selection.stroke = egui::Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT;
    let r = egui::CornerRadius::same(8);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
        w.corner_radius = r;
    }
    v.widgets.inactive.bg_fill = surface();
    v.widgets.inactive.weak_bg_fill = surface();
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, line());
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, ACCENT);
    v.widgets.hovered.weak_bg_fill = accent50();
    v.widgets.active.weak_bg_fill = accent50();
    v.extreme_bg_color = surface(); // text edit background
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(10.0, 10.0);
        s.spacing.button_padding = egui::vec2(16.0, 8.0);
        s.spacing.interact_size.y = 34.0;
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.5));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.5));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.5));
    });
}

/// Heading text with a faux bold (drawn twice, 0.7px apart).
fn bold(ui: &mut egui::Ui, text: &str, size: f32, color: Color32) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(size), color);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + egui::vec2(0.7, 0.0), egui::Sense::hover());
    ui.painter().galley(rect.min, galley.clone(), color);
    ui.painter().galley(rect.min + egui::vec2(0.7, 0.0), galley, color);
    resp
}

/// White card with a soft shadow. `fill` stretches it to the bottom of the available space.
fn card<R>(ui: &mut egui::Ui, fill: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(surface())
        .corner_radius(10)
        .inner_margin(20)
        .shadow(egui::Shadow { offset: [0, 1], blur: 8, spread: 0, color: Color32::from_black_alpha(16) })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if fill {
                ui.set_min_height(ui.available_height());
            }
            add(ui)
        })
        .inner
}

fn primary(text: &str) -> egui::Button<'static> {
    if is_dark() {
        // dark: a deep accent button with an accent outline instead of a bright slab
        egui::Button::new(RichText::new(text).color(Color32::from_rgb(0xe0, 0xe7, 0xff))).fill(pick((0, 0, 0), (0x31, 0x2e, 0x81))).stroke(egui::Stroke::new(1.0, ACCENT))
    } else {
        egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(ACCENT).stroke(egui::Stroke::NONE)
    }
}

/// Pill like the "Succeeded" status in a table.
fn badge(ui: &mut egui::Ui, color: Color32, bg: Color32, text: &str) {
    egui::Frame::new().fill(bg).stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.5))).corner_radius(6).inner_margin(egui::Margin::symmetric(10, 3)).show(ui, |ui| {
        ui.label(RichText::new(text).color(color).size(12.5));
    });
}

/// Like `badge`, but one widget of a known size, so a row of many wraps between them and never inside one.
fn chip(ui: &mut egui::Ui, color: Color32, bg: Color32, text: &str) {
    let b = egui::Button::new(RichText::new(text).color(color).size(12.5)).fill(bg).stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.5))).wrap_mode(egui::TextWrapMode::Extend).sense(egui::Sense::hover());
    ui.add(b);
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Domains,
    Certificate,
    Prerequisites,
}

/// Result of the slow environment checks, computed off the UI thread.
struct Snapshot {
    dir: PathBuf,
    installed: bool,
    prereqs: Vec<prereq::Item>,
    cert: certs::CertStatus,
    /// docker networks / volumes the installer sets up: (kind, name, exists)
    resources: Vec<(&'static str, &'static str, bool)>,
    containers: Vec<ContainerInfo>,
}

#[derive(PartialEq, Clone, Copy)]
enum Level3 {
    Good,
    Wait,
    Bad,
}

/// How a container is doing, for the badge: running + healthy is good, starting is a wait, the rest is bad.
fn container_state(c: &ContainerInfo) -> (Level3, &'static str) {
    match (c.state.as_str(), c.health.as_str()) {
        ("running", "healthy") => (Level3::Good, "Healthy"),
        ("running", "unhealthy") => (Level3::Bad, "Unhealthy"),
        ("running", "starting") => (Level3::Wait, "Starting"),
        ("running", _) => (Level3::Good, "Running"),
        ("restarting", _) | ("created", _) => (Level3::Wait, "Starting"),
        ("paused", _) => (Level3::Bad, "Paused"),
        _ => (Level3::Bad, "Stopped"),
    }
}

/// Did the user dismiss the system's administrator prompt? (pkexec exits 126, osascript says -128, UAC says cancelled)
fn admin_prompt_cancelled(e: &str) -> bool {
    e.contains("administrator command` failed with exit status: 126") || e.contains("User canceled") || e.contains("(-128)") || e.to_lowercase().contains("canceled by the user") || e.to_lowercase().contains("cancelled by the user")
}

/// Prefix of the divider line that starts every run in the log.
const RUN_MARK: &str = "┄┄┄ ";

/// A grid cell whose content starts at the top, with the small offset that lines its first text line up with the
/// centre of the status badge in the first column (so every column of a row reads on the same line).
fn top_cell<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.vertical(|ui| {
        ui.add_space(8.0);
        add(ui)
    })
    .inner
}

/// One editable domain row. `glow` (0..1) paints the green "just added" glow behind it; `scroll` brings it to the middle once.
fn domain_row(ui: &mut egui::Ui, d: &mut String, i: usize, busy: bool, remove: &mut Option<usize>, glow: Option<f32>, scroll: &mut bool) {
    let problem = net::validate_domain(d.trim());
    let backdrop = glow.map(|_| ui.painter().add(egui::Shape::Noop)); // drawn behind the row once its size is known
    let row = ui.horizontal(|ui| {
        let w = edit_width(ui);
        let mut edit = egui::TextEdit::singleline(d).margin(egui::vec2(10.0, 8.0)).desired_width(w - 14.0);
        if problem.is_some() {
            edit = edit.text_color(RED);
        }
        ui.add_enabled(!busy, edit);
        // red: removing changes the list, so it should look like a modification
        let remove_btn = egui::Button::new(RichText::new("Remove").color(RED))
            .stroke(egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(0xf5, 0x2c, 0x2d, 90)))
            .min_size(egui::vec2(BTN_ZONE, 36.0));
        if ui.add_enabled(!busy, remove_btn).clicked() {
            *remove = Some(i);
        }
    });
    if let (Some(a), Some(idx)) = (glow, backdrop) {
        let r = row.response.rect;
        let green = |alpha: f32| Color32::from_rgba_unmultiplied(0x17, 0xc6, 0x53, (alpha * 255.0) as u8);
        // a soft glow: wider, fainter layers around a green outline
        let mut shapes = vec![];
        for (grow, k) in [(10.0, 0.10), (7.0, 0.16), (4.0, 0.24)] {
            shapes.push(egui::Shape::rect_filled(r.expand(grow), 12.0, green(a * k)));
        }
        shapes.push(egui::Shape::rect_filled(r.expand(2.0), 10.0, green(a * 0.22)));
        shapes.push(egui::Shape::rect_stroke(r.expand(2.0), 10.0, egui::Stroke::new(1.5, green(a * 0.9)), egui::StrokeKind::Outside));
        ui.painter().set(idx, egui::Shape::Vec(shapes));
    }
    if *scroll && glow.is_some() {
        ui.scroll_to_rect(row.response.rect, Some(egui::Align::Center));
        *scroll = false;
    }
    if let Some(p) = problem {
        ui.label(RichText::new(p).color(RED).size(12.5));
    }
}

struct App {
    dir_text: String,
    dir: PathBuf,
    domains: Vec<String>,
    saved: Vec<String>,
    zones_at_start: Vec<String>,
    new_entry: String,
    tab: Tab,
    dry_run: bool,
    domain: String,
    dozzle: bool,
    dz_running: bool,
    resources: Vec<(&'static str, &'static str, bool)>,
    containers: Vec<ContainerInfo>,
    last_refresh: f64,
    confirm_uninstall: bool,
    installed: bool,
    prereqs: Vec<prereq::Item>,
    order_cache: Vec<usize>,
    /// a name that was just added: (name, time it was added); it glows for a moment and the list scrolls to it
    just_added: Option<(String, f64)>,
    scroll_to_added: bool,
    domain_filter: String,
    log_open: bool,
    /// screenshot mode: save the window to this file once it has loaded, then quit
    shot: Option<PathBuf>,
    shot_asked: bool,
    /// a tab was asked for on the command line: do not jump to Domains at startup
    keep_tab: bool,
    runs: u32,
    /// a run divider was already written (by an action that saves first), so spawn() does not add another
    run_pending: bool,
    /// false until the prerequisites were in order and the settings set once: until then only Settings is usable
    unlocked: bool,
    first_check_seen: bool,
    refresh_rx: Option<Receiver<Snapshot>>,
    refresh_again: bool,
    cert: certs::CertStatus,
    status: String,
    status_is_error: bool,
    status_dismissed: bool,
    job: Option<Receiver<Result<String, String>>>,
}

impl App {
    fn new(dir: PathBuf) -> Self {
        sys::CAPTURE.store(true, Ordering::Relaxed);
        let mut app = App {
            dir_text: dir.display().to_string(),
            dir,
            domains: vec![],
            saved: vec![],
            zones_at_start: vec![],
            new_entry: String::new(),
            tab: Tab::Prerequisites, // the app starts on Settings
            dz_running: false,
            domain: crate::DEFAULT_DOMAIN.into(),
            dozzle: true, // on by default; an installed stack's own state is read in reload()
            resources: vec![],
            containers: vec![],
            last_refresh: 0.0,
            confirm_uninstall: false,
            installed: false,
            prereqs: vec![],
            order_cache: vec![],
            just_added: None,
            scroll_to_added: false,
            domain_filter: String::new(),
            log_open: false,
            shot: None,
            shot_asked: false,
            keep_tab: false,
            runs: 0,
            run_pending: false,
            unlocked: false,
            first_check_seen: false,
            refresh_rx: None,
            refresh_again: false,
            dry_run: false, // opt in from the Settings tab
            cert: certs::CertStatus::default(),
            status: String::new(),
            status_is_error: false,
            status_dismissed: false,
            job: None,
        };
        // green last time: open on Domains right away (the first check confirms it a moment later)
        if crate::config::load_ready() {
            app.unlocked = true;
            app.tab = Tab::Domains;
        }
        app.reload();
        app
    }

    fn opts(&self) -> Result<Opts> {
        parse_args_for_dir(self.dir.clone())
    }

    fn reload(&mut self) {
        if let Ok(t) = std::fs::read_to_string(crate::compose_file(&self.dir)) {
            let f = crate::Features::of_compose(&t);
            (self.domain, self.dozzle, self.dz_running) = (f.domain, f.dozzle, f.dz_running);
        }
        match self.opts().and_then(|o| read_domains_lenient(&o)) {
            Ok(d) => {
                self.zones_at_start = net::zones(&d);
                self.saved = d.clone();
                self.domains = d;
            }
            Err(e) => self.set(true, format!("Could not read domains.json: {e:#}")),
        }
        self.refresh_cert();
    }

    /// Re-checks docker, mkcert, ports, certificate ... on a worker thread (they start processes and can take seconds).
    fn refresh_cert(&mut self) {
        if self.refresh_rx.is_some() {
            self.refresh_again = true; // one is running: run once more when it is done
            return;
        }
        let (dir, saved) = (self.dir.clone(), self.saved.clone());
        let (tx, rx) = channel();
        self.refresh_rx = Some(rx);
        std::thread::spawn(move || {
            let cert = certs::status(&dir, &saved);
            let _ = tx.send(Snapshot { containers: crate::stack_containers(&dir), resources: crate::docker_resources(), installed: is_installed(&dir), prereqs: prereq::check(&dir), cert, dir });
        });
    }

    fn poll_refresh(&mut self) {
        let Some(rx) = &self.refresh_rx else { return };
        match rx.try_recv() {
            Ok(s) => {
                self.refresh_rx = None;
                if s.dir == self.dir {
                    self.installed = s.installed;
                    self.prereqs = s.prereqs;
                    self.cert = s.cert;
                    self.resources = s.resources;
                    self.containers = s.containers;
                }
                if std::mem::take(&mut self.refresh_again) {
                    self.refresh_cert();
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.refresh_rx = None, // the check crashed: keep the old state
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    fn set(&mut self, error: bool, msg: impl Into<String>) {
        self.status_is_error = error;
        self.status_dismissed = false;
        self.status = msg.into();
    }

    fn cleaned(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for d in self.domains.iter().map(|d| d.trim().to_lowercase()).filter(|d| !d.is_empty()) {
            if !out.contains(&d) {
                out.push(d);
            }
        }
        out
    }

    fn use_dir(&mut self) {
        let dir = PathBuf::from(self.dir_text.trim());
        if dir.as_os_str().is_empty() {
            return self.set(true, "Choose an install directory.");
        }
        self.dir = dir;
        match config::save_dir(&self.dir) {
            Ok(()) => self.set(false, format!("Using {}", self.dir.display())),
            Err(e) => self.set(true, format!("Using {}, but could not remember it: {e}", self.dir.display())),
        }
        self.reload();
    }

    fn save(&mut self) -> bool {
        let list = self.cleaned();
        if list.iter().any(|d| net::validate_domain(d).is_some()) {
            self.set(true, "Fix the highlighted names first.");
            return false;
        }
        match self.opts().and_then(|o| save_domains(&o, &list)) {
            Ok(()) => {
                self.domains = list.clone();
                self.saved = list;
                self.refresh_cert();
                // names that are not in the certificate yet: tell where the certificate gets issued
                let new_names = if self.cert.exists { self.saved.iter().filter(|d| !self.cert.names.contains(d)).count() } else { 0 };
                if new_names > 0 {
                    self.set(false, format!("Saved certs/domains.json. {new_names} name(s) are not in the certificate yet: Save & apply issues a new one."));
                } else {
                    self.set(false, "Saved certs/domains.json.");
                }
                true
            }
            Err(e) => {
                self.set(true, format!("Save failed: {e:#}"));
                false
            }
        }
    }

    /// Runs `work` on a thread so the window stays responsive.
    fn spawn(&mut self, ctx: &egui::Context, label: &str, work: impl FnOnce() -> Result<String> + Send + 'static) {
        let (tx, rx) = channel();
        let repaint = ctx.clone();
        self.job = Some(rx);
        self.log_open = true; // show what the action does, in the sidebar
        if self.run_pending {
            self.run_pending = false;
        } else {
            self.begin_run(label);
        }
        self.set(false, format!("{label}..."));
        std::thread::spawn(move || {
            // a panic must not leave the window stuck in "busy": report it as an error
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                .unwrap_or_else(|_| Err(anyhow::anyhow!("internal error: the action crashed (see the log)")));
            let _ = tx.send(res.map_err(|e| format!("{e:#}")));
            repaint.request_repaint();
        });
    }

    /// `--screenshot`: once the window has loaded, save it as a PNG and quit.
    fn screenshot_mode(&mut self, ctx: &egui::Context) {
        let Some(path) = self.shot.clone() else { return };
        ctx.request_repaint();
        let now = ctx.input(|i| i.time);
        if !self.shot_asked && now > 4.0 && !self.checking() && self.refresh_rx.is_none() {
            self.shot_asked = true;
            let done = ctx.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                let [w, h] = img.size;
                let bytes: Vec<u8> = img.pixels.iter().flat_map(|p| p.to_array()).collect();
                let _ = image::save_buffer(&path, &bytes, w as u32, h as u32, image::ColorType::Rgba8);
                done.send_viewport_cmd(egui::ViewportCommand::Close);
                done.request_repaint();
            })));
        }
    }

    /// Starts a new run in the log: a divider, so it is clear where this run's lines begin.
    fn begin_run(&mut self, label: &str) {
        self.runs += 1;
        self.log_open = true;
        sys::say(&format!("{RUN_MARK}run {} · {label}", self.runs));
    }

    /// Names of the missing prerequisites. Installing is blocked while there are any (browsing and editing stay possible).
    fn blockers(&self) -> Vec<&'static str> {
        prereq::blocking(&self.prereqs)
    }

    /// True until the first check has finished: installing waits for it.
    fn checking(&self) -> bool {
        self.prereqs.is_empty()
    }

    /// Settings that still have to be filled in before installing.
    fn settings_problems(&self) -> Vec<&'static str> {
        let mut v = vec![];
        if self.dir.as_os_str().is_empty() {
            v.push("Install directory");
        }
        v
    }

    /// Everything that keeps Save & apply disabled: missing prerequisites and unset settings.
    fn not_ready(&self) -> Vec<&'static str> {
        let mut v = self.blockers();
        v.extend(self.settings_problems());
        v
    }

    /// Overall health of the installed stack for the header badge: (label, colour, reasons). None when nothing is installed.
    fn health(&self) -> Option<(&'static str, Color32, Vec<String>)> {
        if !self.installed || self.containers.is_empty() {
            return None;
        }
        let mut bad: Vec<String> = vec![];
        let mut warn: Vec<String> = vec![];
        for c in &self.containers {
            match container_state(c) {
                (Level3::Bad, label) => bad.push(format!("{}: {}", c.service, label.to_lowercase())),
                (Level3::Wait, label) => warn.push(format!("{}: {}", c.service, label.to_lowercase())),
                _ => {}
            }
        }
        let cert = &self.cert;
        if !cert.exists {
            bad.push("certificate: not issued".into());
        } else if cert.error.is_some() {
            bad.push("certificate: unreadable".into());
        } else if cert.days_left.is_some_and(|d| d < 0) {
            bad.push("certificate: expired".into());
        } else {
            if !cert.missing.is_empty() {
                warn.push(format!("certificate: {} name(s) missing, apply again", cert.missing.len()));
            }
            if cert.days_left.is_some_and(|d| d < 30) {
                warn.push("certificate: expires soon".into());
            }
        }
        if !bad.is_empty() {
            bad.extend(warn);
            Some(("Unhealthy", RED, bad))
        } else if !warn.is_empty() {
            Some(("Needs attention", AMBER, warn))
        } else {
            Some(("Healthy", GREEN, vec!["containers running, certificate valid and complete".into()]))
        }
    }

    /// "Set up first" / "Before you can install": drawn at the top of a page, so on the Settings page it scrolls away with it.
    fn blocker_banner(&mut self, ui: &mut egui::Ui) {
            let missing = self.blockers();
            let unset = self.settings_problems();
            if !missing.is_empty() || !unset.is_empty() {
                let mut open = false;
                card(ui, false, |ui| {
                    // title line, the open items as chips that wrap, then the link: stays readable in a small window
                    ui.horizontal(|ui| {
                        badge(ui, RED, red_bg(), &format!("{} to fix", missing.len() + unset.len()));
                        bold(ui, if self.unlocked { "Before you can install" } else { "Set up first" }, 15.0, ink());
                    });
                    ui.add(egui::Label::new(RichText::new(if self.unlocked { "Save & apply is blocked until the prerequisites are in order and the settings are set. Everything else still works." } else { "Domains and Certificate unlock, and Save & apply works, once the prerequisites are in order and the settings are set." }).color(muted())).wrap());
                    ui.add_space(2.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                        for name in &missing {
                            badge(ui, RED, red_bg(), name);
                        }
                        for name in &unset {
                            badge(ui, AMBER, amber_bg(), name);
                        }
                    });
                    // what is wrong and what to do about it, without having to scroll down to the prerequisites
                    for i in self.prereqs.iter().filter(|i| i.level == prereq::Level::Missing) {
                        ui.add(egui::Label::new(RichText::new(format!("{}: {}. {}", i.name, i.detail, i.hint)).color(ink())).selectable(true).wrap());
                    }
                    if self.tab != Tab::Prerequisites {
                        ui.add_space(2.0);
                        if ui.link("Open Settings").clicked() {
                            open = true;
                        }
                    }
                });
                if open {
                    self.tab = Tab::Prerequisites;
                }
            }

    }

    fn start_apply(&mut self, ctx: &egui::Context) {
        let todo = self.not_ready();
        if !todo.is_empty() {
            let msg = format!("Cannot install yet: {}. See the Settings tab.", todo.join(", "));
            return self.set(true, msg);
        }
        if self.checking() {
            return self.set(true, "Still checking the prerequisites, one moment.");
        }
        let domain = match crate::parse_domain(&self.domain) {
            Ok(d) => d,
            Err(e) => return self.set(true, format!("{e:#}")),
        };
        self.begin_run("Applying"); // the save below is part of this run
        self.run_pending = true;
        if !self.save() {
            self.run_pending = false;
            return;
        }
        let (dir, before, dry) = (self.dir.clone(), self.zones_at_start.clone(), self.dry_run);
        let (dozzle, dz_running) = (self.dozzle, self.dz_running);
        self.spawn(ctx, "Applying", move || {
            let mut o = parse_args_for_dir(dir)?;
            o.domain = Some(domain);
            o.dozzle = Some(dozzle);
            o.dz_running = Some(dozzle && dz_running);
            apply(&o, &before, dry)
        });
    }

    fn start_uninstall(&mut self, ctx: &egui::Context) {
        self.confirm_uninstall = false;
        let (dir, dry) = (self.dir.clone(), self.dry_run);
        self.spawn(ctx, "Uninstalling", move || {
            let o = parse_args_for_dir(dir.clone())?;
            uninstall(sys::Ctx { dry }, &o)?;
            Ok(format!(
                "{}Uninstalled: containers stopped, DNS routing removed. Files in {} were kept.",
                if dry { "[dry-run] " } else { "" },
                dir.display()
            ))
        });
    }

    fn start_ca_install(&mut self, ctx: &egui::Context) {
        let dry = self.dry_run;
        self.spawn(ctx, "Installing local CA", move || {
            let ctx = sys::Ctx { dry };
            let batch = sys::batch();
            certs::trust_ca(ctx)?;
            batch.commit(ctx)?;
            Ok(format!("{}Local CA trusted in the system and the browsers.", if dry { "[dry-run] " } else { "" }))
        });
    }

    fn start_issue(&mut self, ctx: &egui::Context) {
        self.begin_run("Issuing the certificate");
        self.run_pending = true;
        if !self.save() {
            self.run_pending = false;
            return;
        }
        let (dir, names, dry) = (self.dir.clone(), self.saved.clone(), self.dry_run);
        self.spawn(ctx, "Issuing certificate", move || {
            certs::issue(sys::Ctx { dry }, &dir, &names, certs::MAX_DAYS, true)?;
            Ok(format!("{}Certificate issued for {} names.", if dry { "[dry-run] " } else { "" }, names.len()))
        });
    }

    fn poll_job(&mut self) {
        let Some(rx) = &self.job else { return };
        let res = match rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("The action stopped unexpectedly.".to_string()),
        };
        self.job = None;
        match res {
            Ok(msg) => {
                // applying can add the service names to domains.json: show what is on disk
                if let Ok(d) = self.opts().and_then(|o| read_domains_lenient(&o)) {
                    if crate::compose_file(&self.dir).exists() {
                        self.saved = d.clone();
                        self.domains = d;
                    }
                }
                self.zones_at_start = net::zones(&self.saved);
                sys::say(&format!("==> {msg}"));
                self.set(false, msg);
            }
            // the user closed the password dialog: not an error, just nothing happened
            Err(e) if admin_prompt_cancelled(&e) => {
                sys::say("==> the administrator prompt was cancelled; the steps that need it were not done");
                self.set(false, "Cancelled: the administrator prompt was closed. The steps that need it were not done; run it again when you are ready.");
            }
            Err(e) => {
                sys::say(&format!("!! {e}"));
                self.set(true, e);
            }
        }
        self.refresh_cert();
    }

    /// Top bar: 72px high, tabs 44px high with the active one as a pill in the page colour.
    fn header(&mut self, ui: &mut egui::Ui) {
        let (bar, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 72.0), egui::Sense::hover());
        if is_dark() {
            ui.painter().rect_filled(bar, 0.0, topbar());
        } else {
            // the icon's gradient, left to right
            let mut mesh = egui::Mesh::default();
            for (pos, col) in [(bar.left_top(), ACCENT), (bar.right_top(), TEAL), (bar.right_bottom(), TEAL), (bar.left_bottom(), ACCENT)] {
                mesh.colored_vertex(pos, col);
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            ui.painter().add(egui::Shape::mesh(mesh));
        }
        if is_dark() {
            ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, egui::Stroke::new(1.0, line()));
        }

        let mut x = bar.left() + 32.0;
        for (t, name) in [(Tab::Domains, "Domains"), (Tab::Certificate, "Certificate"), (Tab::Prerequisites, "Settings")] {
            let locked = !self.unlocked && t != Tab::Prerequisites;
            let active = self.tab == t;
            let text = ui.painter().layout_no_wrap(name.into(), egui::FontId::proportional(15.0), Color32::WHITE);
            let width = text.size().x + 40.0;
            let rect = egui::Rect::from_min_size(egui::pos2(x, bar.bottom() - 44.0), egui::vec2(width, 44.0));
            let resp = ui.interact(rect, ui.make_persistent_id(("tab", name)), egui::Sense::click());
            let color = if active {
                ink()
            } else if locked {
                Color32::from_white_alpha(110) // dimmed: locked
            } else if resp.hovered() {
                Color32::WHITE
            } else {
                Color32::from_rgb(0xdb, 0xe4, 0xff)
            };
            if active {
                // reaches down over the border line into the page, so tab and page are one surface
                let bottom = rect.bottom() + 1.0;
                let fill = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), bottom));
                ui.painter().rect_filled(fill, egui::CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 }, tab_fill());
            }
            let tx = ui.painter().layout_no_wrap(name.into(), egui::FontId::proportional(15.0), color);
            let pos = egui::pos2(rect.left() + 20.0, rect.center().y - tx.size().y / 2.0);
            ui.painter().galley(pos, tx.clone(), color);
            ui.painter().galley(pos + egui::vec2(0.4, 0.0), tx, color); // medium weight
            if locked {
                resp.on_hover_text("Locked until the prerequisites are in order and the settings are set");
            } else if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.tab = t;
            }
            x += width + 8.0;
        }

        // version, a pill at the far right
        let vt = ui.painter().layout_no_wrap(concat!("v", env!("CARGO_PKG_VERSION")).into(), egui::FontId::proportional(12.0), Color32::WHITE);
        let vw = vt.size().x + 24.0;
        let vp = egui::Rect::from_center_size(egui::pos2(bar.right() - 32.0 - vw / 2.0, bar.center().y), egui::vec2(vw, 26.0));
        ui.painter().rect_filled(vp, 13.0, Color32::from_white_alpha(46));
        ui.painter().galley(vp.center() - vt.size() / 2.0, vt, Color32::WHITE);

        // sun / moon toggle, left of the version: shows the current theme
        let tg = egui::Rect::from_center_size(egui::pos2(vp.left() - 12.0 - 13.0, bar.center().y), egui::vec2(26.0, 26.0));
        let tr = ui.interact(tg, ui.make_persistent_id("theme_toggle"), egui::Sense::click());
        let hovered = tr.hovered();
        let alpha = if hovered { 70 } else { 46 };
        ui.painter().rect_filled(tg, 13.0, Color32::from_white_alpha(alpha));
        let pill = topbar().lerp_to_gamma(Color32::WHITE, alpha as f32 / 255.0); // what the translucent pill looks like on the bar
        let c = tg.center();
        let st = egui::Stroke::new(1.6, Color32::WHITE);
        if !is_dark() {
            // sun: disc and eight rays
            ui.painter().circle_stroke(c, 4.0, st);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let d = egui::vec2(a.cos(), a.sin());
                ui.painter().line_segment([c + d * 6.5, c + d * 8.5], st);
            }
        } else {
            // moon: a disc with a bar-coloured disc cut out of it
            ui.painter().circle_filled(c, 7.0, Color32::WHITE);
            ui.painter().circle_filled(c + egui::vec2(3.5, -2.5), 6.0, pill);
        }
        let tr = tr.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if is_dark() { "Switch to light mode" } else { "Switch to dark mode" });
        if tr.clicked() {
            let to_dark = !is_dark();
            ui.ctx().options_mut(|o| o.theme_preference = if to_dark { egui::ThemePreference::Dark } else { egui::ThemePreference::Light });
            let _ = crate::config::save_theme(if to_dark { "dark" } else { "light" });
        }

        // dry run badge, left of the toggle (only shown when switched on in Settings)
        let mut left = tg.left();
        if self.dry_run {
            let g = ui.painter().layout_no_wrap("DRY RUN".into(), egui::FontId::proportional(12.0), Color32::WHITE);
            let pill = egui::Rect::from_center_size(egui::pos2(left - 12.0 - (g.size().x + 24.0) / 2.0, bar.center().y), egui::vec2(g.size().x + 24.0, 26.0));
            ui.painter().rect_filled(pill, 13.0, Color32::from_white_alpha(46));
            ui.painter().galley(pill.center() - g.size() / 2.0, g, Color32::WHITE);
            left = pill.left();
        }

        // health of the installed stack, left of it: a coloured dot and a label on a white pill
        if let Some((label, color, reasons)) = self.health() {
            let t = ui.painter().layout_no_wrap(label.into(), egui::FontId::proportional(12.0), ink());
            let w = t.size().x + 40.0;
            let hp = egui::Rect::from_center_size(egui::pos2(left - 12.0 - w / 2.0, bar.center().y), egui::vec2(w, 26.0));
            ui.painter().rect_filled(hp, 13.0, pill_fill());
            ui.painter().circle_filled(egui::pos2(hp.left() + 14.0, hp.center().y), 5.0, color);
            ui.painter().galley(egui::pos2(hp.left() + 26.0, hp.center().y - t.size().y / 2.0), t, ink());
            ui.interact(hp, ui.make_persistent_id("health_badge"), egui::Sense::hover()).on_hover_text(reasons.join("\n"));
        }
    }

    fn dir_card(&mut self, ui: &mut egui::Ui, busy: bool) {
        card(ui, false, |ui| {
            ui.horizontal(|ui| {
                bold(ui, "Install directory", 18.0, ink());
                let installed = crate::compose_file(&self.dir).exists();
                if installed {
                    badge(ui, GREEN, green_bg(), "Stack found");
                } else {
                    badge(ui, AMBER, amber_bg(), "No stack here yet: run `local-development install`");
                }
            });
            ui.horizontal(|ui| {
                let w = edit_width(ui);
                let resp = ui.add_enabled(!busy, egui::TextEdit::singleline(&mut self.dir_text).margin(egui::vec2(10.0, 8.0)).desired_width(w));
                let changed = self.dir_text.trim() != self.dir.display().to_string();
                // typing a path and pressing Enter (or leaving the field) applies it
                if resp.lost_focus() && changed {
                    self.use_dir();
                }
                if ui.add_enabled(!busy, egui::Button::new("Browse…").min_size(egui::vec2(BTN_ZONE, 36.0))).clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_directory(nearest_existing(&self.dir)).pick_folder() {
                        self.dir_text = p.display().to_string();
                        self.use_dir();
                    }
                }
            });
            let group = |ui: &mut egui::Ui, title: &str| {
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(4.0);
                bold(ui, title, 15.0, ink());
            };
            group(ui, "General");
            ui.add_enabled(!busy, egui::Checkbox::new(&mut self.dry_run, "Dry run: only show what would happen")).on_hover_text("Certificate, containers and host DNS are not touched; the log panel shows what would be done. Saving domains.json and the directory always works.");
            group(ui, "Service domain");
            ui.horizontal(|ui| {
                ui.add_enabled(!busy, egui::TextEdit::singleline(&mut self.domain).desired_width(200.0).hint_text("test"));
                let d = crate::parse_domain(&self.domain);
                let note = match &d {
                    Ok(d) => RichText::new(format!("https://traefik.{d}  ·  https://dozzle.{d}")).color(muted()),
                    Err(e) => RichText::new(format!("{e:#}")).color(RED),
                };
                ui.label(note.size(12.5));
            });
            group(ui, "Monitoring");
            ui.add_enabled(!busy, egui::Checkbox::new(&mut self.dozzle, "Add Dozzle, a live container log viewer, to the compose file")).on_hover_text("Runs the amir20/dozzle container behind Traefik at dozzle.<service domain>. Applied with Save & apply; unticking removes it again.");
            ui.add_enabled(!busy && self.dozzle, egui::Checkbox::new(&mut self.dz_running, "Hide stopped containers in Dozzle")).on_hover_text("Sets DOZZLE_FILTER=status=running: only running containers are listed, so stopped ones (and their logs) are hidden too. Applied with Save & apply.");
        });
    }

    fn domains_tab(&mut self, ui: &mut egui::Ui, busy: bool) {
        card(ui, true, |ui| {
            ui.spacing_mut().item_spacing.y = 10.0; // more air between the inputs
            bold(ui, "Domains", 18.0, ink());
            ui.label(RichText::new("Used for the certificate and the DNS zones. Any .test name routes all of .test to this machine (also .internal, .localdomain, .home.arpa), and a name covers everything under it. Names your running containers ask for are added on Save & apply. Containers only reach plain hostnames (a wildcard cannot be a network alias), so list the ones they call.").color(muted()));
            // what dnsmasq answers for and the host routes to it, from the list as it is now (also unsaved changes)
            let names: Vec<String> = self.cleaned().into_iter().filter(|d| net::validate_domain(d).is_none()).collect();
            let shown = net::shown_zones(&names);
            egui::CollapsingHeader::new(RichText::new(format!("DNS zones ({})", shown.len())).strong().color(ink())).id_salt("zones_header").default_open(true).show(ui, |ui| {
                // its own scroll area: a long list must not push the domains off the card
                egui::ScrollArea::vertical().id_salt("zones").max_height(110.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                        for (w, certified) in &shown {
                            let (color, bg) = if *certified { (GREEN, green_bg()) } else { (ACCENT, accent50()) };
                            chip(ui, color, bg, w);
                        }
                    });
                });
                let note = if shown.is_empty() { "A zone shows up once a name has two or more subdomains." } else { "Purple: DNS only. Green: subdomains also get the certificate. Set up on Save & apply." };
                ui.label(RichText::new(note).color(muted()).size(12.5));
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.domain_filter).hint_text("Search domains…").margin(egui::vec2(10.0, 6.0)).desired_width(260.0));
                if !self.domain_filter.is_empty() && ui.button("Clear").clicked() {
                    self.domain_filter.clear();
                }
            });
            let mut remove = None;
            // the list shows the names grouped by TLD and sorted; while a field is being edited the order stays put so the row does not jump
            let editing = ui.memory(|m| m.focused().is_some());
            if !editing || self.order_cache.len() != self.domains.len() {
                let mut idx: Vec<usize> = (0..self.domains.len()).collect();
                // per TLD group: wildcards first (they stand out), then A–Z
                idx.sort_by_key(|&i| {
                    let (tld, site, name, plain) = net::sort_key(self.domains[i].trim());
                    (tld, plain, site, name)
                });
                self.order_cache = idx;
            }
            let query = self.domain_filter.trim().to_lowercase();
            let mut groups: Vec<(String, Vec<usize>)> = vec![];
            let mut shown = 0usize;
            for &i in &self.order_cache.clone() {
                if !query.is_empty() && !self.domains[i].to_lowercase().contains(&query) {
                    continue;
                }
                shown += 1;
                let key = format!(".{}", net::tld(self.domains[i].trim()));
                match groups.last_mut() {
                    Some((k, v)) if *k == key => v.push(i),
                    _ => groups.push((key, vec![i])),
                }
            }
            // the "just added" glow: strongest at first, gone after a few seconds
            let now = ui.input(|i| i.time);
            const GLOW_SECONDS: f64 = 3.5;
            let glow_name = match &self.just_added {
                Some((name, t0)) if now - t0 < GLOW_SECONDS => Some((name.clone(), (1.0 - ((now - t0) / GLOW_SECONDS) as f32).clamp(0.0, 1.0))),
                _ => None,
            };
            if glow_name.is_none() {
                self.just_added = None;
            } else {
                ui.ctx().request_repaint(); // keep animating the fade
            }
            if !query.is_empty() {
                let msg = if shown == 0 { format!("No domain matches \"{}\"", self.domain_filter.trim()) } else { format!("{shown} of {} shown", self.domains.len()) };
                ui.label(RichText::new(msg).color(muted()).size(12.5));
            }
            let mut scroll = self.scroll_to_added;
            // the list fills the card down to the add-row, which therefore sits at the card's bottom edge
            let bottom = 36.0 + ui.spacing().item_spacing.y;
            let list_height = (ui.available_height() - bottom).max(120.0);
            // an inset box with an always visible scroll bar: it is clear that this list scrolls
            egui::Frame::new()
                .fill(inset()) // just a touch greyer than the white card: it blends in but still reads as a box
                .stroke(egui::Stroke::new(1.0, inset_line()))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    // a clearly visible scroll bar: wide, solid, with a handle that stands out on the light list
                    let mut bar = egui::style::ScrollStyle::solid();
                    bar.bar_width = 12.0;
                    bar.bar_inner_margin = 2.0;
                    bar.handle_min_length = 36.0;
                    bar.foreground_color = true;
                    ui.spacing_mut().scroll = bar;
                    ui.visuals_mut().widgets.inactive.fg_stroke.color = Color32::from_rgb(0x9a, 0xa7, 0xba);
                    ui.visuals_mut().widgets.hovered.fg_stroke.color = Color32::from_rgb(0x6f, 0x7f, 0x96);
                    ui.visuals_mut().widgets.active.fg_stroke.color = Color32::from_rgb(0x4f, 0x60, 0x78);
                    egui::ScrollArea::vertical()
                        .max_height((list_height - 18.0).max(80.0))
                        .min_scrolled_height((list_height - 18.0).max(80.0))
                        .auto_shrink([false, false])
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                        .show(ui, |ui| {
                            for (label, idxs) in &groups {
                                let has_new = glow_name.as_ref().is_some_and(|(n, _)| idxs.iter().any(|&i| self.domains[i].trim() == n));
                                egui::CollapsingHeader::new(RichText::new(format!("{label}   ({})", idxs.len())).strong().color(ink()))
                                    .id_salt(("group", label))
                                    .default_open(true)
                                    .open(if (has_new && scroll) || !query.is_empty() { Some(true) } else { None }) // groups open for a search hit or a new name
                                    .show(ui, |ui| {
                                        for &i in idxs {
                                            let glow = glow_name.as_ref().and_then(|(n, a)| (self.domains[i].trim() == n).then_some(*a));
                                            domain_row(ui, &mut self.domains[i], i, busy, &mut remove, glow, &mut scroll);
                                        }
                                    });
                            }
                        });
                });
            self.scroll_to_added = scroll;
            if let Some(i) = remove {
                self.domains.remove(i);
            }
            ui.horizontal(|ui| {
                let w = edit_width(ui);
                let resp = ui.add_enabled(
                    !busy,
                    egui::TextEdit::singleline(&mut self.new_entry).hint_text("new.localhost or *.dev.example.nl").margin(egui::vec2(10.0, 8.0)).desired_width(w),
                );
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let add = ui.add_enabled(!busy, primary("Add domain").min_size(egui::vec2(BTN_ZONE, 36.0))).clicked();
                if (add || enter) && !self.new_entry.trim().is_empty() {
                    let name = self.new_entry.trim().to_lowercase();
                    self.domain_filter.clear(); // a search would hide the new row
                    self.domains.push(name.clone());
                    self.just_added = Some((name, ui.input(|i| i.time)));
                    self.scroll_to_added = true;
                    self.new_entry.clear();
                    resp.request_focus();
                }
            });
        });
    }

    fn start_fix_install(&mut self, ctx: &egui::Context, fix: prereq::Fix) {
        // prerequisites are real installs: only Save and Apply honour the dry-run switch
        let dry = false;
        let name = match fix {
            prereq::Fix::Mkcert => "mkcert",
        };
        self.spawn(ctx, &format!("Installing {name}"), move || {
            match fix {
                prereq::Fix::Mkcert => crate::install_mkcert(sys::Ctx { dry })?,
            }
            Ok(format!("{}{name} installed.", if dry { "[dry-run] " } else { "" }))
        });
    }

    fn prereq_tab(&mut self, ui: &mut egui::Ui, busy: bool, ctx: &egui::Context) {
        let items = self.prereqs.clone();
        let (missing, warn) = prereq::summary(&items);
        let mut install_fix: Option<prereq::Fix> = None;
        let mut recheck = false;
        card(ui, false, |ui| {
            ui.horizontal(|ui| {
                bold(ui, "Prerequisites", 18.0, ink());
                if missing > 0 {
                    badge(ui, RED, red_bg(), &format!("{missing} missing"));
                } else if warn > 0 {
                    badge(ui, AMBER, amber_bg(), &format!("{warn} warnings"));
                } else {
                    badge(ui, GREEN, green_bg(), "All good");
                }
            });
            ui.label(RichText::new("What the application needs on this machine to work.").color(muted()));
            ui.add_space(6.0);
            egui::Grid::new("prereq").num_columns(3).spacing([16.0, 10.0]).show(ui, |ui| {
                for i in &items {
                    match i.level {
                        prereq::Level::Ok => badge(ui, GREEN, green_bg(), "OK"),
                        prereq::Level::Warn => badge(ui, AMBER, amber_bg(), "Check"),
                        prereq::Level::Missing => badge(ui, RED, red_bg(), "Missing"),
                    }
                    top_cell(ui, |ui| bold(ui, i.name, 14.0, ink()));
                    top_cell(ui, |ui| {
                        ui.label(RichText::new(&i.detail).color(if i.level == prereq::Level::Ok { muted() } else { ink() }));
                        if !i.hint.is_empty() {
                            ui.label(RichText::new(&i.hint).color(muted()).size(12.5));
                        }
                        if let Some(fix) = i.fix {
                            let label = match fix {
                                prereq::Fix::Mkcert => "Install mkcert",
                            };
                            if ui.add_enabled(!busy, egui::Button::new(label)).on_hover_text("Uses the system package manager (asks for your password once)").clicked() {
                                install_fix = Some(fix);
                            }
                        }
                    });
                    ui.end_row();
                }
            });
            // only needed while something is amber or red; when everything is green the page refreshes itself
            if missing > 0 || warn > 0 {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(!busy, egui::Button::new("Check again")).clicked() {
                        recheck = true;
                    }
                });
            }
        });
        // what the installer sets up in docker, and whether it is there already
        if !self.resources.is_empty() {
            ui.add_space(12.0);
            card(ui, false, |ui| {
                bold(ui, "Docker resources", 18.0, ink());
                ui.label(RichText::new("What the installer sets up for your projects. Existing ones are never changed, and uninstall leaves them alone because projects share them.").color(muted()));
                ui.add_space(6.0);
                // grouped by kind, status first (like the prerequisites above), then the name and what it is for
                for (kind, title) in [("network", "Networks"), ("volume", "Volumes")] {
                    let rows: Vec<_> = self.resources.iter().filter(|r| r.0 == kind).collect();
                    if rows.is_empty() {
                        continue;
                    }
                    ui.add_space(4.0);
                    bold(ui, title, 15.0, ink());
                    egui::Grid::new(("resources", kind)).num_columns(3).spacing([16.0, 10.0]).show(ui, |ui| {
                        for (_, name, exists) in rows {
                            if *exists {
                                badge(ui, GREEN, green_bg(), "OK");
                            } else {
                                badge(ui, AMBER, amber_bg(), "New");
                            }
                            top_cell(ui, |ui| bold(ui, name, 14.0, ink()));
                            let what = match *name {
                                "traefik" => "Traefik and the projects behind it join this network",
                                "mkcert-ca" => "root CA certificate for containers that call other projects through Traefik",
                                _ => "",
                            };
                            let state = if *exists { "exists" } else { "created on install" };
                            top_cell(ui, |ui| ui.label(RichText::new(format!("{what} · {state}")).color(muted())));
                            ui.end_row();
                        }
                    });
                }
            });
        }
        // uninstalling has its own card, away from the everyday buttons: only shown while something is installed
        if self.installed {
            ui.add_space(12.0);
            card(ui, false, |ui| {
                bold(ui, "Uninstall", 18.0, ink());
                ui.label(RichText::new("Stops the containers and removes the DNS routing. Your files and the mkcert CA stay.").color(muted()));
                ui.add_space(6.0);
                if ui.add_enabled(!busy, egui::Button::new(RichText::new("Uninstall…").color(RED))).clicked() {
                    self.confirm_uninstall = true;
                }
            });
        }
        // are the containers of the stack up, and healthy?
        ui.add_space(12.0);
        card(ui, false, |ui| {
            let bad = self.containers.iter().filter(|c| container_state(c).0 != Level3::Good).count();
            ui.horizontal(|ui| {
                bold(ui, "Containers", 18.0, ink());
                if self.containers.is_empty() {
                    badge(ui, muted(), bg(), "None");
                } else if bad == 0 {
                    badge(ui, GREEN, green_bg(), "All running");
                } else {
                    badge(ui, RED, red_bg(), &format!("{bad} not running well"));
                }
            });
            if self.containers.is_empty() {
                ui.label(RichText::new("No containers for this stack yet. They appear here after Save & apply.").color(muted()));
            } else {
                ui.label(RichText::new("The containers of this stack and how they are doing. Refreshed every few seconds.").color(muted()));
                ui.add_space(6.0);
                egui::Grid::new("containers").num_columns(3).spacing([16.0, 10.0]).show(ui, |ui| {
                    for c in &self.containers {
                        let (level, label) = container_state(c);
                        match level {
                            Level3::Good => badge(ui, GREEN, green_bg(), label),
                            Level3::Wait => badge(ui, AMBER, amber_bg(), label),
                            Level3::Bad => badge(ui, RED, red_bg(), label),
                        }
                        top_cell(ui, |ui| bold(ui, &c.service, 14.0, ink()));
                        top_cell(ui, |ui| ui.label(RichText::new(&c.status).color(muted())));
                        ui.end_row();
                    }
                });
            }
        });
        if let Some(fix) = install_fix {
            self.start_fix_install(ctx, fix);
        }
        if recheck {
            self.refresh_cert();
        }
    }

    fn cert_tab(&mut self, ui: &mut egui::Ui, busy: bool, ctx: &egui::Context) {
        let c = self.cert.clone();
        card(ui, false, |ui| {
            ui.horizontal(|ui| {
                bold(ui, "Certificate", 18.0, ink());
                match (c.exists, c.days_left, &c.error) {
                    (_, _, Some(_)) => badge(ui, RED, red_bg(), "Unreadable"),
                    (false, _, _) => badge(ui, RED, red_bg(), "Not issued"),
                    (true, Some(d), _) if d < 0 => badge(ui, RED, red_bg(), "Expired"),
                    (true, Some(d), _) if d < 30 => badge(ui, AMBER, amber_bg(), "Expires soon"),
                    (true, Some(_), _) => badge(ui, GREEN, green_bg(), "Valid"),
                    _ => {}
                }
                if !c.missing.is_empty() && c.exists {
                    badge(ui, AMBER, amber_bg(), "Out of date");
                }
            });
            ui.label(RichText::new("certs/local.pem, issued for every name in domains.json and signed by the local mkcert CA.").color(muted()));
            ui.add_space(4.0);
            egui::Grid::new("cert").num_columns(2).spacing([20.0, 8.0]).show(ui, |ui| {
                let row = |ui: &mut egui::Ui, k: &str, v: RichText| {
                    ui.label(RichText::new(k).color(muted()));
                    ui.label(v);
                    ui.end_row();
                };
                row(ui, "File", RichText::new(self.dir.join("certs").join("local.pem").display().to_string()));
                let left = match c.days_left {
                    Some(d) => RichText::new(format!("{} ({d} days left)", c.expires.as_deref().unwrap_or("-"))).color(if d < 30 { RED } else { ink() }),
                    None => RichText::new("-"),
                };
                row(ui, "Expires", left);
                row(
                    ui,
                    "Names covered",
                    RichText::new(format!("{} of {}", self.saved.len() - c.missing.len().min(self.saved.len()), self.saved.len())).color(if c.missing.is_empty() { ink() } else { AMBER }),
                );
                row(
                    ui,
                    "Issued by",
                    match c.from_local_ca {
                        Some(true) => RichText::new("local mkcert CA").color(GREEN),
                        Some(false) => RichText::new("another CA").color(AMBER),
                        None => RichText::new("-"),
                    },
                );
                row(
                    ui,
                    "Local CA (mkcert)",
                    match (&c.ca_dir, c.mkcert_installed) {
                        (_, false) => RichText::new("mkcert is not installed").color(RED),
                        (None, true) => RichText::new("no root CA yet, install it below").color(AMBER),
                        (Some(d), true) => match c.ca_trusted {
                            Some(true) => RichText::new(format!("{d} (trusted by the system)")).color(GREEN),
                            Some(false) => RichText::new(format!("{d} (exists, not trusted everywhere yet: system, Firefox or Chrome)")).color(AMBER),
                            None => RichText::new(d.clone()),
                        },
                    },
                );
            });
            if let Some(e) = &c.error {
                ui.label(RichText::new(e).color(RED));
            }
            if !c.missing.is_empty() && c.exists {
                ui.label(RichText::new(format!("Not in the certificate yet: {}", c.missing.join(", "))).color(AMBER));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let can = !busy && c.mkcert_installed;
                let ca_done = c.ca_trusted == Some(true);
                let ca_tip = if ca_done { "The local root CA is already trusted by the system and the browsers, nothing to install" } else { "mkcert -install: trust the local root CA in the system, Firefox and Java" };
                if ui.add_enabled(can && !ca_done, egui::Button::new(if ca_done { "Local CA installed" } else { "Install local CA" })).on_hover_text(ca_tip).clicked() {
                    self.start_ca_install(ctx);
                }
                let label = if c.exists { "Re-issue certificate" } else { "Issue certificate" };
                if ui.add_enabled(can, primary(label)).on_hover_text("Create certs/local.pem for every name in domains.json").clicked() {
                    self.start_issue(ctx);
                }
                if ui.add_enabled(!busy, egui::Button::new("Refresh")).clicked() {
                    self.refresh_cert();
                }
            });
        });
    }

    /// Confirmation popup; confirming starts the uninstall right away.
    fn uninstall_modal(&mut self, ctx: &egui::Context) {
        if !self.confirm_uninstall {
            return;
        }
        let dir = self.dir.display().to_string();
        let dry = self.dry_run;
        let mut confirmed = false;
        let mut cancelled = false;
        let frame = egui::Frame::new()
            .fill(surface())
            .corner_radius(12)
            .inner_margin(24)
            .shadow(egui::Shadow { offset: [0, 6], blur: 24, spread: 0, color: Color32::from_black_alpha(48) });
        let modal = egui::Modal::new(egui::Id::NULL.with("uninstall_confirm"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(90))
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.spacing_mut().item_spacing.y = 10.0;
                ui.horizontal(|ui| {
                    badge(ui, RED, red_bg(), "Uninstall");
                    if dry {
                        badge(ui, AMBER, amber_bg(), "Dry run: nothing will change");
                    }
                });
                bold(ui, "Uninstall the local dev environment?", 20.0, ink());
                // what goes, in a quiet box like the lists elsewhere in the app
                egui::Frame::new()
                    .fill(inset())
                    .stroke(egui::Stroke::new(1.0, inset_line()))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::symmetric(14, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 6.0;
                        ui.label(RichText::new("This removes").strong().color(ink()));
                        for line in ["The containers of this stack", "The DNS routing for the dev domains"] {
                            ui.label(RichText::new(format!("•  {line}")).color(ink()));
                        }
                        ui.add_space(2.0);
                        ui.label(RichText::new(&dir).monospace().size(12.0).color(muted()));
                    });
                ui.label(RichText::new("Your files and the mkcert CA stay. You are asked for your password once.").color(muted()));
                ui.add_space(6.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Button::new(RichText::new("Uninstall").color(Color32::WHITE)).fill(if is_dark() { Color32::from_rgb(0xb3, 0x24, 0x26) } else { RED }).min_size(egui::vec2(120.0, 36.0))).clicked() {
                        confirmed = true;
                    }
                    if ui.add(egui::Button::new("Cancel").min_size(egui::vec2(96.0, 36.0))).clicked() {
                        cancelled = true;
                    }
                });
            });
        if confirmed {
            self.start_uninstall(ctx); // runs immediately
        } else if cancelled || modal.should_close() {
            self.confirm_uninstall = false;
        }
    }

    /// The log, in a sidebar on the right: it opens when an action starts and stays readable at full height.
    fn log_panel(&mut self, ui: &mut egui::Ui) {
        let lines: Vec<String> = sys::LOG.lock().map(|l| l.iter().cloned().collect()).unwrap_or_default();
        let mut close = false;
        let mut copy = false;
        egui::Panel::right("log")
            .resizable(true)
            .default_size(400.0)
            .min_size(260.0)
            .frame(egui::Frame::new().fill(surface()).stroke(egui::Stroke::new(1.0, line())).inner_margin(egui::Margin::symmetric(16, 14)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_max_width(ui.max_rect().width() - 6.0);
                    bold(ui, "Log", 18.0, ink());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Collapse ›").clicked() {
                            close = true;
                        }
                        if ui.add_enabled(!lines.is_empty(), egui::Button::new("Copy")).clicked() {
                            copy = true;
                        }
                    });
                });
                ui.add_space(6.0);
                egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                    if lines.is_empty() {
                        ui.label(RichText::new("Nothing yet. It shows what Save & apply does, step by step.").color(muted()));
                    }
                    for l in &lines {
                        if let Some(title) = l.strip_prefix(RUN_MARK) {
                            // start of a new run: a line and a heading
                            ui.add_space(10.0);
                            ui.separator();
                            ui.label(RichText::new(title).strong().size(13.0).color(ACCENT));
                            ui.add_space(2.0);
                        } else {
                            ui.add(egui::Label::new(RichText::new(l).monospace().size(12.0).color(if l.starts_with("!!") { RED } else { ink() })).wrap());
                        }
                    }
                });
            });
        if copy {
            ui.ctx().copy_text(lines.join("\n"));
        }
        if close {
            self.log_open = false;
        }
    }

    fn footer(&mut self, ui: &mut egui::Ui, busy: bool, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let todo = self.not_ready();
                let blocked = !todo.is_empty() || self.checking();
                let tip = if blocked {
                    if todo.is_empty() { "Checking the prerequisites...".to_string() } else { format!("Not ready yet: {} (Settings tab)", todo.join(", ")) }
                } else {
                    "Save, rewrite the configs, re-issue the certificate, restart containers and set up the host DNS".to_string()
                };
                if ui.add_enabled(!busy && !blocked, primary("Save & apply")).on_hover_text(tip).clicked() {
                    self.start_apply(ctx);
                }
                let dirty = self.cleaned() != self.saved;
                if ui.add_enabled(dirty && !busy, egui::Button::new("Save")).clicked() {
                    self.begin_run("Saving");
                    self.save();
                }
                ui.toggle_value(&mut self.log_open, "Log").on_hover_text("Show or hide the log sidebar");
                if busy {
                    ui.spinner();
                }
            });
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let dark = ctx.theme() == egui::Theme::Dark;
        if dark != is_dark() {
            apply_theme(&ctx, dark); // follow the system light/dark setting live
        }
        self.poll_job();
        self.poll_refresh();
        if !self.checking() {
            let ready = self.not_ready().is_empty();
            if !self.first_check_seen {
                // the first check of this run decides; the start was optimistic when it was all green last time
                if ready {
                    if !self.unlocked {
                        self.unlocked = true;
                        if !self.keep_tab {
                            self.tab = Tab::Domains;
                        }
                    }
                } else if self.unlocked && !self.keep_tab {
                    self.unlocked = false; // it was green last time but not now: back to Settings
                }
                crate::config::save_ready(ready);
            } else if !self.unlocked && ready {
                self.unlocked = true; // everything is in order: the other tabs open
            }
            self.first_check_seen = true;
        }
        if !self.unlocked {
            self.tab = Tab::Prerequisites;
        }
        if self.refresh_rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(120)); // pick the result up soon
        }
        if self.tab == Tab::Prerequisites && self.refresh_rx.is_none() {
            let now = ctx.input(|i| i.time);
            if now - self.last_refresh > 8.0 {
                self.last_refresh = now;
                self.refresh_cert(); // keeps the container status current
            }
            ctx.request_repaint_after(std::time::Duration::from_secs(2));
        }
        let busy = self.job.is_some();

        self.screenshot_mode(&ctx);
        self.uninstall_modal(&ctx);
        egui::Panel::top("header").frame(egui::Frame::new()).show_separator_line(false).show(ui, |ui| self.header(ui));
        egui::Panel::bottom("footer")
            .frame(egui::Frame::new().fill(surface()).stroke(egui::Stroke::new(1.0, line())).inner_margin(egui::Margin::symmetric(32, 12)))
            .show(ui, |ui| self.footer(ui, busy, &ctx));
        if self.log_open {
            self.log_panel(ui);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(bg()).inner_margin(egui::Margin { left: 32, right: 32, top: 22, bottom: 20 }))
            .show(ui, |ui| {
                // the result of the last action, as an alert: green = done, red = failed, blue = still running
                if !self.status.is_empty() && !self.status_dismissed {
                    let (fill, edge, text) = if busy {
                        (info_bg(), ACCENT, ink())
                    } else if self.status_is_error {
                        (red_bg(), RED, red_ink())
                    } else {
                        (green_bg(), GREEN, green_ink())
                    };
                    let mut dismiss = false;
                    egui::Frame::new().fill(fill).stroke(egui::Stroke::new(1.0, edge)).corner_radius(10).inner_margin(egui::Margin::symmetric(14, 12)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 0.0; // no spare space under the text: the padding above and below is equal
                        // the message wraps inside the width left of the dismiss button; the button is centred next to it
                        let right = ui.max_rect().right();
                        let msg = ui.scope(|ui| {
                            ui.set_max_width((ui.available_width() - 36.0).max(80.0));
                            ui.add(egui::Label::new(RichText::new(&self.status).color(text).size(14.5)).wrap());
                        });
                        if !busy {
                            let at = egui::Rect::from_center_size(egui::pos2(right - 12.0, msg.response.rect.center().y), egui::vec2(24.0, 24.0));
                            if ui.put(at, egui::Button::new(RichText::new("✕").color(text).size(15.0)).frame(false)).on_hover_text("Dismiss").clicked() {
                                dismiss = true;
                            }
                        }
                    });
                    ui.add_space(10.0);
                    if dismiss {
                        self.status_dismissed = true;
                    }
                }
                ui.horizontal(|ui| {
                    bold(ui, "Local dev environment", 30.0, ink());
                    ui.add_space(6.0);
                    ui.label(RichText::new("local-development: Traefik + dnsmasq").color(muted()));
                    ui.label(RichText::new("›").color(muted()));
                    ui.label(RichText::new(match self.tab { Tab::Domains => "Domains", Tab::Certificate => "Certificate", Tab::Prerequisites => "Settings" }).color(ACCENT));
                });
                // install directory and options live on the Settings tab: more room for the lists
                match self.tab {
                    Tab::Domains => {
                        self.blocker_banner(ui);
                        self.domains_tab(ui, busy)
                    }
                    Tab::Certificate => {
                        self.blocker_banner(ui);
                        self.cert_tab(ui, busy, &ctx)
                    }
                    Tab::Prerequisites => {
                        // the page can be taller than the window (up to the uninstall card): it scrolls as a whole
                        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                            self.blocker_banner(ui);
                            self.dir_card(ui, busy);
                            self.prereq_tab(ui, busy, &ctx);
                            ui.add_space(8.0);
                        });
                    }
                }
            });
    }
}

pub fn run(opts: Opts) -> Result<()> {
    let shot = opts.screenshot.clone();
    let (shot_tab, shot_log) = (opts.shot_tab.clone(), opts.shot_log);
    let size = if shot.is_some() { [1360.0, 900.0] } else { [760.0, 700.0] };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size(size).with_min_inner_size([620.0, 560.0]).with_title("Local dev environment").with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../packaging/icons/icon-256.png")).unwrap_or_default()),
        ..Default::default()
    };
    let dir = opts.dir;
    let force_dark = opts.dark;
    eframe::run_native(
        "local-development",
        options,
        Box::new(move |cc| {
            install_fonts(&cc.egui_ctx);
            let saved = crate::config::load_theme();
            if force_dark || saved.as_deref() == Some("dark") {
                cc.egui_ctx.options_mut(|o| o.theme_preference = egui::ThemePreference::Dark);
            } else if saved.as_deref() == Some("light") {
                cc.egui_ctx.options_mut(|o| o.theme_preference = egui::ThemePreference::Light);
            }
            apply_theme(&cc.egui_ctx, cc.egui_ctx.theme() == egui::Theme::Dark);
            let mut app = App::new(dir);
            app.shot = shot;
            if shot_log {
                app.log_open = true;
            }
            app.keep_tab = shot_tab.is_some();
            if shot_tab.is_some() {
                app.unlocked = true; // a screenshot of a specific tab must not be held back by the startup lock
            }
            match shot_tab.as_deref() {
                Some("certificate") => app.tab = Tab::Certificate,
                Some("domains") => app.tab = Tab::Domains,
                Some("settings") => app.tab = Tab::Prerequisites,
                _ => {}
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("could not open the window: {e}"))
}
