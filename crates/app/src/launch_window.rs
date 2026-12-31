//! Pressing Play: copy the game from the shelf if needed (with a progress
//! window), start it, back up its saves.

use eframe::egui;
use std::sync::{Arc, Mutex};
use steam_fan_core::{extras, launch, library, transfer, Config, Db, Game, Kind, Platform};

#[derive(Default)]
struct State {
    progress: transfer::Progress,
    speed: transfer::Speed,
    done: bool,
    error: Option<String>,
    /// What it's on now, when there are several things to get.
    step: String,
}

pub fn launch(id: &str, command: &[String]) -> i32 {
    let cfg = match Config::load() {
        Ok(c) => c,
        Err(e) => return show_error("Steam-Fan settings", &format!("{e:#}")),
    };
    let mut db = match Db::open_default() {
        Ok(d) => d,
        Err(e) => return show_error("Steam-Fan", &format!("{e:#}")),
    };
    let g = match launch::find_game(&cfg, &mut db, id) {
        Ok(g) => g,
        Err(e) => return show_error("Can't start this game", &format!("{e:#}")),
    };

    // a Windows game gets Direct3D through Vulkan: with no graphics card that has a working
    // Vulkan driver, say why and how to fix it, instead of the game's own puzzling error (or a
    // game that seems to hang behind it)
    if g.platform == Platform::Windows {
        if let Some(why) = steam_fan_core::platform::graphics_problem(&cfg) {
            if !apart(Before::Ask, &g.id, || ask_start(&g.full_name(), &why)) {
                return 1;
            }
        }
    }

    // nothing to start (a game still packed): say so before copying it
    if let Some(why) = launch::rom_unstartable(&cfg, &g) {
        return show_error(&format!("Can't start {}", g.name), &why);
    }

    if !library::is_installed(&cfg, &g) {
        if !cfg.shelf_online() {
            return show_error(
                &format!("Can't start {}", g.name),
                "It isn't on this PC yet and the shelf (NAS) isn't reachable.",
            );
        }
        if !apart(Before::Copy, &g.id, || download(&cfg, &g)) {
            return 1;
        }
    } else if g.kind == Kind::Rom && !wanted_extras(&cfg, &g).is_empty() {
        apart(Before::Extras, &g.id, || newer_extras(&cfg, &db, &g));
    }

    let started = std::time::Instant::now();
    let res = match g.kind {
        Kind::Rom => launch::run_rom(&cfg, &db, &g),
        _ => launch::run_program(&cfg, &db, &g, command),
    };
    let secs = started.elapsed().as_secs();
    match res {
        // closed within seconds: almost always a crash; say so instead of nothing happening
        // (without Proton: on Windows itself every game is started like that)
        Ok(rc) if secs < 15 && rc != 0 && !steam_fan_core::platform::LINUX && g.kind != Kind::Rom => {
            let program = g.local_path(&cfg).join(&g.program);
            show_error("The game closed right away", &format!("{} closed {secs} seconds after starting (code {rc}).\n\nIts program:\n{}", g.full_name(), program.display()));
            rc
        }
        Ok(rc) if secs < 15 && rc != 0 && g.platform == Platform::Linux && g.kind != Kind::Rom => {
            let program = g.local_path(&cfg).join(&g.program);
            let msg = format!(
                "{} closed {secs} seconds after starting (code {rc}).\n\nIt's a Linux program, so Proton isn't used for it. Started from a terminal, it may say what's wrong:\n\n\"{}\"",
                g.full_name(),
                program.display()
            );
            show_error("The game closed right away", &msg);
            rc
        }
        Ok(rc) if secs < 15 && steam_fan_core::platform::LINUX && g.kind != Kind::Rom && g.platform != Platform::Linux => {
            let mut msg = format!("{} closed {secs} seconds after starting.", g.full_name());
            match launch::log_summary(&g, 12) {
                Some((path, lines)) => {
                    if !lines.is_empty() {
                        msg.push_str("\n\nFrom Proton's log:\n");
                        msg.push_str(&lines.join("\n"));
                    }
                    msg.push_str(&format!("\n\nFull log: {}", path.display()));
                }
                None => msg.push_str("\n\nNo Proton log was written: Proton didn't start."),
            }
            msg.push_str("\n\nTry another Proton version: Steam > the game > Properties > Compatibility.");
            show_error("The game closed right away", &msg);
            rc
        }
        Ok(rc) => rc,
        Err(e) => show_error(&format!("Can't start {}", g.name), &format!("{e:#}")),
    }
}

