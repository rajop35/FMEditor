mod views;
mod widgets;

use adw::prelude::*;
use fmeditor_core::{
    backend::BackendMode,
    freeze::{FreezeManager, FreezeRule},
    journal::{default_journal_path, EditJournal, FieldChange, JournalBatch},
    mock::MockFm26Backend,
    model::{Entity, EntityId, EntityKind, FieldPath, FieldValue},
    search::SearchIndex,
    target_list::{default_target_lists_path, TargetListStore},
    GameBackend,
};
use gtk::glib;
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    rc::Rc,
    sync::Arc,
};

/// Single shared read-only snapshot + search index pool across ALL GTK tabs.
/// Prevents Players, Compare, Staff, Clubs, Templates, and Scout Drafts from
/// each hoarding their own 300–400 MB clone of the live FM26 database.
pub struct SharedEntityPool {
    pub players: Arc<Vec<Entity>>,
    pub staff: Arc<Vec<Entity>>,
    pub clubs: Arc<Vec<Entity>>,
    pub player_index: Arc<SearchIndex>,
    pub staff_index: Arc<SearchIndex>,
    pub club_index: Arc<SearchIndex>,
    pub player_map: Arc<HashMap<EntityId, usize>>,
    pub staff_map: Arc<HashMap<EntityId, usize>>,
    pub club_map: Arc<HashMap<EntityId, usize>>,
}

