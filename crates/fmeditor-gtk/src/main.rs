mod views;
mod widgets;

use adw::prelude::*;
use fmeditor_core::{
    backend::BackendMode,
    freeze::FreezeManager,
    journal::{default_journal_path, EditJournal, FieldChange, JournalBatch},
    mock::MockFm26Backend,
    model::{EntityId, FieldPath, FieldValue},
    GameBackend,
};
use gtk::glib;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
    sync::Arc,
};

#[derive(Clone)]
pub struct AppState {
    backend: Rc<RefCell<Arc<dyn GameBackend>>>,
    pub journal: Rc<RefCell<EditJournal>>,
    pub freezes: Rc<RefCell<FreezeManager>>,
    pub active_save_fingerprint: Rc<RefCell<String>>,
    pub active_save_name: Rc<RefCell<Option<String>>>,
    pub detected_pid: Rc<RefCell<Option<u32>>>,
    pub status_label: gtk::Label,
    pub game_pill: gtk::Label,
    pub save_pill: gtk::Label,
    pub mode_pill: gtk::Label,
    pub freeze_pill: gtk::Label,
    pub window: Rc<RefCell<Option<gtk::Window>>>,
    refresh_hooks: Rc<RefCell<Vec<Rc<dyn Fn()>>>>,
}

impl AppState {
    pub fn backend(&self) -> Arc<dyn GameBackend> {
        Arc::clone(&self.backend.borrow())
    }

    pub fn set_backend(&self, new_backend: Arc<dyn GameBackend>, message: &str) {
        *self.backend.borrow_mut() = new_backend;
        self.notify_changed(message);
    }

    pub fn on_refresh(&self, hook: impl Fn() + 'static) {
        self.refresh_hooks.borrow_mut().push(Rc::new(hook));
    }

    pub fn update_connection_pills(&self) {
        let mode = self.backend().mode();
        for c in ["led-demo", "led-ro", "led-rw"] {
            self.mode_pill.remove_css_class(c);
        }
        match mode {
            BackendMode::Demo => {
                self.mode_pill.set_text("● DEMO");
                self.mode_pill.add_css_class("led-demo");
            }
            BackendMode::LiveReadOnly => {
                self.mode_pill.set_text("● LIVE R/O");
                self.mode_pill.add_css_class("led-ro");
            }
            BackendMode::LiveReadWrite => {
                self.mode_pill.set_text("● LIVE R/W");
                self.mode_pill.add_css_class("led-rw");
            }
        }
        match *self.detected_pid.borrow() {
            Some(pid) => {
                let tag = match mode {
                    BackendMode::LiveReadWrite => "LIVE R/W",
                    BackendMode::LiveReadOnly => "LIVE R/O",
                    BackendMode::Demo => "FOUND",
                };
                self.game_pill.set_text(&format!("● GAME: PID {pid} ({tag})"));
                self.game_pill.remove_css_class("led-freeze-idle");
                self.game_pill.remove_css_class("led-demo");
                self.game_pill.remove_css_class("led-ro");
                self.game_pill.add_css_class(if mode == BackendMode::LiveReadWrite { "led-demo" } else { "led-ro" });
            }
            None => {
                self.game_pill.set_text("○ GAME: DISCONNECTED");
                self.game_pill.remove_css_class("led-ro");
                self.game_pill.remove_css_class("led-demo");
                self.game_pill.add_css_class("led-freeze-idle");
            }
        }
        match self.active_save_name.borrow().as_deref() {
            Some(name) => {
                let short = if name.len() > 22 {
                    format!("{}…", &name[..21])
                } else {
                    name.to_owned()
                };
                self.save_pill.set_text(&format!("● SAVE: {short}"));
                self.save_pill.remove_css_class("led-ro");
                self.save_pill.add_css_class("led-demo");
            }
            None => {
                self.save_pill.set_text("○ SAVE: NOT LINKED");
                self.save_pill.remove_css_class("led-demo");
                self.save_pill.add_css_class("led-ro");
            }
        }
        let freeze_count = self.freezes.borrow().rules.len();
        self.freeze_pill.set_text(&format!("❄ {freeze_count} FREEZE"));
        self.freeze_pill.remove_css_class("led-freeze");
        self.freeze_pill.remove_css_class("led-freeze-idle");
        self.freeze_pill.add_css_class(if freeze_count == 0 { "led-freeze-idle" } else { "led-freeze" });
    }

    pub fn notify_changed(&self, message: &str) {
        self.status_label.set_text(message);
        self.update_connection_pills();
        let hooks: Vec<_> = self.refresh_hooks.borrow().iter().cloned().collect();
        for hook in hooks {
            hook();
        }
    }

