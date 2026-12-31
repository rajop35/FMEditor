mod views;
mod widgets;

use adw::prelude::*;
use fmeditor_core::{
    backend::BackendMode,
    diag_log::DiagLog,
    freeze::{FreezeManager, FreezeRule},
    journal::{default_journal_path, EditJournal, FieldChange, JournalBatch},
    leagues::{available_leagues, entity_league, has_live_leagues, is_first_division_club, league_first_division_cap},
    mock::MockFm26Backend,
    model::{Entity, EntityId, EntityKind, FieldPath, FieldValue},
    search::SearchIndex,
    target_list::{default_target_lists_path, TargetList, TargetListStore},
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
    /// Pre-indexed league/club/CA lookups built ONCE per attach so switching leagues takes <1ms.
    pub players_live_mode: bool,
    pub leagues: Arc<Vec<String>>,
    pub draft_leagues: Arc<Vec<String>>,
    pub players_sorted_idx: Arc<Vec<usize>>,
    pub players_by_league: Arc<HashMap<String, Vec<usize>>>,
    pub clubs_by_league_ranked: Arc<HashMap<String, Vec<String>>>,
    pub all_clubs_ranked: Arc<Vec<String>>,
    pub club_entities_by_league: Arc<HashMap<String, Vec<usize>>>,
    pub staff_by_club_ci: Arc<HashMap<String, Vec<usize>>>,
    pub staff_club_counts: Arc<HashMap<String, usize>>,
    /// Edited/frozen entities stored out-of-band so UI refreshes never clone the 120k+ vector.
    pub entity_overrides: HashMap<EntityId, Entity>,
}

impl SharedEntityPool {
    fn from_backend(backend: &dyn GameBackend) -> Self {
        let players = backend.list_entities_arc(EntityKind::Player).unwrap_or_default();
        let staff = backend.list_entities_arc(EntityKind::Staff).unwrap_or_default();
        let clubs = backend.list_entities_arc(EntityKind::Club).unwrap_or_default();
        let player_index = Arc::new(SearchIndex::build(&players));
        let staff_index = Arc::new(SearchIndex::build(&staff));
        let club_index = Arc::new(SearchIndex::build(&clubs));
        let player_map: HashMap<EntityId, usize> =
            players.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
        let staff_map: HashMap<EntityId, usize> =
            staff.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
        let club_map: HashMap<EntityId, usize> =
            clubs.iter().enumerate().map(|(i, e)| (e.id, i)).collect();

        // Pre-sort players by (CA desc, PA desc) ONCE.
        let mut players_sorted_idx: Vec<usize> = (0..players.len()).collect();
        players_sorted_idx.sort_by(|&a, &b| {
            let ca_b = players[b].field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
            let ca_a = players[a].field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
            ca_b.total_cmp(&ca_a).then_with(|| {
                let pa_b = players[b].field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let pa_a = players[a].field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0);
                pa_b.total_cmp(&pa_a)
            })
        });

        let players_live_mode = has_live_leagues(&players);
        let leagues = available_leagues(&players);
        let draft_leagues: Vec<String> = if has_live_leagues(&clubs) {
            available_leagues(&clubs)
        } else {
            leagues.clone()
        }
        .into_iter()
        .filter(|l| l != "Other Clubs")
        .collect();

        // Partition pre-sorted player indices by league + track top-5 CAs per club cleanly (zero Vec allocs).
        let mut players_by_league: HashMap<String, Vec<usize>> = HashMap::with_capacity(leagues.len().max(16));
        let mut per_league_club_cas: HashMap<String, HashMap<String, [f64; 5]>> = HashMap::new();
        let mut all_club_cas: HashMap<String, [f64; 5]> = HashMap::new();

