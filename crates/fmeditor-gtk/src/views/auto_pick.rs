use crate::{
    widgets::{chip, debounce},
    AppState,
};
use adw::prelude::*;
use fmeditor_core::{
    leagues::{
        entity_league, pick_balanced_from_refs, pick_clubs_for_league, pick_staff_for_club,
        player_best_slot, PositionSlot,
    },
    model::{Entity, EntityId, EntityKind, FieldValue},
    search::fold_ascii,
    settings::{DraftPreset, DraftPresetStore},
    target_list::{TargetList, TargetListStore},
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

fn slot_label(slot: Option<PositionSlot>) -> &'static str {
    match slot {
        Some(PositionSlot::Gk) => "GK",
        Some(PositionSlot::Cb) => "CB",
        Some(PositionSlot::Fb) => "FB",
        Some(PositionSlot::Dm) => "CDM",
        Some(PositionSlot::Cm) => "CM",
        Some(PositionSlot::Cam) => "CAM",
        Some(PositionSlot::Wing) => "W",
        Some(PositionSlot::St) => "ST",
        None => "—",
    }
}

fn save_draft_target_list(
    state: &AppState,
    store: &Rc<RefCell<TargetListStore>>,
    kind: EntityKind,
    base_name: String,
    entities: &[&Entity],
    msg_detail: &str,
    status_note: &gtk::Label,
    name_entry: &gtk::Entry,
) {
    let mut next_store = store.borrow().clone();
    let mut list_name = base_name.clone();
    let mut suffix = 2usize;
    while next_store.get(&list_name).is_some() {
        list_name = format!("{base_name} #{suffix}");
        suffix += 1;
    }
    let mut list = TargetList::with_kind(list_name.clone(), kind);
    if let Err(err) = list.try_add_many(entities) {
        status_note.set_text(&format!("Could not draft list: {err}"));
        return;
    }
    next_store.lists.push(list);
    next_store.set_last_used(list_name.clone());
    let msg = format!("Saved '{list_name}' — {msg_detail}");
    if let Err(err) = state.commit_target_lists(next_store, &msg) {
        status_note.set_text(&format!("Could not save list: {err}"));
    } else {
        status_note.set_text(&msg);
        name_entry.set_text("");
    }
}

fn format_money_compact(val: f64) -> String {
    let abs = val.abs();
    let sign = if val < 0.0 { "-" } else { "" };
    if abs >= 1_000_000_000.0 {
        format!("{sign}€{:.2}B", abs / 1_000_000_000.0)
    } else if abs >= 1_000_000.0 {
        format!("{sign}€{:.1}M", abs / 1_000_000.0)
    } else if abs >= 1_000.0 {
        format!("{sign}€{:.0}K", abs / 1_000.0)
    } else {
        format!("{sign}€{:.0}", abs)
    }
}

pub fn build(page: &gtk::Box, state: &AppState) {
    let notebook = gtk::Notebook::new();
    notebook.set_vexpand(true);
    notebook.set_hexpand(true);

    let players_tab = gtk::Box::new(gtk::Orientation::Vertical, 10);
    players_tab.set_margin_top(10);
    build_players_draft(&players_tab, state);
    notebook.append_page(&players_tab, Some(&gtk::Label::new(Some("Players (League)"))));

    let clubs_tab = gtk::Box::new(gtk::Orientation::Vertical, 10);
    clubs_tab.set_margin_top(10);
    build_clubs_draft(&clubs_tab, state);
    notebook.append_page(&clubs_tab, Some(&gtk::Label::new(Some("Clubs (League)"))));

    let staff_tab = gtk::Box::new(gtk::Orientation::Vertical, 10);
    staff_tab.set_margin_top(10);
    build_staff_draft(&staff_tab, state);
    notebook.append_page(&staff_tab, Some(&gtk::Label::new(Some("Staff (Club)"))));

    page.append(&notebook);
}