    pub fn persist_journal_safe(&self) -> Option<String> {
        let path = default_journal_path()?;
        if let Err(err) = self.journal.borrow().persist_jsonl(&path) {
            return Some(format!("journal save failed: {err}"));
        }
        let cp_path = path.with_file_name("checkpoints.json");
        if let Err(err) = self.journal.borrow().persist_checkpoints(&cp_path) {
            return Some(format!("checkpoint save failed: {err}"));
        }
        None
    }

    pub fn persist_freezes_safe(&self) -> Option<String> {
        let fp = self.active_save_fingerprint.borrow().clone();
        let path = fmeditor_core::freeze::default_freeze_path(&fp)?;
        let mut mgr = self.freezes.borrow_mut();
        mgr.save_fingerprint = fp;
        mgr.save(&path).err().map(|e| format!("freeze save failed: {e}"))
    }

    pub fn commit_batch(
        &self,
        label: impl Into<String>,
        transaction: &BTreeMap<EntityId, (BTreeMap<FieldPath, FieldValue>, BTreeMap<FieldPath, FieldValue>)>,
    ) -> Result<usize, String> {
        if transaction.is_empty() {
            return Ok(0);
        }
        let backend = self.backend();
        let mut enriched = transaction.clone();
        // Auto-sync CA/PA when 1-20 attributes change, and sync DOB year when Age changes.
        for (entity_id, (before, after)) in &mut enriched {
            if let Ok(entity) = backend.get_entity(*entity_id) {
                for (path, new_val) in fmeditor_core::model::recompute_ca_pa(&entity, after) {
                    if let Some(old_val) = entity.fields.get(&path) {
                        before.entry(path.clone()).or_insert_with(|| old_val.clone());
                        after.insert(path, new_val);
                    }
                }
                let age_path = FieldPath::from("age");
                let dob_year_path = FieldPath::from("dob.year");
                if let Some(new_age) = after.get(&age_path).and_then(FieldValue::as_f64) {
                    if !after.contains_key(&dob_year_path) {
                        if let Some(old_yr) = entity.fields.get(&dob_year_path) {
                            let target_yr = (2026.0 - new_age.round().clamp(14.0, 60.0)).clamp(1950.0, 2015.0);
                            if let Some(new_yr) = old_yr.with_numeric(target_yr) {
                                if &new_yr != old_yr {
                                    before.entry(dob_year_path.clone()).or_insert_with(|| old_yr.clone());
                                    after.insert(dob_year_path, new_yr);
                                }
                            }
                        }
                    }
                } else if let Some(new_yr) = after.get(&dob_year_path).and_then(FieldValue::as_f64) {
                    if !after.contains_key(&age_path) {
                        if let Some(old_age) = entity.fields.get(&age_path) {
                            let target_age = (2026.0 - new_yr.round()).clamp(14.0, 60.0);
                            if let Some(new_age) = old_age.with_numeric(target_age) {
                                if &new_age != old_age {
                                    before.entry(age_path.clone()).or_insert_with(|| old_age.clone());
                                    after.insert(age_path, new_age);
                                }
                            }
                        }
                    }
                }
            }
        }

        let label = label.into();
        let mut changes = Vec::new();
        for (entity_id, (before, after)) in &enriched {
            for (field, old) in before {
                if let Some(new) = after.get(field) {
                    if old != new {
                        changes.push(FieldChange {
                            entity_id: *entity_id,
                            field: field.clone(),
                            before: old.clone(),
                            after: new.clone(),
                        });
                    }
                }
            }
        }
        if changes.is_empty() {
            return Ok(0);
        }
        backend
            .apply_batch(&enriched)
            .map_err(|e| e.to_string())?;
        let count = changes.len();
        let freeze_changed = self.sync_freezes(&enriched);
        self.journal.borrow_mut().push(JournalBatch::new(label.clone(), changes));
        let mut warnings = Vec::new();
        if let Some(warning) = self.persist_journal_safe() {
            warnings.push(warning);
        }
        if freeze_changed {
            if let Some(warning) = self.persist_freezes_safe() {
                warnings.push(warning);
            }
        }
        let mut msg = format!("[OK] {label}: {count} change(s) applied & journaled");
        if !warnings.is_empty() {
            msg.push_str(&format!(" ({})", warnings.join("; ")));
        }
        self.notify_changed(&msg);
        Ok(count)
    }

    fn sync_freezes(
        &self,
        transaction: &BTreeMap<EntityId, (BTreeMap<FieldPath, FieldValue>, BTreeMap<FieldPath, FieldValue>)>,
    ) -> bool {
        let mut freezes = self.freezes.borrow_mut();
        transaction.iter().fold(false, |changed, (entity_id, (_, after))| {
            freezes.sync_frozen_values(*entity_id, after) || changed
        })
    }

