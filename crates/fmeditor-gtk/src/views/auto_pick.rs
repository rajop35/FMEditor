use crate::{
    widgets::chip,
    AppState,
};
use adw::prelude::*;
use fmeditor_core::{
    leagues::{available_leagues, pick_balanced_players_for_league, player_best_slot, PositionSlot},
    model::{Entity, EntityId, EntityKind, FieldValue},
    settings::{DraftPreset, DraftPresetStore},
    target_list::{TargetEntry, TargetList},
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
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

pub fn build(page: &gtk::Box, state: &AppState) {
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
            let players = state.backend().list_entities(EntityKind::Player).unwrap_or_default();
            let leagues: Vec<String> = available_leagues(&players)
                .into_iter()
                .filter(|l| l != "Other Clubs")
                .collect();
            league_combo.remove_all();
            for l in &leagues {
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
            let Ok(players) = state.backend().list_entities(EntityKind::Player) else {
                status_note.set_text("Could not load players from active backend.");
                return;
            };

            let result = pick_balanced_players_for_league(&players, &league, per_club, true, Some(max_ca));
            let id_map: HashMap<EntityId, &Entity> = players.iter().map(|p| (p.id, p)).collect();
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
                if let Some(&player) = id_map.get(id) {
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
            *last_preview.borrow_mut() = active_ids.clone();

            clubs_stat.set_text(&format!("{} CLUBS", by_club.len()));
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

                let flow = gtk::FlowBox::new();
                flow.set_selection_mode(gtk::SelectionMode::None);
                flow.set_row_spacing(4);
                flow.set_column_spacing(6);
                for p in members {
                    let pill = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                    pill.add_css_class("attr-row");
                    let pos = slot_label(player_best_slot(p));
                    let ca = p.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
                    let pa = p.field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0);
                    let pos_chip = chip(pos, if pos == "GK" { "chip-gold" } else { "attr-mid" });
                    let name_lbl = gtk::Label::new(Some(&p.name));
                    name_lbl.add_css_class("retro-mono");
                    let rating_lbl = gtk::Label::new(Some(&format!("CA {ca:.0}/{pa:.0}")));
                    rating_lbl.set_tooltip_text(Some("Current Ability / Potential Ability (out of 200)"));
                    rating_lbl.add_css_class("retro-dim");
                    pill.append(&pos_chip);
                    pill.append(&name_lbl);
                    pill.append(&rating_lbl);
                    flow.insert(&pill, -1);
                }
                expander.set_child(Some(&flow));
                head_row.append(&expander);
                head_row.append(&rm_club_btn);
                card.append(&head_row);
                results_box.append(&card);
            }

            if save_to_list {
                let mut next_store = store.borrow().clone();
                let custom = list_name_entry.text().trim().to_owned();
                let base_name = if custom.is_empty() {
                    format!("{league} ({per_club}/club)")
                } else {
                    custom
                };
                let mut list_name = base_name.clone();
                let mut suffix = 2usize;
                while next_store.get(&list_name).is_some() {
                    list_name = format!("{base_name} #{suffix}");
                    suffix += 1;
                }
                let mut list = TargetList::with_kind(list_name.clone(), EntityKind::Player);
                for id in &active_ids {
                    if let Some(&player) = id_map.get(id) {
                        list.entries.push(TargetEntry::from_entity(player));
                    }
                }
                let clubs_saved = active_ids
                    .iter()
                    .filter_map(|id| id_map.get(id))
                    .filter_map(|p| match p.field("club_name") {
                        Some(FieldValue::String(s)) => Some(s.as_str()),
                        _ => None,
                    })
                    .collect::<BTreeSet<_>>()
                    .len();
                next_store.lists.push(list);
                next_store.set_last_used(list_name.clone());
                let msg = format!(
                    "Saved '{list_name}' — {} player(s) across {clubs_saved} clubs (CA ≤ {max_ca}, max 1 GK/club).",
                    active_ids.len()
                );
                if let Err(err) = state.commit_target_lists(next_store, &msg) {
                    status_note.set_text(&format!("Could not save list: {err}"));
                } else {
                    status_note.set_text(&msg);
                    list_name_entry.set_text("");
                }
            } else {
                let excl_note = if excl_ref.is_empty() {
                    String::new()
                } else {
                    format!(", {} club(s) excluded", excl_ref.len())
                };
                status_note.set_text(&format!(
                    "Preview ready: {} player(s) across {} clubs in {league} (CA ≤ {max_ca}, max 1 GK/club{excl_note}).",
                    active_ids.len(),
                    active_ids
                        .iter()
                        .filter_map(|id| id_map.get(id))
                        .filter_map(|p| match p.field("club_name") {
                            Some(FieldValue::String(s)) => Some(s.as_str()),
                            _ => None,
                        })
                        .collect::<BTreeSet<_>>()
                        .len()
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
    league_combo.connect_changed(move |_| {
        if !sync_lg_cb.get() {
            ec_league.borrow_mut().clear();
            rp_league(false);
        }
    });

    let rp_spin = Rc::clone(&render_preview);
    per_club_spin.connect_value_changed(move |_| rp_spin(false));

    let rp_ca = Rc::clone(&render_preview);
    max_ca_spin.connect_value_changed(move |_| rp_ca(false));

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