fn build_players_draft(page: &gtk::Box, state: &AppState) {
    let store = Rc::clone(&state.target_lists);

    // ── Control Panel ────────────────────────────────────────────────────────
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 8);
    panel.add_css_class("retro-panel");
    let hint = gtk::Label::new(Some(
        "Draft N players per club from the active save's live division (max 1 GK per club) into a new Saved Target List.",
    ));
    hint.add_css_class("retro-dim");
    hint.set_xalign(0.0);
    hint.set_wrap(true);
    panel.append(&hint);

    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let league_lbl = gtk::Label::new(Some("LEAGUE"));
    league_lbl.add_css_class("retro-section");
    let league_combo = gtk::ComboBoxText::new();
    let syncing_leagues = Rc::new(std::cell::Cell::new(false));
    let rebuild_leagues: Rc<dyn Fn()> = {
        let state = state.clone();
        let league_combo = league_combo.clone();
        let syncing = Rc::clone(&syncing_leagues);
        Rc::new(move || {
            syncing.set(true);
            let prev = league_combo.active_id();
            let leagues = state.draft_leagues();
            league_combo.remove_all();
            for l in leagues.iter() {
                league_combo.append(Some(l), l);
            }
            if let Some(prev_id) = prev.filter(|id| leagues.iter().any(|l| l == id.as_str())) {
                league_combo.set_active_id(Some(&prev_id));
            } else if let Some(first) = leagues.first() {
                league_combo.set_active_id(Some(first));
            }
            syncing.set(false);
        })
    };
    rebuild_leagues();

    let per_club_lbl = gtk::Label::new(Some("PER CLUB"));
    per_club_lbl.add_css_class("retro-section");
    let per_club_spin = gtk::SpinButton::with_range(1.0, 25.0, 1.0);
    per_club_spin.set_value(5.0);
    per_club_spin.set_tooltip_text(Some(
        "Number of players picked per club (balanced positions, always max 1 GK)",
    ));

    let max_ca_lbl = gtk::Label::new(Some("MAX CA"));
    max_ca_lbl.add_css_class("retro-section");
    let max_ca_spin = gtk::SpinButton::with_range(1.0, 200.0, 1.0);
    max_ca_spin.set_value(149.0);
    max_ca_spin.set_tooltip_text(Some(
        "Only draft players with CA at or below this value (149 = strictly below 150)",
    ));

    let list_name_entry = gtk::Entry::new();
    list_name_entry.set_hexpand(true);
    list_name_entry.set_placeholder_text(Some("List name (optional)"));

    let preview_btn = gtk::Button::with_label("Refresh");
    let save_btn = gtk::Button::with_label("Draft & Save List");
    save_btn.add_css_class("retro-gold");

    controls.append(&league_lbl);
    controls.append(&league_combo);
    controls.append(&per_club_lbl);
    controls.append(&per_club_spin);
    controls.append(&max_ca_lbl);
    controls.append(&max_ca_spin);
    controls.append(&list_name_entry);
    controls.append(&preview_btn);
    controls.append(&save_btn);
    panel.append(&controls);

    // Saved Draft Presets row
    let preset_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let preset_combo = gtk::ComboBoxText::new();
    preset_combo.set_hexpand(true);
    let preset_name_entry = gtk::Entry::new();
    preset_name_entry.set_placeholder_text(Some("Preset name…"));
    preset_name_entry.set_width_chars(18);
    let load_preset_btn = gtk::Button::with_label("Load Preset");
    let save_preset_btn = gtk::Button::with_label("Save Preset");
    let del_preset_btn = gtk::Button::with_label("Delete Preset");
    preset_row.append(&preset_combo);
    preset_row.append(&load_preset_btn);
    preset_row.append(&preset_name_entry);
    preset_row.append(&save_preset_btn);
    preset_row.append(&del_preset_btn);
    panel.append(&preset_row);
    page.append(&panel);

    // ── Summary Badges ───────────────────────────────────────────────────────
    let summary_bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let clubs_stat = gtk::Label::new(Some("0 CLUBS"));
    clubs_stat.add_css_class("chip");
    clubs_stat.add_css_class("attr-mid");
    let players_stat = gtk::Label::new(Some("0 PLAYERS"));
    players_stat.add_css_class("chip");
    players_stat.add_css_class("chip-gold");
    let gk_stat = gtk::Label::new(Some("MAX 1 GK/CLUB"));
    gk_stat.add_css_class("chip");
    gk_stat.add_css_class("attr-high");
    let short_stat = gtk::Label::new(Some(""));
    short_stat.add_css_class("chip");
    short_stat.add_css_class("chip-ban");
    short_stat.set_visible(false);
    let status_note = gtk::Label::new(Some("Adjust options and save when ready."));
    status_note.add_css_class("retro-dim");
    status_note.set_hexpand(true);
    status_note.set_xalign(0.0);

    summary_bar.append(&clubs_stat);
    summary_bar.append(&players_stat);
    summary_bar.append(&gk_stat);
    summary_bar.append(&short_stat);
    summary_bar.append(&status_note);
    page.append(&summary_bar);

    // ── Excluded Clubs Strip (restore any removed club in one click) ─────────
    let excluded_bar = gtk::FlowBox::new();
    excluded_bar.set_selection_mode(gtk::SelectionMode::None);
    excluded_bar.set_row_spacing(4);
    excluded_bar.set_column_spacing(6);
    excluded_bar.set_visible(false);
    page.append(&excluded_bar);

    // ── Scrollable Club Breakdown ────────────────────────────────────────────
    let scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    let results_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    scroll.set_child(Some(&results_box));
    page.append(&scroll);

    let last_preview: Rc<RefCell<Vec<EntityId>>> = Rc::new(RefCell::new(Vec::new()));
    let excluded_clubs: Rc<RefCell<BTreeSet<String>>> = Rc::new(RefCell::new(BTreeSet::new()));
    let render_slot: Rc<RefCell<Option<Rc<dyn Fn(bool)>>>> = Rc::new(RefCell::new(None));

    let render_preview: Rc<dyn Fn(bool)> = {
        let state = state.clone();
        let store = Rc::clone(&store);
        let league_combo = league_combo.clone();
        let per_club_spin = per_club_spin.clone();
        let max_ca_spin = max_ca_spin.clone();
        let list_name_entry = list_name_entry.clone();
        let clubs_stat = clubs_stat.clone();
        let players_stat = players_stat.clone();
        let short_stat = short_stat.clone();
        let status_note = status_note.clone();
        let excluded_bar = excluded_bar.clone();
        let results_box = results_box.clone();
        let last_preview = Rc::clone(&last_preview);
        let excluded_clubs = Rc::clone(&excluded_clubs);
        let render_slot = Rc::clone(&render_slot);
        Rc::new(move |save_to_list: bool| {
            let Some(league) = league_combo.active_id().map(|s| s.to_string()) else {
                return;
            };
            let per_club = per_club_spin.value().round().max(1.0) as usize;
            let max_ca = max_ca_spin.value().round().clamp(1.0, 200.0) as u8;
            let players = state.players();
            let player_map = state.player_map();
            let by_league = state.players_by_league();
            let league_refs: Vec<&Entity> = by_league
                .get(&league)
                .map(|idxs| idxs.iter().map(|&i| &players[i]).collect())
                .unwrap_or_default();

            let result = pick_balanced_from_refs(
                &league_refs,
                &league,
                per_club,
                true,
                Some(max_ca),
                state.players_live_mode(),
            );
            let excl_ref = excluded_clubs.borrow().clone();

            // Rebuild excluded clubs restore strip
            while let Some(c) = excluded_bar.first_child() {
                excluded_bar.remove(&c);
            }
            if excl_ref.is_empty() {
                excluded_bar.set_visible(false);
            } else {
                excluded_bar.set_visible(true);
                let lbl = gtk::Label::new(Some("EXCLUDED:"));
                lbl.add_css_class("retro-section");
                excluded_bar.insert(&lbl, -1);
                for cname in &excl_ref {
                    let restore_btn = gtk::Button::with_label(&format!("{cname} ×"));
                    restore_btn.set_tooltip_text(Some("Restore this club back into the draft"));
                    let ec = Rc::clone(&excluded_clubs);
                    let rs = Rc::clone(&render_slot);
                    let name_own = cname.clone();
                    restore_btn.connect_clicked(move |_| {
                        ec.borrow_mut().remove(&name_own);
                        if let Some(f) = rs.borrow().as_ref() {
                            f(false);
                        }
                    });
                    excluded_bar.insert(&restore_btn, -1);
                }
                let reset_btn = gtk::Button::with_label("Restore All");
                reset_btn.add_css_class("retro-accent");
                let ec = Rc::clone(&excluded_clubs);
                let rs = Rc::clone(&render_slot);
                reset_btn.connect_clicked(move |_| {
                    ec.borrow_mut().clear();
                    if let Some(f) = rs.borrow().as_ref() {
                        f(false);
                    }
                });
                excluded_bar.insert(&reset_btn, -1);
            }

            let mut by_club: BTreeMap<String, Vec<&Entity>> = BTreeMap::new();
            let mut active_ids: Vec<EntityId> = Vec::with_capacity(result.selected_ids.len());
            for id in &result.selected_ids {
                if let Some(&idx) = player_map.get(id) {
                    let player = &players[idx];
                    let cname = match player.field("club_name") {
                        Some(FieldValue::String(s)) => s.clone(),
                        _ => "Unknown".into(),
                    };
                    if excl_ref.contains(&cname) {
                        continue;
                    }
                    active_ids.push(*id);
                    by_club.entry(cname).or_default().push(player);
                }
            }
            let clubs_matched_count = by_club.len();
            *last_preview.borrow_mut() = active_ids.clone();

            clubs_stat.set_text(&format!("{} CLUBS", clubs_matched_count));
            players_stat.set_text(&format!("{} PLAYERS", active_ids.len()));
            if result.short_clubs > 0 {
                short_stat.set_text(&format!("{} SHORT", result.short_clubs));
                short_stat.set_visible(true);
            } else {
                short_stat.set_visible(false);
            }

            while let Some(c) = results_box.first_child() {
                results_box.remove(&c);
            }

            if active_ids.is_empty() {
                status_note.set_text(&format!("No active clubs left for '{league}'."));
                let empty = gtk::Label::new(Some(
                    "No matching top-flight players left (restore excluded clubs or adjust filters).",
                ));
                empty.add_css_class("retro-dim");
                empty.set_margin_top(24);
                results_box.append(&empty);
                return;
            }

            let picked_refs: Vec<&Entity> = active_ids
                .iter()
                .filter_map(|id| player_map.get(id).map(|&i| &players[i]))
                .collect();

            for (club_name, members) in by_club {
                let gk_count = members
                    .iter()
                    .filter(|p| player_best_slot(p) == Some(PositionSlot::Gk))
                    .count();
                let header = format!(
                    "{club_name}  —  {} player(s)  •  {gk_count} GK",
                    members.len()
                );
                let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
                card.add_css_class("club-draft-row");

                let head_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                let expander = gtk::Expander::new(Some(&header));
                expander.set_expanded(false);
                expander.set_hexpand(true);

                let rm_club_btn = gtk::Button::with_label("Exclude Club");
                rm_club_btn.add_css_class("retro-danger");
                rm_club_btn.set_valign(gtk::Align::Start);
                rm_club_btn.set_tooltip_text(Some("Exclude this club from the Scout Draft"));
                let ec_rm = Rc::clone(&excluded_clubs);
                let rs_rm = Rc::clone(&render_slot);
                let cname_rm = club_name.clone();
                rm_club_btn.connect_clicked(move |_| {
                    ec_rm.borrow_mut().insert(cname_rm.clone());
                    if let Some(f) = rs_rm.borrow().as_ref() {
                        f(false);
                    }
                });

                // Build only compact player metadata and materialize GTK pills lazily on expand!
                let member_data: Vec<(&'static str, String, f64, f64)> = members
                    .into_iter()
                    .map(|p| {
                        (
                            slot_label(player_best_slot(p)),
                            p.name.clone(),
                            p.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0),
                            p.field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0),
                        )
                    })
                    .collect();
                let flow = gtk::FlowBox::new();
                flow.set_selection_mode(gtk::SelectionMode::None);
                flow.set_row_spacing(4);
                flow.set_column_spacing(6);
                let populated = Rc::new(std::cell::Cell::new(false));
                let flow_cb = flow.clone();
                expander.connect_expanded_notify(move |exp| {
                    if exp.is_expanded() && !populated.get() {
                        populated.set(true);
                        for (pos, pname, ca, pa) in &member_data {
                            let pill = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                            pill.add_css_class("attr-row");
                            let pos_chip = chip(pos, if *pos == "GK" { "chip-gold" } else { "attr-mid" });
                            let name_lbl = gtk::Label::new(Some(pname));
                            name_lbl.add_css_class("retro-mono");
                            let rating_lbl = gtk::Label::new(Some(&format!("CA {ca:.0}/{pa:.0}")));
                            rating_lbl.set_tooltip_text(Some("Current Ability / Potential Ability (out of 200)"));
                            rating_lbl.add_css_class("retro-dim");
                            pill.append(&pos_chip);
                            pill.append(&name_lbl);
                            pill.append(&rating_lbl);
                            flow_cb.insert(&pill, -1);
                        }
                    }
                });
                expander.set_child(Some(&flow));
                head_row.append(&expander);
                head_row.append(&rm_club_btn);
                card.append(&head_row);
                results_box.append(&card);
            }

            if save_to_list {
                let custom = list_name_entry.text().trim().to_owned();
                let base_name = if custom.is_empty() {
                    format!("{league} ({per_club}/club)")
                } else {
                    custom
                };
                let detail = format!(
                    "{} player(s) across {clubs_matched_count} clubs (CA ≤ {max_ca}, max 1 GK/club).",
                    picked_refs.len()
                );
                save_draft_target_list(
                    &state,
                    &store,
                    EntityKind::Player,
                    base_name,
                    &picked_refs,
                    &detail,
                    &status_note,
                    &list_name_entry,
                );
            } else {
                let excl_note = if excl_ref.is_empty() {
                    String::new()
                } else {
                    format!(", {} club(s) excluded", excl_ref.len())
                };
                status_note.set_text(&format!(
                    "Preview ready: {} player(s) across {clubs_matched_count} clubs in {league} (CA ≤ {max_ca}, max 1 GK/club{excl_note}).",
                    active_ids.len()
                ));
            }
        })
    };
    *render_slot.borrow_mut() = Some(Rc::clone(&render_preview));

    let rp_prev = Rc::clone(&render_preview);
    preview_btn.connect_clicked(move |_| rp_prev(false));

    let rp_save = Rc::clone(&render_preview);
    save_btn.connect_clicked(move |_| rp_save(true));

    let rp_league = Rc::clone(&render_preview);
    let ec_league = Rc::clone(&excluded_clubs);
    let sync_lg_cb = Rc::clone(&syncing_leagues);
    let debounced_league_preview = debounce(std::time::Duration::from_millis(30), move || rp_league(false));
    league_combo.connect_changed(move |_| {
        if !sync_lg_cb.get() {
            ec_league.borrow_mut().clear();
            debounced_league_preview();
        }
    });

    let rp_spin = Rc::clone(&render_preview);
    let debounced_spin_preview = debounce(std::time::Duration::from_millis(60), move || rp_spin(false));
    per_club_spin.connect_value_changed(move |_| debounced_spin_preview());

    let rp_ca = Rc::clone(&render_preview);
    let debounced_ca_preview = debounce(std::time::Duration::from_millis(60), move || rp_ca(false));
    max_ca_spin.connect_value_changed(move |_| debounced_ca_preview());

    let rp_swap = Rc::clone(&render_preview);
    let rl_swap = Rc::clone(&rebuild_leagues);
    let ec_swap = Rc::clone(&excluded_clubs);
    state.on_refresh_kinds(vec![crate::ChangeKind::BackendSwapped], move || {
        ec_swap.borrow_mut().clear();
        rl_swap();
        rp_swap(false);
    });

    // Draft preset store wiring
    let preset_store = Rc::new(RefCell::new(DraftPresetStore::load_default()));
    let refresh_preset_combo = {
        let ps = Rc::clone(&preset_store);
        let pc = preset_combo.clone();
        Rc::new(move || {
            let prev = pc.active_id();
            pc.remove_all();
            let p_ref = ps.borrow();
            for p in &p_ref.presets {
                pc.append(Some(&p.name), &format!("{} ({}, {}/club, CA≤{})", p.name, p.league, p.per_club, p.max_ca));
            }
            if let Some(pid) = prev.filter(|id| p_ref.get(id.as_str()).is_some()) {
                pc.set_active_id(Some(&pid));
            } else if let Some(first) = p_ref.presets.first() {
                pc.set_active_id(Some(&first.name));
            }
        })
    };
    refresh_preset_combo();

    {
        let ps = Rc::clone(&preset_store);
        let pc = preset_combo.clone();
        let lg = league_combo.clone();
        let sp = per_club_spin.clone();
        let mc = max_ca_spin.clone();
        let ec = Rc::clone(&excluded_clubs);
        let sl = Rc::clone(&syncing_leagues);
        let rp = Rc::clone(&render_preview);
        let sn = status_note.clone();
        load_preset_btn.connect_clicked(move |_| {
            let Some(name) = pc.active_id() else { return };
            let Some(p) = ps.borrow().get(name.as_str()).cloned() else { return };
            sl.set(true);
            lg.set_active_id(Some(&p.league));
            sl.set(false);
            sp.set_value(p.per_club as f64);
            mc.set_value(p.max_ca as f64);
            *ec.borrow_mut() = p.excluded_clubs.into_iter().collect();
            rp(false);
            sn.set_text(&format!("Loaded draft preset '{}'.", p.name));
        });
    }
    {
        let ps = Rc::clone(&preset_store);
        let ne = preset_name_entry.clone();
        let lg = league_combo.clone();
        let sp = per_club_spin.clone();
        let mc = max_ca_spin.clone();
        let ec = Rc::clone(&excluded_clubs);
        let rpc = Rc::clone(&refresh_preset_combo);
        let sn = status_note.clone();
        save_preset_btn.connect_clicked(move |_| {
            let name = ne.text().trim().to_owned();
            if name.is_empty() {
                sn.set_text("Enter a preset name before saving.");
                return;
            }
            let Some(league) = lg.active_id().map(|s| s.to_string()) else { return };
            ps.borrow_mut().upsert(DraftPreset {
                name: name.clone(),
                league,
                per_club: sp.value().round().max(1.0) as usize,
                max_ca: mc.value().round().clamp(1.0, 200.0) as u8,
                excluded_clubs: ec.borrow().iter().cloned().collect(),
            });
            match ps.borrow().save_default() {
                Ok(()) => {
                    ne.set_text("");
                    rpc();
                    sn.set_text(&format!("Saved draft preset '{name}'."));
                }
                Err(err) => sn.set_text(&format!("Could not save preset: {err}")),
            }
        });
    }
    {
        let ps = Rc::clone(&preset_store);
        let pc = preset_combo.clone();
        let rpc = Rc::clone(&refresh_preset_combo);
        let sn = status_note.clone();
        del_preset_btn.connect_clicked(move |_| {
            let Some(name) = pc.active_id() else { return };
            ps.borrow_mut().delete(name.as_str());
            let _ = ps.borrow().save_default();
            rpc();
            sn.set_text(&format!("Deleted draft preset '{name}'."));
        });
    }

    // Show initial preview right away so the tab feels alive immediately.
    render_preview(false);
}