    pub fn apply_history(&self, forward: bool) -> Result<String, String> {
        let batch = if forward {
            self.journal.borrow_mut().redo_batch()
        } else {
            self.journal.borrow_mut().undo_batch()
        };
        let Some(batch) = batch else {
            return Ok(if forward { "Nothing to redo." } else { "Nothing to undo." }.into());
        };
        let tx = views::journal_transaction(&batch, forward);
        if let Err(err) = self.backend().apply_batch(&tx) {
            if forward {
                self.journal.borrow_mut().undo_batch();
            } else {
                self.journal.borrow_mut().redo_batch();
            }
            return Err(format!("History rejected: {err}"));
        }
        let freeze_changed = self.sync_freezes(&tx);
        let mut warnings = Vec::new();
        if let Some(warning) = self.persist_journal_safe() {
            warnings.push(warning);
        }
        if freeze_changed {
            if let Some(warning) = self.persist_freezes_safe() {
                warnings.push(warning);
            }
        }
        let verb = if forward { "Redid" } else { "Undid" };
        let mut msg = format!("[{verb}] {} ({} change(s))", batch.name, batch.changes.len());
        if !warnings.is_empty() {
            msg.push_str(&format!(" ({})", warnings.join("; ")));
        }
        self.notify_changed(&msg);
        Ok(msg)
    }
}

fn main() -> glib::ExitCode {
    let raw_args: Vec<String> = std::env::args().collect();
    if raw_args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "FMEditor 26 (Linux Retro Edition)\n\
             Usage: fmeditor-gtk [--demo] [--help]\n\n\
             Options:\n  \
               --demo   Launch with deterministic FM26 demo database (default)\n  \
               --help   Show this help message"
        );
        return glib::ExitCode::SUCCESS;
    }

    tracing_subscriber::fmt().with_env_filter("info").init();
    let app = adw::Application::builder()
        .application_id("io.github.fmeditor.FMEditor")
        .build();
    app.connect_activate(build_ui);
    // Strip our custom flags so GLib doesn't complain about unknown options.
    let gio_args: Vec<String> = raw_args
        .into_iter()
        .take(1)
        .collect();
    app.run_with_args(&gio_args)
}

fn load_retro_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_data(include_str!("style.css"));
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