        #[inline]
        fn push_top5(slot: &mut [f64; 5], ca: f64) {
            if let Some((min_idx, min_val)) = slot.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)) {
                if ca > *min_val {
                    slot[min_idx] = ca;
                }
            }
        }

        for &idx in &players_sorted_idx {
            let p = &players[idx];
            let lg = entity_league(p);
            if !lg.is_empty() && lg != "Other Clubs" {
                players_by_league.entry(lg.to_owned()).or_default().push(idx);
            }
            if let Some(FieldValue::String(cname)) = p.field("club_name") {
                if !cname.is_empty() && (players_live_mode || is_first_division_club(cname)) {
                    let ca = p.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
                    let entry = all_club_cas.entry(cname.clone()).or_insert([0.0; 5]);
                    push_top5(entry, ca);
                    if !lg.is_empty() {
                        let lmap = per_league_club_cas.entry(lg.to_owned()).or_default();
                        let centry = lmap.entry(cname.clone()).or_insert([0.0; 5]);
                        push_top5(centry, ca);
                    }
                }
            }
        }

        let rank_clubs = |map: HashMap<String, [f64; 5]>, limit: Option<usize>| -> Vec<String> {
            let mut ranked: Vec<(String, f64)> = map
                .into_iter()
                .map(|(cname, top5)| (cname, top5.iter().sum()))
                .collect();
            ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            if let Some(cap) = limit {
                ranked.truncate(cap);
            }
            ranked.into_iter().map(|(n, _)| n).collect()
        };

        let all_clubs_ranked = rank_clubs(all_club_cas, Some(120));
        let mut clubs_by_league_ranked: HashMap<String, Vec<String>> = HashMap::with_capacity(per_league_club_cas.len());
        for (lg, cmap) in per_league_club_cas {
            let cap = if players_live_mode {
                None
            } else {
                league_first_division_cap(&lg)
            };
            clubs_by_league_ranked.insert(lg, rank_clubs(cmap, cap));
        }

        // Pre-index club entities by league sorted by reputation/balance descending.
        let clubs_live_mode = has_live_leagues(&clubs);
        let mut club_entities_by_league: HashMap<String, Vec<usize>> = HashMap::new();
        for (idx, club) in clubs.iter().enumerate() {
            if club.name.trim().is_empty() {
                continue;
            }
            if !clubs_live_mode && !is_first_division_club(&club.name) {
                continue;
            }
            let lg = entity_league(club);
            if !lg.is_empty() && lg != "Other Clubs" {
                club_entities_by_league.entry(lg.to_owned()).or_default().push(idx);
            }
        }
        for (lg, list) in &mut club_entities_by_league {
            list.sort_by(|&a, &b| {
                let rep_b = clubs[b].field("reputation").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let rep_a = clubs[a].field("reputation").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let bal_b = clubs[b].field("finances.balance").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let bal_a = clubs[a].field("finances.balance").and_then(FieldValue::as_f64).unwrap_or(0.0);
                rep_b
                    .total_cmp(&rep_a)
                    .then_with(|| bal_b.total_cmp(&bal_a))
                    .then_with(|| clubs[a].name.cmp(&clubs[b].name))
            });
            if !clubs_live_mode {
                if let Some(cap) = league_first_division_cap(lg) {
                    list.truncate(cap);
                }
            }
        }

        // Pre-index staff by lowercased club name sorted by CA/PA desc.
        let mut staff_by_club_ci: HashMap<String, Vec<usize>> = HashMap::new();
        let mut staff_club_counts: HashMap<String, usize> = HashMap::new();
        for (idx, s) in staff.iter().enumerate() {
            if let Some(FieldValue::String(cn)) = s.field("club_name") {
                let t = cn.trim();
                if !t.is_empty() {
                    *staff_club_counts.entry(t.to_owned()).or_insert(0) += 1;
                    staff_by_club_ci.entry(t.to_ascii_lowercase()).or_default().push(idx);
                }
            }
        }
        for list in staff_by_club_ci.values_mut() {
            list.sort_by(|&a, &b| {
                let ca_b = staff[b].field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let ca_a = staff[a].field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let pa_b = staff[b].field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let pa_a = staff[a].field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0);
                ca_b.total_cmp(&ca_a)
                    .then_with(|| pa_b.total_cmp(&pa_a))
                    .then_with(|| staff[a].name.cmp(&staff[b].name))
            });
        }

        Self {
            players,
            staff,
            clubs,
            player_index,
            staff_index,
            club_index,
            player_map: Arc::new(player_map),
            staff_map: Arc::new(staff_map),
            club_map: Arc::new(club_map),
            players_live_mode,
            leagues: Arc::new(leagues),
            draft_leagues: Arc::new(draft_leagues),
            players_sorted_idx: Arc::new(players_sorted_idx),
            players_by_league: Arc::new(players_by_league),
            clubs_by_league_ranked: Arc::new(clubs_by_league_ranked),
            all_clubs_ranked: Arc::new(all_clubs_ranked),
            club_entities_by_league: Arc::new(club_entities_by_league),
            staff_by_club_ci: Arc::new(staff_by_club_ci),
            staff_club_counts: Arc::new(staff_club_counts),
            entity_overrides: HashMap::new(),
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
    Journal,
    Status,
}