impl SharedEntityPool {
    fn from_backend(backend: &dyn GameBackend) -> Self {
        let players = backend.list_entities_arc(EntityKind::Player).unwrap_or_default();
        let staff = backend.list_entities_arc(EntityKind::Staff).unwrap_or_default();
        let clubs = backend.list_entities_arc(EntityKind::Club).unwrap_or_default();
        let player_index = Arc::new(SearchIndex::build(&players));
        let staff_index = Arc::new(SearchIndex::build(&staff));
        let club_index = Arc::new(SearchIndex::build(&clubs));
        let player_map = Arc::new(players.iter().enumerate().map(|(i, e)| (e.id, i)).collect());
        let staff_map = Arc::new(staff.iter().enumerate().map(|(i, e)| (e.id, i)).collect());
        let club_map = Arc::new(clubs.iter().enumerate().map(|(i, e)| (e.id, i)).collect());
        Self {
            players,
            staff,
            clubs,
            player_index,
            staff_index,
            club_index,
            player_map,
            staff_map,
            club_map,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    BackendSwapped,
    Entities,
    EntityUpdated(EntityId),
    TargetLists,
    Freezes,
    Status,
}

#[derive(Clone)]
pub struct AppState {
    backend: Rc<RefCell<Arc<dyn GameBackend>>>,
    entity_pool: Rc<RefCell<SharedEntityPool>>,
    pub journal: Rc<RefCell<EditJournal>>,
    pub freezes: Rc<RefCell<FreezeManager>>,
    pub target_lists: Rc<RefCell<TargetListStore>>,
    pub active_save_fingerprint: Rc<RefCell<String>>,
    pub active_save_name: Rc<RefCell<Option<String>>>,
    pub detected_pid: Rc<RefCell<Option<u32>>>,
    pub status_label: gtk::Label,
    pub game_pill: gtk::Label,
    pub save_pill: gtk::Label,
    pub mode_pill: gtk::Label,
    pub freeze_pill: gtk::Label,
    pub window: Rc<RefCell<Option<gtk::Window>>>,
    refresh_hooks: Rc<RefCell<Vec<(Option<Vec<ChangeKind>>, Rc<dyn Fn()>)>>>,
    entity_refresh_hooks: Rc<RefCell<Vec<Rc<dyn Fn(EntityId)>>>>,
}

impl AppState {
    pub fn backend(&self) -> Arc<dyn GameBackend> {
        Arc::clone(&self.backend.borrow())
    }

    pub fn players(&self) -> Arc<Vec<Entity>> {
        Arc::clone(&self.entity_pool.borrow().players)
    }

    pub fn staff(&self) -> Arc<Vec<Entity>> {
        Arc::clone(&self.entity_pool.borrow().staff)
    }

    pub fn clubs(&self) -> Arc<Vec<Entity>> {
        Arc::clone(&self.entity_pool.borrow().clubs)
    }

    pub fn player_index(&self) -> Arc<SearchIndex> {
        Arc::clone(&self.entity_pool.borrow().player_index)
    }

    pub fn staff_index(&self) -> Arc<SearchIndex> {
        Arc::clone(&self.entity_pool.borrow().staff_index)
    }

    pub fn club_index(&self) -> Arc<SearchIndex> {
        Arc::clone(&self.entity_pool.borrow().club_index)
    }

    pub fn player_map(&self) -> Arc<HashMap<EntityId, usize>> {
        Arc::clone(&self.entity_pool.borrow().player_map)
    }

    pub fn staff_map(&self) -> Arc<HashMap<EntityId, usize>> {
        Arc::clone(&self.entity_pool.borrow().staff_map)
    }

    pub fn club_map(&self) -> Arc<HashMap<EntityId, usize>> {
        Arc::clone(&self.entity_pool.borrow().club_map)
    }

    pub fn rebuild_entity_pool(&self) {
        let new_pool = SharedEntityPool::from_backend(self.backend().as_ref());
        if matches!(
            self.backend().mode(),
            BackendMode::LiveReadWrite | BackendMode::LiveReadOnly
        ) {
            let current_fp = self.active_save_fingerprint.borrow().clone();
            if current_fp == "demo-save-v1" {
                *self.active_save_fingerprint.borrow_mut() = "live-fm26".into();
                if let Some(live_path) = fmeditor_core::freeze::default_live_freeze_path() {
                    if let Ok(loaded) = FreezeManager::load_persistent(&live_path, "live-fm26") {
                        let mut mgr = self.freezes.borrow_mut();
                        if mgr.rules.is_empty() {
                            *mgr = loaded;
                        } else {
                            for r in loaded.rules {
                                if r.uid.is_some() {
                                    mgr.add(r);
                                }
                            }
                            mgr.save_fingerprint = "live-fm26".into();
                        }
                    }
                }
            }
            let rebound = {
                let mut mgr = self.freezes.borrow_mut();
                let c1 = mgr.rebind_by_uid(&new_pool.players);
                let c2 = mgr.rebind_by_uid(&new_pool.staff);
                let c3 = mgr.rebind_by_uid(&new_pool.clubs);
                c1 || c2 || c3
            };
            if rebound {
                let _ = self.persist_freezes_safe();
            }
        }
        *self.entity_pool.borrow_mut() = new_pool;
        fmeditor_linux::memory::trim_heap();
    }

    pub fn refresh_pool_entity(&self, id: EntityId) {
        let Ok(updated) = self.backend().get_entity(id) else {
            return;
        };
        let mut pool = self.entity_pool.borrow_mut();
        match updated.kind {
            EntityKind::Player => {
                if let Some(&idx) = pool.player_map.get(&id) {
                    let list = Arc::make_mut(&mut pool.players);
                    let name_changed = list[idx].name != updated.name;
                    list[idx] = updated;
                    if name_changed {
                        pool.player_index = Arc::new(SearchIndex::build(&pool.players));
                    }
                }
            }
            EntityKind::Staff => {
                if let Some(&idx) = pool.staff_map.get(&id) {
                    let list = Arc::make_mut(&mut pool.staff);
                    let name_changed = list[idx].name != updated.name;
                    list[idx] = updated;
                    if name_changed {
                        pool.staff_index = Arc::new(SearchIndex::build(&pool.staff));
                    }
                }
            }
            EntityKind::Club => {
                if let Some(&idx) = pool.club_map.get(&id) {
                    let list = Arc::make_mut(&mut pool.clubs);
                    let name_changed = list[idx].name != updated.name;
                    list[idx] = updated;
                    if name_changed {
                        pool.club_index = Arc::new(SearchIndex::build(&pool.clubs));
                    }
                }
            }
        }
    }

    pub fn set_backend(&self, new_backend: Arc<dyn GameBackend>, message: &str) {
        *self.backend.borrow_mut() = new_backend;
        self.rebuild_entity_pool();
        self.notify_kind(ChangeKind::BackendSwapped, message);
    }

    pub fn on_refresh(&self, hook: impl Fn() + 'static) {
        self.refresh_hooks.borrow_mut().push((None, Rc::new(hook)));
    }

    pub fn on_refresh_kinds(&self, kinds: Vec<ChangeKind>, hook: impl Fn() + 'static) {
        self.refresh_hooks.borrow_mut().push((Some(kinds), Rc::new(hook)));
    }

    pub fn on_entity_updated(&self, hook: impl Fn(EntityId) + 'static) {
        self.entity_refresh_hooks.borrow_mut().push(Rc::new(hook));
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
        self.freeze_pill.set_text(&format!("{freeze_count} Freeze"));
        self.freeze_pill.remove_css_class("led-freeze");
        self.freeze_pill.remove_css_class("led-freeze-idle");
        self.freeze_pill.add_css_class(if freeze_count == 0 { "led-freeze-idle" } else { "led-freeze" });
    }

    pub fn notify_changed(&self, message: &str) {
        self.rebuild_entity_pool();
        self.notify_kind(ChangeKind::Entities, message);
    }

    pub fn notify_entity_updated(&self, id: EntityId, message: &str) {
        self.refresh_pool_entity(id);
        let hooks = self.entity_refresh_hooks.borrow().clone();
        for hook in hooks {
            hook(id);
        }
        self.notify_kind(ChangeKind::EntityUpdated(id), message);
    }

    pub fn notify_lists_changed(&self, message: &str) {
        self.notify_kind(ChangeKind::TargetLists, message);
    }

    pub fn save_target_lists(&self) -> Result<(), String> {
        let path = default_target_lists_path()
            .ok_or_else(|| "could not locate the target-list configuration directory".to_owned())?;
        self.target_lists.borrow().save(&path).map_err(|err| err.to_string())
    }

    pub fn commit_target_lists(&self, updated: TargetListStore, message: &str) -> Result<(), String> {
        let path = default_target_lists_path()
            .ok_or_else(|| "could not locate the target-list configuration directory".to_owned())?;
        updated.save(&path).map_err(|err| err.to_string())?;
        *self.target_lists.borrow_mut() = updated;
        self.notify_lists_changed(message);
        Ok(())
    }

    pub fn notify_kind(&self, kind: ChangeKind, message: &str) {
        self.status_label.set_text(message);
        self.update_connection_pills();
        let hooks: Vec<_> = self
            .refresh_hooks
            .borrow()
            .iter()
            .filter(|(filter, _)| match filter {
                None => true,
                Some(kinds) => kinds.contains(&kind),
            })
            .map(|(_, cb)| Rc::clone(cb))
            .collect();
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
        let is_live = matches!(
            self.backend().mode(),
            BackendMode::LiveReadWrite | BackendMode::LiveReadOnly
        );
        let mut mgr = self.freezes.borrow_mut();
        mgr.save_fingerprint = fp.clone();
        let err = mgr.save(&path).err().map(|e| format!("freeze save failed: {e}"));
        if is_live && fp != "live-fm26" {
            if let Some(live_path) = fmeditor_core::freeze::default_live_freeze_path() {
                let mut mirror = mgr.clone();
                mirror.save_fingerprint = "live-fm26".into();
                let _ = mirror.save(&live_path);
            }
        }
        err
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
        if enriched.len() == 1 {
            if let Some(id) = enriched.keys().next() {
                self.notify_entity_updated(*id, &msg);
            }
        } else {
            self.notify_changed(&msg);
        }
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
        if tx.len() == 1 {
            if let Some(id) = tx.keys().next() {
                self.notify_entity_updated(*id, &msg);
            } else {
                self.notify_changed(&msg);
            }
        } else {
            self.notify_changed(&msg);
        }
        Ok(msg)
    }
}

struct FreezeTick {
    backend: Arc<dyn GameBackend>,
    rules: Vec<FreezeRule>,
}

fn start_freeze_worker() -> std::io::Result<async_channel::Sender<FreezeTick>> {
    let (sender, receiver) = async_channel::bounded::<FreezeTick>(1);
    std::thread::Builder::new()
        .name("fmeditor-freeze".into())
        .spawn(move || {
            while let Ok(tick) = receiver.recv_blocking() {
                if !matches!(tick.backend.mode(), BackendMode::Demo | BackendMode::LiveReadWrite) {
                    continue;
                }
                if tick.rules.is_empty() {
                    continue;
                }
                let restored = tick.backend.enforce_freezes(&tick.rules);
                if restored > 0 {
                    tracing::debug!(restored, "re-applied drifted frozen entities");
                }
            }
        })?;
    Ok(sender)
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
        "Demo database loaded — 12 clubs, 180 players, 45 staff",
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
    let freeze_pill = gtk::Label::new(Some("0 Freeze"));
    freeze_pill.add_css_class("led-pill");
    freeze_pill.add_css_class("led-freeze-idle");

    let initial_backend: Arc<dyn GameBackend> = Arc::new(MockFm26Backend::new());
    let initial_pool = SharedEntityPool::from_backend(initial_backend.as_ref());
    let target_lists = default_target_lists_path()
        .and_then(|path| match TargetListStore::load(&path) {
            Ok(store) => Some(store),
            Err(error) => {
                tracing::error!(%error, "could not load saved target lists");
                None
            }
        })
        .unwrap_or_default();
    let state = AppState {
        backend: Rc::new(RefCell::new(initial_backend)),
        entity_pool: Rc::new(RefCell::new(initial_pool)),
        journal: Rc::new(RefCell::new(journal)),
        freezes: Rc::new(RefCell::new(freezes)),
        target_lists: Rc::new(RefCell::new(target_lists)),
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
        entity_refresh_hooks: Rc::new(RefCell::new(Vec::new())),
    };

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("FMEditor 26")
        .default_width(1320)
        .default_height(840)
        .build();
    *state.window.borrow_mut() = Some(window.clone().upcast());

    // Keyboard shortcuts: Ctrl+Z / Ctrl+Shift+Z
    let undo_action = gtk::gio::SimpleAction::new("undo", None);
    let undo_state = state.clone();
    undo_action.connect_activate(move |_, _| {
        if let Err(err) = undo_state.apply_history(false) {
            undo_state.status_label.set_text(&format!("Error: {err}"));
        }
    });
    app.add_action(&undo_action);
    app.set_accels_for_action("app.undo", &["<Control>z"]);

    let redo_action = gtk::gio::SimpleAction::new("redo", None);
    let redo_state = state.clone();
    redo_action.connect_activate(move |_, _| {
        if let Err(err) = redo_state.apply_history(true) {
            redo_state.status_label.set_text(&format!("Error: {err}"));
        }
    });
    app.add_action(&redo_action);
    app.set_accels_for_action("app.redo", &["<Control><Shift>z"]);

    // Header scoreboard bar
    let header = adw::HeaderBar::new();
    let brand = gtk::Label::new(Some("FMEditor 26"));
    brand.add_css_class("retro-brand");
    header.set_title_widget(Some(&brand));

    let undo_btn = gtk::Button::with_label("Undo");
    let redo_btn = gtk::Button::with_label("Redo");
    let us = state.clone();
    undo_btn.connect_clicked(move |_| {
        if let Err(err) = us.apply_history(false) {
            us.status_label.set_text(&format!("Error: {err}"));
        }
    });
    let rs = state.clone();
    redo_btn.connect_clicked(move |_| {
        if let Err(err) = rs.apply_history(true) {
            rs.status_label.set_text(&format!("Error: {err}"));
        }
    });
    let sidebar_btn = gtk::ToggleButton::with_label("☰");
    sidebar_btn.set_active(true);
    sidebar_btn.set_tooltip_text(Some("Hide / show left navigation sidebar (Ctrl+B)"));
    header.pack_start(&sidebar_btn);
    header.pack_start(&undo_btn);
    header.pack_start(&redo_btn);

    freeze_pill.set_margin_end(4);
    game_pill.set_margin_end(4);
    save_pill.set_margin_end(4);
    header.pack_end(&mode_pill);
    header.pack_end(&freeze_pill);
    header.pack_end(&save_pill);
    header.pack_end(&game_pill);

    // Freeze drift checks run off the GTK thread; only the latest snapshot is queued.
    let backend_cell = Rc::clone(&state.backend);
    let manager = Rc::clone(&state.freezes);
    let freeze_pill_timer = freeze_pill.clone();
    let freeze_sender = match start_freeze_worker() {
        Ok(sender) => Some(sender),
        Err(error) => {
            tracing::error!(%error, "could not start freeze worker");
            status_label.set_text(&format!("Could not start freeze worker: {error}"));
            None
        }
    };
    glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
        let backend = Arc::clone(&backend_cell.borrow());
        let rules = manager.borrow().rules.clone();
        freeze_pill_timer.set_text(&format!("{} Freeze", rules.len()));
        if rules.is_empty() {
            freeze_pill_timer.remove_css_class("led-freeze");
            freeze_pill_timer.add_css_class("led-freeze-idle");
        } else {
            freeze_pill_timer.remove_css_class("led-freeze-idle");
            freeze_pill_timer.add_css_class("led-freeze");
        }
        if let Some(sender) = &freeze_sender {
            let tick = FreezeTick { backend, rules };
            match sender.try_send(tick) {
                Ok(()) | Err(async_channel::TrySendError::Full(_)) => {}
                Err(async_channel::TrySendError::Closed(_)) => {
                    tracing::error!("freeze worker stopped; freeze checks are disabled");
                    return glib::ControlFlow::Break;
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
    split.set_show_content(true);

    let split_toggle = split.clone();
    sidebar_btn.connect_toggled(move |btn| {
        let show = btn.is_active();
        split_toggle.set_collapsed(!show);
        split_toggle.set_show_content(true);
    });

    let toggle_sidebar_action = gtk::gio::SimpleAction::new("toggle_sidebar", None);
    let sb_btn_action = sidebar_btn.clone();
    toggle_sidebar_action.connect_activate(move |_, _| {
        sb_btn_action.set_active(!sb_btn_action.is_active());
    });
    app.add_action(&toggle_sidebar_action);
    app.set_accels_for_action("app.toggle_sidebar", &["<Control>b"]);

    // Retro footer status bar
    let statusbar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    statusbar.add_css_class("retro-statusbar");
    statusbar.append(&status_label);
    let ram_pill = gtk::Label::new(Some(&format_ram_usage()));
    ram_pill.add_css_class("chip");
    ram_pill.add_css_class("chip-gold");
    ram_pill.set_tooltip_text(Some("Live resident RAM (VmRSS) used by FMEditor from /proc/self/statm"));
    ram_pill.set_halign(gtk::Align::End);
    ram_pill.set_hexpand(true);
    let hint = gtk::Label::new(Some("CTRL+Z UNDO  •  CTRL+SHIFT+Z REDO"));
    hint.set_halign(gtk::Align::End);
    statusbar.append(&ram_pill);
    statusbar.append(&hint);

    let ram_pill_timer = ram_pill.clone();
    glib::timeout_add_seconds_local(2, move || {
        ram_pill_timer.set_text(&format_ram_usage());
        glib::ControlFlow::Continue
    });

    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.append(&header);
    root.append(&split);
    root.append(&statusbar);
    window.set_content(Some(&root));
    window.present();

    // Optional Auto-Attach on Launch (configured on Dashboard)
    if fmeditor_core::settings::AppSettings::load_default().auto_attach_on_launch {
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let candidates = fmeditor_linux::discovery::scan_processes();
            let chosen = candidates.into_iter().find(|c| c.module_base.is_some());
            let result = match chosen {
                Some(cand) => {
                    let pid = cand.pid;
                    fmeditor_linux::fm26_live::Fm26LiveBackend::attach(cand, true)
                        .map(|be| (pid, be))
                }
                None => Err(anyhow::anyhow!("no running FM26 process with game_plugin.dll")),
            };
            let _ = tx.send_blocking(result);
        });
        let st_aa = state.clone();
        glib::spawn_future_local(async move {
            if let Ok(Ok((pid, backend))) = rx.recv().await {
                *st_aa.detected_pid.borrow_mut() = Some(pid);
                let msg = format!(
                    "Auto-attached to FM26 PID {pid} ({} players, {} clubs, {} staff).",
                    backend.entity_count(fmeditor_core::EntityKind::Player),
                    backend.entity_count(fmeditor_core::EntityKind::Club),
                    backend.entity_count(fmeditor_core::EntityKind::Staff),
                );
                st_aa.set_backend(Arc::new(backend), &msg);
            }
        });
    }
}

fn format_ram_usage() -> String {
    let rss_pages = std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split_whitespace().nth(1)?.parse::<u64>().ok())
        .unwrap_or(0);
    let mb = (rss_pages * 4096) as f64 / (1024.0 * 1024.0);
    format!("RAM {mb:.1} MB")
}