fn build_ui(app: &adw::Application) {
    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
    load_retro_css();

    let journal = EditJournal::default();
    let mut freezes = FreezeManager {
        save_fingerprint: "demo-save-v1".into(),
        rules: Vec::new(),
    };
    if let Some(fp_path) = fmeditor_core::freeze::default_freeze_path("demo-save-v1") {
        if let Ok(loaded) = FreezeManager::load(&fp_path, "demo-save-v1") {
            freezes = loaded;
        }
    }

    let status_label = gtk::Label::new(Some(
        "[READY] DEMO DATABASE LOADED  //  12 CLUBS  •  180 PLAYERS  •  45 STAFF",
    ));
    status_label.set_xalign(0.0);
    status_label.set_ellipsize(gtk::pango::EllipsizeMode::End);

    let game_pill = gtk::Label::new(Some("○ GAME: DISCONNECTED"));
    game_pill.add_css_class("led-pill");
    game_pill.add_css_class("led-freeze-idle");
    let save_pill = gtk::Label::new(Some("○ SAVE: NOT LINKED"));
    save_pill.add_css_class("led-pill");
    save_pill.add_css_class("led-ro");
    let mode_pill = gtk::Label::new(Some("● DEMO"));
    mode_pill.add_css_class("led-pill");
    mode_pill.add_css_class("led-demo");
    let freeze_pill = gtk::Label::new(Some("❄ 0 FREEZE"));
    freeze_pill.add_css_class("led-pill");
    freeze_pill.add_css_class("led-freeze-idle");

    let initial_backend: Arc<dyn GameBackend> = Arc::new(MockFm26Backend::new());
    let state = AppState {
        backend: Rc::new(RefCell::new(initial_backend)),
        journal: Rc::new(RefCell::new(journal)),
        freezes: Rc::new(RefCell::new(freezes)),
        active_save_fingerprint: Rc::new(RefCell::new("demo-save-v1".into())),
        active_save_name: Rc::new(RefCell::new(None)),
        detected_pid: Rc::new(RefCell::new(None)),
        status_label: status_label.clone(),
        game_pill: game_pill.clone(),
        save_pill: save_pill.clone(),
        mode_pill: mode_pill.clone(),
        freeze_pill: freeze_pill.clone(),
        window: Rc::new(RefCell::new(None)),
        refresh_hooks: Rc::new(RefCell::new(Vec::new())),
    };

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("FMEditor 26 // Linux Retro Edition")
        .default_width(1320)
        .default_height(840)
        .build();
    *state.window.borrow_mut() = Some(window.clone().upcast());

    // Keyboard shortcuts: Ctrl+Z / Ctrl+Shift+Z
    let undo_action = gtk::gio::SimpleAction::new("undo", None);
    let undo_state = state.clone();
    undo_action.connect_activate(move |_, _| {
        if let Err(err) = undo_state.apply_history(false) {
            undo_state.status_label.set_text(&format!("[ERR] {err}"));
        }
    });
    app.add_action(&undo_action);
    app.set_accels_for_action("app.undo", &["<Control>z"]);

    let redo_action = gtk::gio::SimpleAction::new("redo", None);
    let redo_state = state.clone();
    redo_action.connect_activate(move |_, _| {
        if let Err(err) = redo_state.apply_history(true) {
            redo_state.status_label.set_text(&format!("[ERR] {err}"));
        }
    });
    app.add_action(&redo_action);
    app.set_accels_for_action("app.redo", &["<Control><Shift>z"]);

    // Header scoreboard bar
    let header = adw::HeaderBar::new();
    let brand_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let brand = gtk::Label::new(Some("⚽  FMEDITOR 26  //  LINUX"));
    brand.add_css_class("retro-brand");
    let sub = gtk::Label::new(Some("RETRO REAL-TIME MEMORY & SAVE WORKBENCH"));
    sub.add_css_class("retro-subtitle");
    brand_box.append(&brand);
    brand_box.append(&sub);
    header.set_title_widget(Some(&brand_box));

    let undo_btn = gtk::Button::with_label("↶ UNDO");
    let redo_btn = gtk::Button::with_label("↷ REDO");
    let us = state.clone();
    undo_btn.connect_clicked(move |_| {
        if let Err(err) = us.apply_history(false) {
            us.status_label.set_text(&format!("[ERR] {err}"));
        }
    });
    let rs = state.clone();
    redo_btn.connect_clicked(move |_| {
        if let Err(err) = rs.apply_history(true) {
            rs.status_label.set_text(&format!("[ERR] {err}"));
        }
    });
    header.pack_start(&undo_btn);
    header.pack_start(&redo_btn);

    freeze_pill.set_margin_end(4);
    game_pill.set_margin_end(4);
    save_pill.set_margin_end(4);
    header.pack_end(&mode_pill);
    header.pack_end(&freeze_pill);
    header.pack_end(&save_pill);
    header.pack_end(&game_pill);

    // Background drift-only freeze loop
    let backend_cell = Rc::clone(&state.backend);
    let manager = Rc::clone(&state.freezes);
    let freeze_pill_timer = freeze_pill.clone();
    glib::timeout_add_seconds_local(1, move || {
        let backend = Arc::clone(&backend_cell.borrow());
        let rules = manager.borrow().rules.clone();
        freeze_pill_timer.set_text(&format!("❄ {} FREEZE", rules.len()));
        if rules.is_empty() {
            freeze_pill_timer.remove_css_class("led-freeze");
            freeze_pill_timer.add_css_class("led-freeze-idle");
        } else {
            freeze_pill_timer.remove_css_class("led-freeze-idle");
            freeze_pill_timer.add_css_class("led-freeze");
        }
        if matches!(backend.mode(), BackendMode::Demo | BackendMode::LiveReadWrite) {
            for rule in rules {
                if let Ok(actual) = backend.read_fields(rule.entity_id, std::slice::from_ref(&rule.field)) {
                    if let Some(current) = actual.get(&rule.field) {
                        if current != &rule.value {
                            let changes = [(rule.field.clone(), rule.value.clone())].into();
                            if let Err(error) = backend.apply_changes(rule.entity_id, &actual, &changes) {
                                tracing::warn!(%error, "freeze rule could not be reapplied");
                            }
                        }
                    }
                }
            }
        }
        glib::ControlFlow::Continue
    });

    // Main split view
    let split = adw::NavigationSplitView::new();
    split.set_min_sidebar_width(210.0);
    split.set_max_sidebar_width(250.0);
    split.set_vexpand(true);
    let stack = views::build_stack(&state);
    let sidebar_widget = views::navigation_list(&stack);
    let sidebar_page = adw::NavigationPage::new(&sidebar_widget, "MENU");
    let content_page = adw::NavigationPage::new(&stack, "FM26 WORKBENCH");
    split.set_sidebar(Some(&sidebar_page));
    split.set_content(Some(&content_page));

    // Retro footer status bar
    let statusbar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    statusbar.add_css_class("retro-statusbar");
    statusbar.append(&status_label);
    let hint = gtk::Label::new(Some("CTRL+Z UNDO  •  CTRL+SHIFT+Z REDO"));
    hint.set_halign(gtk::Align::End);
    hint.set_hexpand(true);
    statusbar.append(&hint);

    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&header);
    root.append(&split);
    root.append(&statusbar);
    window.set_content(Some(&root));
    window.present();
}