#[derive(Clone)]
pub struct AppState {
    backend: Rc<RefCell<Arc<dyn GameBackend>>>,
    entity_pool: Rc<RefCell<SharedEntityPool>>,
    pub diag_log: DiagLog,
    pub journal: Rc<RefCell<EditJournal>>,
    pub freezes: Rc<RefCell<FreezeManager>>,
    /// Immutable snapshot shared with the 500ms freeze worker so background ticks NEVER
    /// deep-clone tens of thousands of `FreezeRule` structs on the GTK main thread.
    freeze_snapshot: Rc<RefCell<Arc<Vec<FreezeRule>>>>,
    freeze_save_tx: async_channel::Sender<(std::path::PathBuf, String, Arc<Vec<FreezeRule>>)>,
    pub target_lists: Rc<RefCell<TargetListStore>>,
    list_save_tx: async_channel::Sender<(std::path::PathBuf, TargetListStore)>,
    resync_in_flight: Rc<std::cell::Cell<bool>>,
    last_resync_epoch: Rc<std::cell::Cell<u64>>,
    pub active_save_fingerprint: Rc<RefCell<String>>,
    pub active_save_name: Rc<RefCell<Option<String>>>,
    pub detected_pid: Rc<RefCell<Option<u32>>>,
    pub allow_experimental_writes: Rc<std::cell::Cell<bool>>,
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

    pub fn entities_of(&self, kind: EntityKind) -> Arc<Vec<Entity>> {
        match kind {
            EntityKind::Player => self.players(),
            EntityKind::Staff => self.staff(),
            EntityKind::Club => self.clubs(),
        }
    }

    pub fn leagues(&self) -> Arc<Vec<String>> {
        Arc::clone(&self.entity_pool.borrow().leagues)
    }

    pub fn draft_leagues(&self) -> Arc<Vec<String>> {
        Arc::clone(&self.entity_pool.borrow().draft_leagues)
    }

    pub fn players_sorted_idx(&self) -> Arc<Vec<usize>> {
        Arc::clone(&self.entity_pool.borrow().players_sorted_idx)
    }

    pub fn players_by_league(&self) -> Arc<HashMap<String, Vec<usize>>> {
        Arc::clone(&self.entity_pool.borrow().players_by_league)
    }

    pub fn clubs_by_league_ranked(&self) -> Arc<HashMap<String, Vec<String>>> {
        Arc::clone(&self.entity_pool.borrow().clubs_by_league_ranked)
    }

    pub fn all_clubs_ranked(&self) -> Arc<Vec<String>> {
        Arc::clone(&self.entity_pool.borrow().all_clubs_ranked)
    }

    pub fn club_entities_by_league(&self) -> Arc<HashMap<String, Vec<usize>>> {
        Arc::clone(&self.entity_pool.borrow().club_entities_by_league)
    }

    pub fn staff_by_club_ci(&self) -> Arc<HashMap<String, Vec<usize>>> {
        Arc::clone(&self.entity_pool.borrow().staff_by_club_ci)
    }