fn build_clubs_draft(page: &gtk::Box, state: &AppState) {
    let store = Rc::clone(&state.target_lists);

    let panel = gtk::Box::new(gtk::Orientation::Vertical, 8);
    panel.add_css_class("retro-panel");
    let hint = gtk::Label::new(Some(
        "Draft all clubs currently competing in a league division (tracks active-season promotions/relegations automatically) into a Club Saved Target List.",
    ));
    hint.add_css_class("retro-dim");
    hint.set_xalign(0.0);
    hint.set_wrap(true);
    panel.append(&hint);

    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let league_lbl = gtk::Label::new(Some("LEAGUE"));
    league_lbl.add_css_class("retro-section");
    let league_combo = gtk::ComboBoxText::new();
    let syncing_leagues = Rc::new(std::cell::Cell::new(false));
    let rebuild_leagues: Rc<dyn Fn()> = {
        let state = state.clone();
        let league_combo = league_combo.clone();
        let syncing = Rc::clone(&syncing_leagues);
        Rc::new(move || {
            syncing.set(true);
            let prev = league_combo.active_id();
            let leagues = state.draft_leagues();
            league_combo.remove_all();
            for l in leagues.iter() {
                league_combo.append(Some(l), l);
            }
            if let Some(prev_id) = prev.filter(|id| leagues.iter().any(|l| l == id.as_str())) {
                league_combo.set_active_id(Some(&prev_id));
            } else if let Some(first) = leagues.first() {
                league_combo.set_active_id(Some(first));
            }
            syncing.set(false);
        })
    };
    rebuild_leagues();

    let list_name_entry = gtk::Entry::new();
    list_name_entry.set_hexpand(true);
    list_name_entry.set_placeholder_text(Some("Club list name (optional)"));

    let refresh_btn = gtk::Button::with_label("Refresh");
    let save_btn = gtk::Button::with_label("Draft & Save Club List");
    save_btn.add_css_class("retro-gold");

    controls.append(&league_lbl);
    controls.append(&league_combo);
    controls.append(&list_name_entry);
    controls.append(&refresh_btn);
    controls.append(&save_btn);
    panel.append(&controls);
    page.append(&panel);

    let summary_bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let clubs_stat = gtk::Label::new(Some("0 CLUBS"));
    clubs_stat.add_css_class("chip");
    clubs_stat.add_css_class("chip-gold");
    let season_chip = chip("ACTIVE SEASON", "attr-high");
    let status_note = gtk::Label::new(Some("Select a league division and save clubs into a Target List."));
    status_note.add_css_class("retro-dim");
    status_note.set_hexpand(true);
    status_note.set_xalign(0.0);
    summary_bar.append(&clubs_stat);
    summary_bar.append(&season_chip);
    summary_bar.append(&status_note);
    page.append(&summary_bar);

    let excluded_bar = gtk::FlowBox::new();
    excluded_bar.set_selection_mode(gtk::SelectionMode::None);
    excluded_bar.set_row_spacing(4);
    excluded_bar.set_column_spacing(6);
    excluded_bar.set_visible(false);
    page.append(&excluded_bar);

    let scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    let results_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    scroll.set_child(Some(&results_box));
    page.append(&scroll);

    let excluded_ids: Rc<RefCell<BTreeSet<EntityId>>> = Rc::new(RefCell::new(BTreeSet::new()));
    let render_slot: Rc<RefCell<Option<Rc<dyn Fn(bool)>>>> = Rc::new(RefCell::new(None));

    let render_preview: Rc<dyn Fn(bool)> = {
        let state = state.clone();
        let store = Rc::clone(&store);
        let league_combo = league_combo.clone();
        let list_name_entry = list_name_entry.clone();
        let clubs_stat = clubs_stat.clone();
        let status_note = status_note.clone();
        let excluded_bar = excluded_bar.clone();
        let results_box = results_box.clone();
        let excluded_ids = Rc::clone(&excluded_ids);
        let render_slot = Rc::clone(&render_slot);
        Rc::new(move |save_to_list: bool| {
            let Some(league) = league_combo.active_id().map(|s| s.to_string()) else {
                return;
            };
            let clubs = state.clubs();
            let club_map = state.club_map();
            let clubs_by_lg = state.club_entities_by_league();
            let active_idxs: Vec<usize> = if let Some(idxs) = clubs_by_lg.get(&league) {
                idxs.clone()
            } else {
                pick_clubs_for_league(&clubs, &league, true)
                    .into_iter()
                    .filter_map(|id| club_map.get(&id).copied())
                    .collect()
            };
            let excl_ref = excluded_ids.borrow().clone();

            while let Some(c) = excluded_bar.first_child() {
                excluded_bar.remove(&c);
            }
            if excl_ref.is_empty() {
                excluded_bar.set_visible(false);
            } else {
                excluded_bar.set_visible(true);
                let lbl = gtk::Label::new(Some("EXCLUDED:"));
                lbl.add_css_class("retro-section");
                excluded_bar.insert(&lbl, -1);
                for eid in &excl_ref {
                    let cname = club_map
                        .get(eid)
                        .map(|&i| clubs[i].name.as_str())
                        .unwrap_or("Club");
                    let restore_btn = gtk::Button::with_label(&format!("{cname} ×"));
                    let ec = Rc::clone(&excluded_ids);
                    let rs = Rc::clone(&render_slot);
                    let rm_id = *eid;
                    restore_btn.connect_clicked(move |_| {
                        ec.borrow_mut().remove(&rm_id);
                        if let Some(f) = rs.borrow().as_ref() {
                            f(false);
                        }
                    });
                    excluded_bar.insert(&restore_btn, -1);
                }
                let reset_btn = gtk::Button::with_label("Restore All");
                reset_btn.add_css_class("retro-accent");
                let ec = Rc::clone(&excluded_ids);
                let rs = Rc::clone(&render_slot);
                reset_btn.connect_clicked(move |_| {
                    ec.borrow_mut().clear();
                    if let Some(f) = rs.borrow().as_ref() {
                        f(false);
                    }
                });
                excluded_bar.insert(&reset_btn, -1);
            }

            let active_clubs: Vec<&Entity> = active_idxs
                .iter()
                .map(|&i| &clubs[i])
                .filter(|c| !excl_ref.contains(&c.id))
                .collect();

            clubs_stat.set_text(&format!("{} CLUBS", active_clubs.len()));

            while let Some(c) = results_box.first_child() {
                results_box.remove(&c);
            }
            if active_clubs.is_empty() {
                status_note.set_text(&format!("No clubs matched '{league}'."));
                let empty = gtk::Label::new(Some("No matching clubs left (restore excluded clubs or select another league)."));
                empty.add_css_class("retro-dim");
                empty.set_margin_top(24);
                results_box.append(&empty);
                return;
            }

            for club in &active_clubs {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                row.add_css_class("club-draft-row");
                let div = entity_league(club);
                let rep = club.field("reputation").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let bal = club.field("finances.balance").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let title = gtk::Label::new(Some(&club.name));
                title.add_css_class("retro-mono");
                title.set_xalign(0.0);
                title.set_hexpand(true);
                let league_chip = chip(div, "attr-mid");
                let meta_lbl = gtk::Label::new(Some(&format!("REP {rep:.0}  •  BAL {}", format_money_compact(bal))));
                meta_lbl.add_css_class("retro-dim");
                let rm_btn = gtk::Button::with_label("Exclude");
                rm_btn.add_css_class("retro-danger");
                let ec = Rc::clone(&excluded_ids);
                let rs = Rc::clone(&render_slot);
                let rm_id = club.id;
                rm_btn.connect_clicked(move |_| {
                    ec.borrow_mut().insert(rm_id);
                    if let Some(f) = rs.borrow().as_ref() {
                        f(false);
                    }
                });
                row.append(&league_chip);
                row.append(&title);
                row.append(&meta_lbl);
                row.append(&rm_btn);
                results_box.append(&row);
            }

            if save_to_list {
                let custom = list_name_entry.text().trim().to_owned();
                let base_name = if custom.is_empty() {
                    format!("{league} Clubs")
                } else {
                    custom
                };
                let detail = format!("{} club(s) from {league}.", active_clubs.len());
                save_draft_target_list(
                    &state,
                    &store,
                    EntityKind::Club,
                    base_name,
                    &active_clubs,
                    &detail,
                    &status_note,
                    &list_name_entry,
                );
            } else {
                status_note.set_text(&format!(
                    "Preview ready: {} active-season club(s) in {league}.",
                    active_clubs.len()
                ));
            }
        })
    };
    *render_slot.borrow_mut() = Some(Rc::clone(&render_preview));

    let rp_prev = Rc::clone(&render_preview);
    refresh_btn.connect_clicked(move |_| rp_prev(false));
    let rp_save = Rc::clone(&render_preview);
    save_btn.connect_clicked(move |_| rp_save(true));

    let rp_lg = Rc::clone(&render_preview);
    let ec_lg = Rc::clone(&excluded_ids);
    let sync_lg = Rc::clone(&syncing_leagues);
    let debounced_lg = debounce(std::time::Duration::from_millis(30), move || rp_lg(false));
    league_combo.connect_changed(move |_| {
        if !sync_lg.get() {
            ec_lg.borrow_mut().clear();
            debounced_lg();
        }
    });

    let rp_swap = Rc::clone(&render_preview);
    let rl_swap = Rc::clone(&rebuild_leagues);
    let ec_swap = Rc::clone(&excluded_ids);
    state.on_refresh_kinds(vec![crate::ChangeKind::BackendSwapped], move || {
        ec_swap.borrow_mut().clear();
        rl_swap();
        rp_swap(false);
    });

    render_preview(false);
}