/// What can need a window before a game starts.
#[derive(Clone, Copy, Debug, PartialEq, clap::ValueEnum)]
pub enum Before {
    /// Start a game that may not run?
    Ask,
    /// The game's copy from the shelf.
    Copy,
    /// An emulator game's updates and DLC from the shelf.
    Extras,
}

/// Its window, in a program of its own (`before`) that ends with it. This one waits for the game
/// next, and a window of its own would stay on the screen all that time, frozen: the desktop then
/// says it doesn't respond and offers to end it, in the middle of sending the saves to the shelf.
/// True: go on. When that program can't be started: `here`, in this one.
fn apart(what: Before, id: &str, here: impl FnOnce() -> bool) -> bool {
    let Ok(me) = std::env::current_exe() else { return here() };
    let mut c = std::process::Command::new(me);
    c.arg("before").arg(clap::ValueEnum::to_possible_value(&what).unwrap().get_name()).arg(id);
    // (stopped in Steam: the copy stops too)
    launch::ends_with_us(&mut c);
    match c.status() {
        Ok(s) => s.success(),
        Err(_) => here(),
    }
}

/// `steam-fan before <what> <game>`: see `apart`. 0: go on with the game.
pub fn before(what: Before, id: &str) -> i32 {
    let ready = || -> anyhow::Result<(Config, Db, Game)> {
        let cfg = Config::load()?;
        let mut db = Db::open_default()?;
        let g = launch::find_game(&cfg, &mut db, id)?;
        Ok((cfg, db, g))
    };
    let (cfg, db, g) = match ready() {
        Ok(r) => r,
        Err(e) => return show_error("Can't start this game", &format!("{e:#}")),
    };
    let go = match what {
        Before::Ask => steam_fan_core::platform::graphics_problem(&cfg).map_or(true, |why| ask_start(&g.full_name(), &why)),
        Before::Copy => download(&cfg, &g),
        Before::Extras => newer_extras(&cfg, &db, &g),
    };
    i32::from(!go)
}

/// Copy the game with a progress window. True when it's on the PC.
fn download(cfg: &Config, g: &Game) -> bool {
    let (c, one) = (cfg.clone(), g.clone());
    let title = format!("Copying {} from the shelf", g.version_name());
    with_window(&title, &g.version_name(), "Cancel", move |state, cancel| {
        let db = Db::open_default()?;
        library::install(&c, &db, &one, cancel, &mut |p| state.lock().unwrap().progress = p.clone())
    })
}

/// The updates and DLC of an emulator game on the shelf that aren't on this PC yet.
fn wanted_extras(cfg: &Config, g: &Game) -> Vec<extras::Extra> {
    if !cfg.shelf_online() {
        return vec![];
    }
    extras::missing(cfg, g).unwrap_or_default()
}

/// An emulator game that's here already: an update or DLC put on the shelf since comes first. It
/// can be played without, so always true.
fn newer_extras(cfg: &Config, db: &Db, g: &Game) -> bool {
    let want = wanted_extras(cfg, g);
    if want.is_empty() {
        return true;
    }
    let what = want.iter().map(extras::label).collect::<Vec<_>>().join(", ");
    let (c, one) = (cfg.clone(), g.clone());
    let title = format!("Getting the {what} of {} from the shelf", g.version_name());
    let ok = with_window(&title, &format!("The {what}"), "Play without", move |state, cancel| {
        let db = Db::open_default()?;
        extras::get(&c, &db, &one, &want, cancel, &mut |s| state.lock().unwrap().step = s.to_string(), &mut |p| state.lock().unwrap().progress = p.clone())
    });
    if !ok {
        db.log(&g.id, &format!("started without its {what}, which isn't on this PC yet"));
    }
    true
}