    pub fn staff_club_counts(&self) -> Arc<HashMap<String, usize>> {
        Arc::clone(&self.entity_pool.borrow().staff_club_counts)
    }

    pub fn players_live_mode(&self) -> bool {
        self.entity_pool.borrow().players_live_mode
    }

    pub fn entity_cached(&self, id: EntityId) -> Option<Entity> {
        let pool = self.entity_pool.borrow();
        if let Some(overridden) = pool.entity_overrides.get(&id) {
            return Some(overridden.clone());
        }
        if let Some(&idx) = pool.player_map.get(&id) {
            return pool.players.get(idx).cloned();
        }
        if let Some(&idx) = pool.staff_map.get(&id) {
            return pool.staff.get(idx).cloned();
        }
        if let Some(&idx) = pool.club_map.get(&id) {
            return pool.clubs.get(idx).cloned();
        }
        None
    }

    pub fn resolve_list_entities(&self, list: &TargetList) -> Vec<Entity> {
        let Some(kind) = list.kind else {
            return Vec::new();
        };
        let base = self.entities_of(kind);
        let matched = list.resolve(&base);
        let backend = self.backend();
        let pool = self.entity_pool.borrow();
        matched
            .into_iter()
            .map(|e| {
                if let Some(ov) = pool.entity_overrides.get(&e.id) {
                    ov.clone()
                } else if let Ok(fresh) = backend.get_entity(e.id) {
                    fresh
                } else {
                    e.clone()
                }
            })
            .collect()
    }