fn build_staff_draft(page: &gtk::Box, state: &AppState) {
    let store = Rc::clone(&state.target_lists);

    let panel = gtk::Box::new(gtk::Orientation::Vertical, 8);
    panel.add_css_class("retro-panel");
    let hint = gtk::Label::new(Some(
        "Select a club (filtered by league or search) and role to draft its entire backroom staff into a Staff Saved Target List.",
    ));
    hint.add_css_class("retro-dim");
    hint.set_xalign(0.0);
    hint.set_wrap(true);
    panel.append(&hint);

    let row1 = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let league_lbl = gtk::Label::new(Some("LEAGUE"));
    league_lbl.add_css_class("retro-section");
    let league_combo = gtk::ComboBoxText::new();
    let club_search = gtk::SearchEntry::new();
    club_search.set_placeholder_text(Some("Search club…"));
    club_search.set_width_chars(16);
    let club_lbl = gtk::Label::new(Some("CLUB"));
    club_lbl.add_css_class("retro-section");
    let club_combo = gtk::ComboBoxText::new();
    club_combo.set_hexpand(true);
    let role_lbl = gtk::Label::new(Some("ROLE"));
    role_lbl.add_css_class("retro-section");
    let role_combo = gtk::ComboBoxText::new();
    for (id, label) in [
        ("all", "All Roles"),
        ("Manager", "Manager"),
        ("Asst Manager", "Asst Manager"),
        ("Coach", "Coach"),
        ("GK Coach", "GK Coach"),
        ("Fitness Coach", "Fitness Coach"),
        ("Set Piece Coach", "Set Piece Coach"),
        ("Scout", "Scout"),
        ("Physio", "Physio"),
        ("Director of Football", "Dir of Football"),
        ("Head of Youth Dev", "Head of Youth"),
        ("Data Analyst", "Data Analyst"),
        ("Loan Manager", "Loan Manager"),
        ("Sports Scientist", "Sports Scientist"),
        ("Technical Director", "Technical Director"),
    ] {
        role_combo.append(Some(id), label);
    }
    role_combo.set_active_id(Some("all"));
    row1.append(&league_lbl);
    row1.append(&league_combo);
    row1.append(&club_search);
    row1.append(&club_lbl);
    row1.append(&club_combo);
    row1.append(&role_lbl);
    row1.append(&role_combo);
    panel.append(&row1);

    let row2 = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let list_name_entry = gtk::Entry::new();
    list_name_entry.set_hexpand(true);
    list_name_entry.set_placeholder_text(Some("Staff list name (optional)"));
    let refresh_btn = gtk::Button::with_label("Refresh");
    let save_btn = gtk::Button::with_label("Draft & Save Staff List");
    save_btn.add_css_class("retro-gold");
    row2.append(&list_name_entry);
    row2.append(&refresh_btn);
    row2.append(&save_btn);
    panel.append(&row2);
    page.append(&panel);

    let summary_bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let club_stat = gtk::Label::new(Some("NO CLUB"));
    club_stat.add_css_class("chip");
    club_stat.add_css_class("attr-mid");
    let staff_stat = gtk::Label::new(Some("0 STAFF"));
    staff_stat.add_css_class("chip");
    staff_stat.add_css_class("chip-gold");
    let status_note = gtk::Label::new(Some("Select a club to preview and draft its staff."));
    status_note.add_css_class("retro-dim");
    status_note.set_hexpand(true);
    status_note.set_xalign(0.0);
    summary_bar.append(&club_stat);
    summary_bar.append(&staff_stat);
    summary_bar.append(&status_note);
    page.append(&summary_bar);

    let excluded_bar = gtk::FlowBox::new();
    excluded_bar.set_selection_mode(gtk::SelectionMode::None);
    excluded_bar.set_row_spacing(4);
    excluded_bar.set_column_spacing(6);
    excluded_bar.set_visible(false);
    page.append(&excluded_bar);

    let scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    let results_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    scroll.set_child(Some(&results_box));
    page.append(&scroll);

    let syncing = Rc::new(std::cell::Cell::new(false));
    let excluded_ids: Rc<RefCell<BTreeSet<EntityId>>> = Rc::new(RefCell::new(BTreeSet::new()));
    let render_slot: Rc<RefCell<Option<Rc<dyn Fn(bool)>>>> = Rc::new(RefCell::new(None));

    let rebuild_leagues: Rc<dyn Fn()> = {
        let state = state.clone();
        let league_combo = league_combo.clone();
        let syncing = Rc::clone(&syncing);
        Rc::new(move || {
            syncing.set(true);
            let prev = league_combo.active_id();
            let leagues = state.draft_leagues();
            league_combo.remove_all();
            league_combo.append(Some("all"), "All Leagues");
            for l in leagues.iter() {
                league_combo.append(Some(l), l);
            }
            if let Some(prev_id) = prev.filter(|id| id == "all" || leagues.iter().any(|l| l == id.as_str())) {
                league_combo.set_active_id(Some(&prev_id));
            } else if let Some(first) = leagues.first() {
                league_combo.set_active_id(Some(first));
            } else {
                league_combo.set_active_id(Some("all"));
            }
            syncing.set(false);
        })
    };

    let rebuild_clubs: Rc<dyn Fn()> = {
        let state = state.clone();
        let league_combo = league_combo.clone();
        let club_search = club_search.clone();
        let club_combo = club_combo.clone();
        let syncing = Rc::clone(&syncing);
        Rc::new(move || {
            syncing.set(true);
            let prev_club = club_combo.active_id();
            let want_league = league_combo.active_id().map(|s| s.to_string()).unwrap_or_else(|| "all".into());
            let query = fold_ascii(club_search.text().trim());

            let clubs = state.clubs();
            let counts = state.staff_club_counts();
            let club_entities_by_lg = state.club_entities_by_league();

            let club_rows: Vec<(String, usize)> = if want_league != "all" {
                let mut rows: Vec<(String, usize)> = club_entities_by_lg
                    .get(&want_league)
                    .map(|idxs| {
                        idxs.iter()
                            .filter_map(|&i| {
                                let c = &clubs[i];
                                let n = counts.get(&c.name).copied().unwrap_or(0);
                                if n == 0 || (!query.is_empty() && !fold_ascii(&c.name).contains(&query)) {
                                    None
                                } else {
                                    Some((c.name.clone(), n))
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if rows.is_empty() && !query.is_empty() {
                    rows = counts
                        .iter()
                        .filter(|(cname, n)| **n > 0 && fold_ascii(cname).contains(&query))
                        .map(|(cname, n)| (cname.clone(), *n))
                        .collect();
                    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                    rows.truncate(100);
                }
                rows
            } else {
                let mut rows: Vec<(String, usize)> = counts
                    .iter()
                    .filter(|(cname, n)| **n > 0 && (query.is_empty() || fold_ascii(cname).contains(&query)))
                    .map(|(cname, n)| (cname.clone(), *n))
                    .collect();
                rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                rows.truncate(100);
                rows
            };

            club_combo.remove_all();
            for (cname, count) in &club_rows {
                club_combo.append(Some(cname), &format!("{cname} ({count} staff)"));
            }
            if let Some(prev_id) = prev_club.filter(|id| club_rows.iter().any(|(c, _)| c == id.as_str())) {
                club_combo.set_active_id(Some(&prev_id));
            } else if let Some((first, _)) = club_rows.first() {
                club_combo.set_active_id(Some(first));
            }
            syncing.set(false);
        })
    };

    let render_preview: Rc<dyn Fn(bool)> = {
        let state = state.clone();
        let store = Rc::clone(&store);
        let club_combo = club_combo.clone();
        let role_combo = role_combo.clone();
        let list_name_entry = list_name_entry.clone();
        let club_stat = club_stat.clone();
        let staff_stat = staff_stat.clone();
        let status_note = status_note.clone();
        let excluded_bar = excluded_bar.clone();
        let results_box = results_box.clone();
        let excluded_ids = Rc::clone(&excluded_ids);
        let render_slot = Rc::clone(&render_slot);
        Rc::new(move |save_to_list: bool| {
            let Some(club_name) = club_combo.active_id().map(|s| s.to_string()) else {
                club_stat.set_text("NO CLUB");
                staff_stat.set_text("0 STAFF");
                while let Some(c) = results_box.first_child() {
                    results_box.remove(&c);
                }
                status_note.set_text("No matching clubs with staff found.");
                return;
            };
            let role_id = role_combo.active_id().map(|s| s.to_string()).unwrap_or_else(|| "all".into());
            let role_filter = (role_id != "all").then_some(role_id.as_str());

            let staff = state.staff();
            let staff_map = state.staff_map();
            let staff_by_club = state.staff_by_club_ci();
            let club_idxs: Vec<usize> = if let Some(idxs) = staff_by_club.get(&club_name.trim().to_ascii_lowercase()) {
                if let Some(want_role) = role_filter {
                    idxs.iter()
                        .copied()
                        .filter(|&i| {
                            matches!(staff[i].field("role"), Some(FieldValue::String(r)) if r.trim().eq_ignore_ascii_case(want_role))
                        })
                        .collect()
                } else {
                    idxs.clone()
                }
            } else {
                pick_staff_for_club(&staff, &club_name, role_filter)
                    .into_iter()
                    .filter_map(|id| staff_map.get(&id).copied())
                    .collect()
            };
            let excl_ref = excluded_ids.borrow().clone();

            while let Some(c) = excluded_bar.first_child() {
                excluded_bar.remove(&c);
            }
            if excl_ref.is_empty() {
                excluded_bar.set_visible(false);
            } else {
                excluded_bar.set_visible(true);
                let lbl = gtk::Label::new(Some("EXCLUDED:"));
                lbl.add_css_class("retro-section");
                excluded_bar.insert(&lbl, -1);
                for eid in &excl_ref {
                    let sname = staff_map.get(eid).map(|&i| staff[i].name.as_str()).unwrap_or("Staff");
                    let restore_btn = gtk::Button::with_label(&format!("{sname} ×"));
                    let ec = Rc::clone(&excluded_ids);
                    let rs = Rc::clone(&render_slot);
                    let rm_id = *eid;
                    restore_btn.connect_clicked(move |_| {
                        ec.borrow_mut().remove(&rm_id);
                        if let Some(f) = rs.borrow().as_ref() {
                            f(false);
                        }
                    });
                    excluded_bar.insert(&restore_btn, -1);
                }
                let reset_btn = gtk::Button::with_label("Restore All");
                reset_btn.add_css_class("retro-accent");
                let ec = Rc::clone(&excluded_ids);
                let rs = Rc::clone(&render_slot);
                reset_btn.connect_clicked(move |_| {
                    ec.borrow_mut().clear();
                    if let Some(f) = rs.borrow().as_ref() {
                        f(false);
                    }
                });
                excluded_bar.insert(&reset_btn, -1);
            }

            let active_staff: Vec<&Entity> = club_idxs
                .iter()
                .map(|&i| &staff[i])
                .filter(|s| !excl_ref.contains(&s.id))
                .collect();

            club_stat.set_text(&club_name.to_uppercase());
            staff_stat.set_text(&format!("{} STAFF", active_staff.len()));

            while let Some(c) = results_box.first_child() {
                results_box.remove(&c);
            }
            if active_staff.is_empty() {
                status_note.set_text(&format!("No matching staff left for '{club_name}'."));
                let empty = gtk::Label::new(Some("No matching staff left (restore excluded staff or pick All Roles)."));
                empty.add_css_class("retro-dim");
                empty.set_margin_top(24);
                results_box.append(&empty);
                return;
            }

            for member in &active_staff {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                row.add_css_class("club-draft-row");
                let role = match member.field("role") {
                    Some(FieldValue::String(r)) if !r.trim().is_empty() => r.as_str(),
                    _ => "Staff",
                };
                let role_chip = chip(role, if role == "Manager" { "chip-gold" } else { "attr-mid" });
                let name_lbl = gtk::Label::new(Some(&member.name));
                name_lbl.add_css_class("retro-mono");
                name_lbl.set_xalign(0.0);
                name_lbl.set_hexpand(true);
                let ca = member.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let pa = member.field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let rating_lbl = gtk::Label::new(Some(&format!("CA {ca:.0}/{pa:.0}")));
                rating_lbl.add_css_class("retro-dim");
                let rm_btn = gtk::Button::with_label("Exclude");
                rm_btn.add_css_class("retro-danger");
                let ec = Rc::clone(&excluded_ids);
                let rs = Rc::clone(&render_slot);
                let rm_id = member.id;
                rm_btn.connect_clicked(move |_| {
                    ec.borrow_mut().insert(rm_id);
                    if let Some(f) = rs.borrow().as_ref() {
                        f(false);
                    }
                });
                row.append(&role_chip);
                row.append(&name_lbl);
                row.append(&rating_lbl);
                row.append(&rm_btn);
                results_box.append(&row);
            }

            if save_to_list {
                let custom = list_name_entry.text().trim().to_owned();
                let base_name = if custom.is_empty() {
                    if let Some(role) = role_filter {
                        format!("{club_name} ({role})")
                    } else {
                        format!("{club_name} Staff")
                    }
                } else {
                    custom
                };
                let detail = format!("{} staff member(s) from {club_name}.", active_staff.len());
                save_draft_target_list(
                    &state,
                    &store,
                    EntityKind::Staff,
                    base_name,
                    &active_staff,
                    &detail,
                    &status_note,
                    &list_name_entry,
                );
            } else {
                status_note.set_text(&format!(
                    "Preview ready: {} staff member(s) at {club_name}.",
                    active_staff.len()
                ));
            }
        })
    };
    *render_slot.borrow_mut() = Some(Rc::clone(&render_preview));

    rebuild_leagues();
    rebuild_clubs();
    render_preview(false);

    let rp_prev = Rc::clone(&render_preview);
    refresh_btn.connect_clicked(move |_| rp_prev(false));
    let rp_save = Rc::clone(&render_preview);
    save_btn.connect_clicked(move |_| rp_save(true));

    {
        let sync = Rc::clone(&syncing);
        let rc = Rc::clone(&rebuild_clubs);
        let ec = Rc::clone(&excluded_ids);
        let rp = Rc::clone(&render_preview);
        let trigger = debounce(std::time::Duration::from_millis(30), move || {
            rc();
            rp(false);
        });
        league_combo.connect_changed(move |_| {
            if !sync.get() {
                ec.borrow_mut().clear();
                trigger();
            }
        });
    }
    {
        let rc = Rc::clone(&rebuild_clubs);
        let ec = Rc::clone(&excluded_ids);
        let rp = Rc::clone(&render_preview);
        let trigger = debounce(std::time::Duration::from_millis(160), move || {
            ec.borrow_mut().clear();
            rc();
            rp(false);
        });
        club_search.connect_search_changed(move |_| trigger());
    }
    {
        let sync = Rc::clone(&syncing);
        let ec = Rc::clone(&excluded_ids);
        let rp = Rc::clone(&render_preview);
        let trigger = debounce(std::time::Duration::from_millis(30), move || rp(false));
        club_combo.connect_changed(move |_| {
            if !sync.get() {
                ec.borrow_mut().clear();
                trigger();
            }
        });
    }
    {
        let ec = Rc::clone(&excluded_ids);
        let rp = Rc::clone(&render_preview);
        let trigger = debounce(std::time::Duration::from_millis(30), move || rp(false));
        role_combo.connect_changed(move |_| {
            ec.borrow_mut().clear();
            trigger();
        });
    }
    {
        let ec = Rc::clone(&excluded_ids);
        let rl = Rc::clone(&rebuild_leagues);
        let rc = Rc::clone(&rebuild_clubs);
        let rp = Rc::clone(&render_preview);
        state.on_refresh_kinds(vec![crate::ChangeKind::BackendSwapped], move || {
            ec.borrow_mut().clear();
            rl();
            rc();
            rp(false);
        });
    }
}