/// Do something that takes a while, with its progress in a window. True: it's done. `stop`: what
/// the button that ends it early says.
fn with_window(title: &str, name: &str, stop: &'static str, work: impl FnOnce(&Mutex<State>, &transfer::Cancel) -> anyhow::Result<()> + Send + 'static) -> bool {
    let state = Arc::new(Mutex::new(State::default()));
    let cancel = transfer::Cancel::default();
    {
        let (state, cancel) = (state.clone(), cancel.clone());
        std::thread::spawn(move || {
            let res = work(&state, &cancel);
            let mut s = state.lock().unwrap();
            s.done = true;
            if let Err(e) = res {
                s.error = Some(format!("{e:#}"));
            }
        });
    }
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([460.0, 150.0])
            .with_resizable(false)
            .with_app_id("steam-fan")
            .with_icon(crate::util::icon())
            .with_title(title),
        ..Default::default()
    };
    let shown = {
        let (state, cancel, name, title) = (state.clone(), cancel.clone(), name.to_string(), title.to_string());
        eframe::run_native(
            "Steam-Fan",
            opts,
            Box::new(move |_| Ok(Box::new(Progress { state, cancel, name, title, stop }))),
        )
    };
    if shown.is_err() {
        // no screen to draw on: wait quietly, with notifications
        steam_fan_core::notify(title, "The game starts when it's done.");
        loop {
            {
                let s = state.lock().unwrap();
                if s.done {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
    } else {
        // window closed by hand before the end: stop the copy
        if !state.lock().unwrap().done {
            cancel.cancel();
            while !state.lock().unwrap().done {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }
    let s = state.lock().unwrap();
    match &s.error {
        None => true,
        Some(e) => {
            if shown.is_err() {
                steam_fan_core::notify(&format!("{name} could not be copied"), e);
            }
            false
        }
    }
}

struct Progress {
    state: Arc<Mutex<State>>,
    cancel: transfer::Cancel,
    name: String,
    title: String,
    stop: &'static str,
}

impl eframe::App for Progress {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let mut s = self.state.lock().unwrap();
        let progress = s.progress.clone();
        let pace = transfer::pace(&progress, s.speed.follow(&progress));
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading(&self.title);
            ui.add_space(8.0);
            if let Some(e) = &s.error {
                ui.colored_label(ui.visuals().error_fg_color, format!("{} could not be copied:", self.name));
                ui.label(e);
                ui.add_space(6.0);
                if ui.button("Close").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            } else {
                let p = &s.progress;
                ui.add(egui::ProgressBar::new(p.fraction()).show_percentage().animate(true));
                ui.label(format!(
                    "{} of {}  ·  file {} of {}",
                    transfer::human(p.done_bytes),
                    transfer::human(p.total_bytes),
                    p.done_files,
                    p.total_files
                ));
                ui.label(pace);
                ui.small(if s.step.is_empty() { p.current.clone() } else { format!("{}: {}", s.step, p.current) });
                ui.label("The game starts when this is done.");
                if ui.button(self.stop).clicked() {
                    self.cancel.cancel();
                }
            }
        });
        // (stopped with the button: nothing to read about)
        if s.done && (s.error.is_none() || self.cancel.is_cancelled()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(150));
    }
}

/// Tell the user something went wrong (Steam would show nothing). Returns exit code 1.
pub fn show_error(title: &str, msg: &str) -> i32 {
    eprintln!("steam-fan: {title}: {msg}");
    let (t, m) = (title.to_string(), msg.to_string());
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([if msg.len() > 200 { 760.0 } else { 440.0 }, if msg.len() > 200 { 420.0 } else { 150.0 }]).with_app_id("steam-fan")
            .with_icon(crate::util::icon()).with_title(&t),
        ..Default::default()
    };
    let r = eframe::run_native("Steam-Fan", opts, Box::new(move |_| Ok(Box::new(ErrorBox(t, m)))));
    if r.is_err() {
        steam_fan_core::notify(title, msg);
    }
    1
}

/// "{name} may not start": the reason and the fix, with Start anyway and Cancel. True: start it.
/// Without a screen to ask on: a notification, and it starts.
fn ask_start(name: &str, why: &str) -> bool {
    eprintln!("steam-fan: {name}: {why}");
    let title = format!("{name} may not start");
    let answer = Arc::new(Mutex::new(false));
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([700.0, 340.0]).with_app_id("steam-fan").with_icon(crate::util::icon()).with_title(&title),
        ..Default::default()
    };
    let (t, w, a) = (title.clone(), why.to_string(), answer.clone());
    let shown = eframe::run_native("Steam-Fan", opts, Box::new(move |_| Ok(Box::new(AskBox { title: t, text: w, answer: a }))));
    if shown.is_err() {
        steam_fan_core::notify(&title, why);
        return true;
    }
    let yes = *answer.lock().unwrap();
    yes
}

struct AskBox {
    title: String,
    text: String,
    answer: Arc<Mutex<bool>>,
}
impl eframe::App for AskBox {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading(&self.title);
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(ui.available_height() - 40.0).show(ui, |ui| {
                let mut text = self.text.clone();
                ui.add(egui::TextEdit::multiline(&mut text).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace).interactive(true));
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if ui.button("Start anyway").clicked() {
                    *self.answer.lock().unwrap() = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
    }
}

struct ErrorBox(String, String);
impl eframe::App for ErrorBox {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading(&self.0);
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(ui.available_height() - 40.0).show(ui, |ui| {
                let mut text = self.1.clone();
                ui.add(egui::TextEdit::multiline(&mut text).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace).interactive(true));
            });
            ui.add_space(8.0);
            if ui.button("Close").clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
    }
}