    pub fn rebuild_entity_pool(&self) {
        let new_pool = SharedEntityPool::from_backend(self.backend().as_ref());
        if matches!(
            self.backend().mode(),
            BackendMode::LiveReadWrite | BackendMode::LiveReadOnly
        ) {
            let current_fp = self.active_save_fingerprint.borrow().clone();
            let pruned = if current_fp == "demo-save-v1" {
                // Switching from Demo into Live FM26: NEVER carry Demo freeze rules forward into live memory.
                *self.active_save_fingerprint.borrow_mut() = "live-fm26".into();
                let mut loaded_live = fmeditor_core::freeze::default_live_freeze_path()
                    .and_then(|live_path| FreezeManager::load_persistent(&live_path, "live-fm26").ok())
                    .unwrap_or_else(|| FreezeManager {
                        save_fingerprint: "live-fm26".into(),
                        rules: Vec::new(),
                    });
                let count = loaded_live.retain_live_uid_rules();
                *self.freezes.borrow_mut() = loaded_live;
                count
            } else {
                self.freezes.borrow_mut().retain_live_uid_rules()
            };
            if pruned > 0 {
                self.diag_log.info(
                    "Freeze",
                    format!("Pruned {pruned} legacy/unbound freeze rule(s) missing a live UID to protect FM26."),
                );
            }
            let rebound = {
                let mut mgr = self.freezes.borrow_mut();
                let c1 = mgr.rebind_by_uid(&new_pool.players);
                let c2 = mgr.rebind_by_uid(&new_pool.staff);
                let c3 = mgr.rebind_by_uid(&new_pool.clubs);
                c1 || c2 || c3
            };
            self.refresh_freeze_snapshot();
            if rebound || pruned > 0 {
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
        pool.entity_overrides.insert(id, updated);
    }

    pub fn set_backend(&self, new_backend: Arc<dyn GameBackend>, message: &str) {
        let is_rw = new_backend.mode() == BackendMode::LiveReadWrite;
        *self.backend.borrow_mut() = new_backend;
        self.rebuild_entity_pool();
        self.notify_kind(ChangeKind::BackendSwapped, message);
        self.diag_log.ok("Game Link", message);

        // Save Guard: On Live R/W attach, snapshot the newest header-verified .fm save in a rolling 5-copy folder.
        if is_rw {
            let log_sg = self.diag_log.clone();
            let status_sg = self.status_label.clone();
            let (tx, rx) = async_channel::bounded::<Option<String>>(1);
            std::thread::spawn(move || {
                let saves = fmeditor_linux::saves::discover_fm26_saves(&[]);
                if let Some(newest) = saves.first() {
                    if !newest.is_valid {
                        log_sg.warn(
                            "Save Guard",
                            format!("Skipped corrupt/truncated newest save '{}' (missing FMF tail index)", newest.name),
                            "Do not overwrite your healthy backup with this file; load an older verified save on the Dashboard.",
                        );
                    }
                }
                let outcome = match saves.into_iter().find(|s| s.is_valid) {
                    Some(save) => match fmeditor_linux::saves::auto_guard_backup(&save) {
                        Ok(Some(dest)) => Some(format!(
                            "Save Guard: Backed up '{}' to {}",
                            save.name,
                            dest.display()
                        )),
                        Ok(None) => None,
                        Err(err) => {
                            log_sg.warn(
                                "Save Guard",
                                format!("Could not auto-backup '{}': {err}", save.name),
                                "Make a manual Backup on the Dashboard before heavy edits.",
                            );
                            None
                        }
                    },
                    None => {
                        log_sg.info(
                            "Save Guard",
                            "No valid local .fm save found yet in standard Proton/Wine paths; automatic save backup skipped",
                        );
                        None
                    }
                };
                if let Some(ref msg) = outcome {
                    log_sg.ok("Save Guard", msg);
                }
                let _ = tx.send_blocking(outcome);
            });
            glib::spawn_future_local(async move {
                if let Ok(Some(msg)) = rx.recv().await {
                    status_sg.set_text(&msg);
                }
            });
        }
    }

    pub fn trigger_resync(&self) {
        if self.resync_in_flight.get() {
            return;
        }
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if now_secs.saturating_sub(self.last_resync_epoch.get()) < 5 {
            return;
        }
        self.last_resync_epoch.set(now_secs);
        self.resync_in_flight.set(true);
        let read_write = self.backend().mode() == BackendMode::LiveReadWrite;
        let log = self.diag_log.clone();
        log.info(
            "Game Link",
            "Re-scanning Football Manager memory to refresh live entity pointers safely…",
        );

        let (tx, rx) = async_channel::bounded(1);
        let log_bg = log.clone();
        std::thread::spawn(move || {
            let candidates = fmeditor_linux::discovery::scan_processes();
            let chosen = candidates.into_iter().find(|c| c.module_base.is_some());
            let result = match chosen {
                Some(cand) => {
                    let pid = cand.pid;
                    let game_label = cand
                        .game_version
                        .map(|g| g.short_label())
                        .unwrap_or("FM");
                    fmeditor_linux::fm26_live::LiveFmBackend::attach_with_log(
                        cand,
                        read_write,
                        Some(log_bg),
                    )
                    .map(|be| (pid, game_label, be))
                }
                None => Err(anyhow::anyhow!("no running FM24 / FM26 / FM27 process with a mapped game module")),
            };
            let _ = tx.send_blocking(result);
        });

        let st = self.clone();
        glib::spawn_future_local(async move {
            match rx.recv().await {
                Ok(Ok((pid, game_label, backend))) => {
                    *st.detected_pid.borrow_mut() = Some(pid);
                    let msg = format!(
                        "Re-synced {game_label} PID {pid} ({} players, {} clubs, {} staff) — Freeze protection active.",
                        backend.entity_count(EntityKind::Player),
                        backend.entity_count(EntityKind::Club),
                        backend.entity_count(EntityKind::Staff),
                    );
                    st.set_backend(Arc::new(backend), &msg);
                }
                Ok(Err(err)) => {
                    st.diag_log.warn(
                        "Game Link",
                        format!("Auto re-sync skipped: {err}"),
                        "Ensure a career save is loaded inside FM26, then click Re-sync Game Memory in Logs or Dashboard.",
                    );
                }
                Err(_) => {}
            }
            st.resync_in_flight.set(false);
        });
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
        let snapshot = self.target_lists.borrow().clone();
        if let Err(err) = self.list_save_tx.try_send((path.clone(), snapshot.clone())) {
            match err {
                async_channel::TrySendError::Full(_) => {
                    snapshot.save(&path).map_err(|e| e.to_string())?;
                }
                async_channel::TrySendError::Closed(_) => {
                    snapshot.save(&path).map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(())
    }

    pub fn commit_target_lists(&self, updated: TargetListStore, message: &str) -> Result<(), String> {
        let path = default_target_lists_path()
            .ok_or_else(|| "could not locate the target-list configuration directory".to_owned())?;
        *self.target_lists.borrow_mut() = updated.clone();
        if let Err(err) = self.list_save_tx.try_send((path.clone(), updated.clone())) {
            match err {
                async_channel::TrySendError::Full(_) | async_channel::TrySendError::Closed(_) => {
                    updated.save(&path).map_err(|e| e.to_string())?;
                }
            }
        }
        self.diag_log.info("Lists", message);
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

    /// Rebuilds the shared `Arc<Vec<FreezeRule>>` snapshot read by the 500ms freeze timer.
    pub fn refresh_freeze_snapshot(&self) -> Arc<Vec<FreezeRule>> {
        let snap = Arc::new(self.freezes.borrow().rules.clone());
        *self.freeze_snapshot.borrow_mut() = Arc::clone(&snap);
        snap
    }

    pub fn persist_freezes_safe(&self) -> Option<String> {
        let fp = self.active_save_fingerprint.borrow().clone();
        let path = fmeditor_core::freeze::default_freeze_path(&fp)?;
        let snap = {
            let mut mgr = self.freezes.borrow_mut();
            mgr.save_fingerprint = fp.clone();
            Arc::new(mgr.rules.clone())
        };
        *self.freeze_snapshot.borrow_mut() = Arc::clone(&snap);
        // Serialize and write off the GTK main thread (coalesced so rapid edits only write once).
        if let Err(err) = self.freeze_save_tx.try_send((path.clone(), fp.clone(), Arc::clone(&snap))) {
            match err {
                async_channel::TrySendError::Full(_) => {
                    let msg = "freeze background writer busy — latest snapshot will retry on next change".to_owned();
                    return Some(msg);
                }
                async_channel::TrySendError::Closed(_) => {
                    let mgr = FreezeManager {
                        save_fingerprint: fp,
                        rules: (*snap).clone(),
                    };
                    return mgr.save(&path).err().map(|e| format!("freeze save failed: {e}"));
                }
            }
        }
        None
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
        if let Err(err) = backend.apply_batch(&enriched) {
            let msg = err.to_string();
            self.diag_log.error(
                "Writes",
                format!("'{label}' rejected: {msg}"),
                "If pointers shifted after a save/load, wait 2s for auto-resync or click Re-sync Game Memory in Logs.",
            );
            return Err(msg);
        }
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
        self.diag_log.ok("Writes", &msg);
        if enriched.len() == 1 {
            if let Some(id) = enriched.keys().next() {
                self.notify_entity_updated(*id, &msg);
            }
        } else {
            for &id in enriched.keys() {
                self.refresh_pool_entity(id);
            }
            fmeditor_linux::memory::trim_heap();
            self.notify_kind(ChangeKind::Entities, &msg);
        }
        Ok(count)
    }

    pub fn sync_freezes(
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
    rules: Arc<Vec<FreezeRule>>,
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
        .application_id("io.github.rajop35.FMEditor")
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
        if let Ok(mut loaded) = FreezeManager::load(&fp_path, "demo-save-v1") {
            // Never load leaked live-tagged (0x1000_0000+) rules stored under an older version's demo file.
            loaded.rules.retain(|r| r.entity_id.0 < 0x1000_0000);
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
    let diag_log = DiagLog::new();
    diag_log.info(
        "Session",
        concat!("Started FMEditor 26 v", env!("CARGO_PKG_VERSION"), " (Save Guard & UID-verified writes enabled)"),
    );
    let (list_save_tx, list_save_rx) = async_channel::bounded::<(std::path::PathBuf, TargetListStore)>(32);
    {
        let log_writer = diag_log.clone();
        std::thread::Builder::new()
            .name("fmeditor-list-save".into())
            .spawn(move || {
                while let Ok((path, store)) = list_save_rx.recv_blocking() {
                    // Drain queued intermediate snapshots so only the newest list state hits disk.
                    let mut latest = (path, store);
                    while let Ok(newer) = list_save_rx.try_recv() {
                        latest = newer;
                    }
                    if let Err(err) = latest.1.save(&latest.0) {
                        log_writer.error(
                            "Lists",
                            format!("Failed to persist Saved Target Lists: {err}"),
                            "Check write permissions under ~/.config/fmeditor.",
                        );
                    }
                }
            })
            .ok();
    }

    let (freeze_save_tx, freeze_save_rx) =
        async_channel::bounded::<(std::path::PathBuf, String, Arc<Vec<FreezeRule>>)>(16);
    {
        let log_writer = diag_log.clone();
        std::thread::Builder::new()
            .name("fmeditor-freeze-save".into())
            .spawn(move || {
                while let Ok(item) = freeze_save_rx.recv_blocking() {
                    let mut latest = item;
                    // Drain intermediate snapshots so rapid template applies only serialize TOML once.
                    while let Ok(newer) = freeze_save_rx.try_recv() {
                        latest = newer;
                    }
                    let (path, fp, rules) = latest;
                    let mgr = FreezeManager {
                        save_fingerprint: fp,
                        rules: (*rules).clone(),
                    };
                    if let Err(err) = mgr.save(&path) {
                        log_writer.error(
                            "Freeze",
                            format!("Failed to persist freeze rules to {}: {err}", path.display()),
                            "Check disk space and write permissions under ~/.local/share/fmeditor/freezes.",
                        );
                    }
                }
            })
            .ok();
    }
    let initial_freeze_snapshot = Arc::new(freezes.rules.clone());

    let target_lists = default_target_lists_path()
        .and_then(|path| match TargetListStore::load(&path) {
            Ok(store) => Some(store),
            Err(error) => {
                tracing::error!(%error, "could not load saved target lists");
                diag_log.warn(
                    "Lists",
                    format!("Could not load saved target lists cleanly: {error}"),
                    "Starting with empty lists; new lists will be written safely.",
                );
                None
            }
        })
        .unwrap_or_default();
    let state = AppState {
        backend: Rc::new(RefCell::new(initial_backend)),
        entity_pool: Rc::new(RefCell::new(initial_pool)),
        diag_log: diag_log.clone(),
        journal: Rc::new(RefCell::new(journal)),
        freezes: Rc::new(RefCell::new(freezes)),
        freeze_snapshot: Rc::new(RefCell::new(initial_freeze_snapshot)),
        freeze_save_tx,
        target_lists: Rc::new(RefCell::new(target_lists)),
        list_save_tx,
        resync_in_flight: Rc::new(std::cell::Cell::new(false)),
        last_resync_epoch: Rc::new(std::cell::Cell::new(0)),
        active_save_fingerprint: Rc::new(RefCell::new("demo-save-v1".into())),
        active_save_name: Rc::new(RefCell::new(None)),
        detected_pid: Rc::new(RefCell::new(None)),
        allow_experimental_writes: Rc::new(std::cell::Cell::new(false)),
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
        .title("FMEditor")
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

    // Freeze drift checks run off the GTK thread; only the latest Arc snapshot is queued.
    let backend_cell = Rc::clone(&state.backend);
    let freeze_snap_cell = Rc::clone(&state.freeze_snapshot);
    let freeze_pill_timer = freeze_pill.clone();
    let freeze_sender = match start_freeze_worker() {
        Ok(sender) => Some(sender),
        Err(error) => {
            tracing::error!(%error, "could not start freeze worker");
            status_label.set_text(&format!("Could not start freeze worker: {error}"));
            None
        }
    };
    let st_timer = state.clone();
    glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
        let backend = Arc::clone(&backend_cell.borrow());
        let rules = Arc::clone(&freeze_snap_cell.borrow());
        if backend.needs_resync() {
            freeze_pill_timer.set_text(&format!("{} Pause (Re-sync)", rules.len()));
            st_timer.trigger_resync();
            return glib::ControlFlow::Continue;
        }
        if backend.is_saving_paused() {
            freeze_pill_timer.set_text(&format!("{} Pause (FM Saving)", rules.len()));
        } else {
            freeze_pill_timer.set_text(&format!("{} Freeze", rules.len()));
        }
        if rules.is_empty() {
            freeze_pill_timer.remove_css_class("led-freeze");
            freeze_pill_timer.add_css_class("led-freeze-idle");
            return glib::ControlFlow::Continue;
        }
        freeze_pill_timer.remove_css_class("led-freeze-idle");
        freeze_pill_timer.add_css_class("led-freeze");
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
    let hint = gtk::Label::new(Some("CTRL+B SIDEBAR  •  CTRL+Z UNDO  •  CTRL+SHIFT+Z REDO"));
    hint.set_halign(gtk::Align::End);
    statusbar.append(&ram_pill);
    statusbar.append(&hint);

    let ram_pill_timer = ram_pill.clone();
    let ram_log = state.diag_log.clone();
    let high_ram_warned = Rc::new(std::cell::Cell::new(false));
    glib::timeout_add_seconds_local(2, move || {
        let (txt, mb) = current_ram_usage();
        ram_pill_timer.set_text(&txt);
        if mb > 1100.0 && !high_ram_warned.get() {
            high_ram_warned.set(true);
            ram_log.warn(
                "Memory",
                format!("Resident RAM climbed to {mb:.1} MB"),
                "Click 'Trim RAM Now' in the Logs tab to release fragmented allocator pages back to Linux.",
            );
        } else if mb < 700.0 {
            high_ram_warned.set(false);
        }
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
        let log_aa = state.diag_log.clone();
        std::thread::spawn(move || {
            let candidates = fmeditor_linux::discovery::scan_processes();
            let chosen = candidates.into_iter().find(|c| c.module_base.is_some());
            let result = match chosen {
                Some(cand) => {
                    let pid = cand.pid;
                    let game_label = cand
                        .game_version
                        .map(|g| g.short_label())
                        .unwrap_or("FM");
                    fmeditor_linux::fm26_live::LiveFmBackend::attach_with_log(cand, true, Some(log_aa))
                        .map(|be| (pid, game_label, be))
                }
                None => Err(anyhow::anyhow!("no running FM24 / FM26 / FM27 process with a mapped game module")),
            };
            let _ = tx.send_blocking(result);
        });
        let st_aa = state.clone();
        glib::spawn_future_local(async move {
            match rx.recv().await {
                Ok(Ok((pid, game_label, backend))) => {
                    *st_aa.detected_pid.borrow_mut() = Some(pid);
                    let msg = format!(
                        "Auto-attached to {game_label} PID {pid} ({} players, {} clubs, {} staff).",
                        backend.entity_count(fmeditor_core::EntityKind::Player),
                        backend.entity_count(fmeditor_core::EntityKind::Club),
                        backend.entity_count(fmeditor_core::EntityKind::Staff),
                    );
                    st_aa.set_backend(Arc::new(backend), &msg);
                }
                Ok(Err(err)) => {
                    st_aa.diag_log.info("Game Link", format!("Auto-attach stayed in Demo mode: {err}"));
                }
                Err(_) => {}
            }
        });
    }
}

fn current_ram_usage() -> (String, f64) {
    let rss_pages = std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split_whitespace().nth(1)?.parse::<u64>().ok())
        .unwrap_or(0);
    let mb = (rss_pages * 4096) as f64 / (1024.0 * 1024.0);
    (format!("RAM {mb:.1} MB"), mb)
}

fn format_ram_usage() -> String {
    current_ram_usage().0
}
