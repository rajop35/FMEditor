use crate::{
    views::{attribute_toolbar, player_filters::PlayerFilterBar, saved_lists},
    widgets::{attr_badge, attr_css_class, ca_pa_badge, chip, debounce, pretty_field, section_label},
    AppState,
};
use adw::prelude::*;
use fmeditor_core::{
    backend::BackendMode,
    freeze::FreezeRule,
    leagues::{available_leagues, entity_league, has_live_leagues, is_first_division_club, league_first_division_cap},
    model::{numeric_bounds, Entity, EntityId, EntityKind, FieldPath, FieldValue},
    search::SearchIndex,
};
use std::{cell::RefCell, collections::{BTreeMap, BTreeSet, HashMap}, rc::Rc};

const TECHNICAL_FIELDS: &[&str] = &[
    "attributes.technical.corners", "attributes.technical.crossing",
    "attributes.technical.dribbling", "attributes.technical.finishing",
    "attributes.technical.first_touch", "attributes.technical.free_kicks",
    "attributes.technical.heading", "attributes.technical.long_shots",
    "attributes.technical.long_throws", "attributes.technical.marking",
    "attributes.technical.passing", "attributes.technical.penalty_taking",
    "attributes.technical.tackling", "attributes.technical.technique",
    "attributes.technical.versatility",
];

const MENTAL_FIELDS: &[&str] = &[
    "attributes.mental.aggression", "attributes.mental.anticipation",
    "attributes.mental.bravery", "attributes.mental.composure",
    "attributes.mental.concentration", "attributes.mental.decisions",
    "attributes.mental.determination", "attributes.mental.flair",
    "attributes.mental.leadership", "attributes.mental.off_the_ball",
    "attributes.mental.positioning", "attributes.mental.teamwork",
    "attributes.mental.vision", "attributes.mental.work_rate",
];

const PHYSICAL_FIELDS: &[&str] = &[
    "attributes.physical.acceleration", "attributes.physical.agility",
    "attributes.physical.balance", "attributes.physical.jumping_reach",
    "attributes.physical.natural_fitness", "attributes.physical.pace",
    "attributes.physical.stamina", "attributes.physical.strength",
];

const GK_FIELDS: &[&str] = &[
    "attributes.goalkeeping.aerial_reach", "attributes.goalkeeping.command_of_area",
    "attributes.goalkeeping.communication", "attributes.goalkeeping.eccentricity",
    "attributes.goalkeeping.handling", "attributes.goalkeeping.kicking",
    "attributes.goalkeeping.one_on_ones", "attributes.goalkeeping.punching",
    "attributes.goalkeeping.reflexes", "attributes.goalkeeping.rushing_out",
    "attributes.goalkeeping.throwing",
];

const HIDDEN_FIELDS: &[&str] = &[
    "attributes.hidden.adaptability", "attributes.hidden.ambition",
    "attributes.hidden.controversy", "attributes.hidden.loyalty",
    "attributes.hidden.pressure", "attributes.hidden.professionalism",
    "attributes.hidden.sportsmanship", "attributes.hidden.temperament",
];

const POSITION_FIELDS: &[&str] = &[
    "position.goalkeeper", "position.left_back", "position.centre_back",
    "position.right_back", "position.wing_back_left", "position.wing_back_right",
    "position.defensive_midfield", "position.left_midfield",
    "position.central_midfield", "position.right_midfield",
    "position.attacking_midfield_left", "position.attacking_midfield_centre",
    "position.attacking_midfield_right", "position.striker",
];

fn best_position_code(player: &Entity) -> Option<&'static str> {
    const MAP: &[(&str, &str)] = &[
        ("position.goalkeeper", "GK"),
        ("position.centre_back", "CB"),
        ("position.left_back", "LB"),
        ("position.right_back", "RB"),
        ("position.wing_back_left", "LWB"),
        ("position.wing_back_right", "RWB"),
        ("position.defensive_midfield", "DM"),
        ("position.central_midfield", "CM"),
        ("position.left_midfield", "LM"),
        ("position.right_midfield", "RM"),
        ("position.attacking_midfield_centre", "CAM"),
        ("position.attacking_midfield_left", "LW"),
        ("position.attacking_midfield_right", "RW"),
        ("position.striker", "ST"),
    ];
    let mut best: Option<(&'static str, f64)> = None;
    for &(field, code) in MAP {
        let Some(score) = player.field(field).and_then(FieldValue::as_f64) else {
            continue;
        };
        if score <= 0.0 {
            continue;
        }
        if best.map_or(true, |(_, b)| score > b) {
            best = Some((code, score));
        }
    }
    best.map(|(code, _)| code)
}

pub fn build(page: &gtk::Box, state: &AppState) {
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let search = gtk::SearchEntry::new();
    search.set_hexpand(true);
    search.set_placeholder_text(Some("Search player name, nationality, or club…"));
    let quick_filter = gtk::ComboBoxText::new();
    for (id, label) in [
        ("all", "ALL PLAYERS"),
        ("wonderkids", "WONDERKIDS (≤21, PA≥150)"),
        ("injured", "INJURED"),
        ("banned", "BANNED"),
        ("unhappy", "UNHAPPY"),
        ("expiring", "EXPIRING (≤1 YR)"),
    ] {
        quick_filter.append(Some(id), label);
    }
    quick_filter.set_active_id(Some("all"));
    let count_lbl = gtk::Label::new(Some("0"));
    count_lbl.add_css_class("chip");
    count_lbl.add_css_class("chip-gold");
    controls.append(&search);
    controls.append(&quick_filter);
    controls.append(&count_lbl);
    page.append(&controls);

    // Cascading League -> Club filter bar + one-click add-shown-squad to last-used list
    let lc_bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let league_lbl = gtk::Label::new(Some("LEAGUE"));
    league_lbl.add_css_class("retro-section");
    let league_combo = gtk::ComboBoxText::new();
    league_combo.append(Some("__all__"), "ALL LEAGUES");
    league_combo.set_active_id(Some("__all__"));

    let club_lbl = gtk::Label::new(Some("CLUB"));
    club_lbl.add_css_class("retro-section");
    let club_combo = gtk::ComboBoxText::new();
    club_combo.set_hexpand(true);

    let club_search = gtk::SearchEntry::new();
    club_search.set_placeholder_text(Some("Search club by name…"));
    club_search.set_width_chars(22);

    let add_shown_btn = gtk::Button::with_label("[⚡ ADD SHOWN TO LIST]");
    add_shown_btn.add_css_class("retro-gold");
    add_shown_btn.set_tooltip_text(Some("Add all currently listed players to your last-used Saved Target List"));

    lc_bar.append(&league_lbl);
    lc_bar.append(&league_combo);
    lc_bar.append(&club_lbl);
    lc_bar.append(&club_combo);
    lc_bar.append(&club_search);
    lc_bar.append(&add_shown_btn);
    page.append(&lc_bar);

    let pfilter_bar = PlayerFilterBar::new(false);
    page.append(&pfilter_bar.widget);

    let syncing_clubs = Rc::new(std::cell::Cell::new(false));
    let syncing_leagues = Rc::new(std::cell::Cell::new(false));

    // Fixed-split layout (replaces draggable GtkPaned slider so panes never overlap on mistouch).
    let split_box = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    split_box.set_vexpand(true);

    let list = gtk::ListBox::new();
    list.add_css_class("retro-list");
    list.set_selection_mode(gtk::SelectionMode::Single);
    let list_scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .overlay_scrolling(false)
        .child(&list)
        .build();
    list_scroll.set_placement(gtk::CornerType::TopRight);
    list_scroll.set_size_request(410, -1);
    split_box.append(&list_scroll);

    let sep = gtk::Separator::new(gtk::Orientation::Vertical);
    split_box.append(&sep);

    let detail_holder = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .build();
    let detail_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    detail_box.set_margin_start(6);
    detail_box.set_margin_end(6);
    let placeholder = gtk::Label::new(Some("← Select a player from the squad roster to inspect & edit."));
    placeholder.add_css_class("retro-dim");
    placeholder.set_margin_top(40);
    detail_box.append(&placeholder);
    detail_holder.set_child(Some(&detail_box));
    split_box.append(&detail_holder);
    page.append(&split_box);

    let init_players = state.backend().list_entities(EntityKind::Player).unwrap_or_default();
    let init_index = SearchIndex::build(&init_players);
    let init_map: HashMap<EntityId, usize> = init_players.iter().enumerate().map(|(i, p)| (p.id, i)).collect();
    let all_players = Rc::new(RefCell::new(init_players));
    let search_index = Rc::new(RefCell::new(init_index));
    let id_to_idx = Rc::new(RefCell::new(init_map));
    let filtered_ids = Rc::new(RefCell::new(Vec::<EntityId>::new()));
    let selected_id = Rc::new(RefCell::new(None::<EntityId>));

    let render_list: Rc<dyn Fn()> = {
        let all_players = Rc::clone(&all_players);
        let search_index = Rc::clone(&search_index);
        let id_to_idx = Rc::clone(&id_to_idx);
        let filtered_ids = Rc::clone(&filtered_ids);
        let list = list.clone();
        let list_scroll = list_scroll.clone();
        let search = search.clone();
        let quick_filter = quick_filter.clone();
        let league_combo = league_combo.clone();
        let club_combo = club_combo.clone();
        let club_search = club_search.clone();
        let pfilter_bar = pfilter_bar.clone();
        let count_lbl = count_lbl.clone();
        let state = state.clone();
        Rc::new(move || {
            let saved_vscroll = list_scroll.vadjustment().value();
            let query = search.text().trim().to_owned();
            let club_query = fmeditor_core::search::fold_ascii(club_search.text().trim());
            let mode = quick_filter.active_id().unwrap_or_else(|| "all".into());
            let sel_league = league_combo.active_id().unwrap_or_else(|| "__all__".into());
            let sel_club = club_combo.active_id().unwrap_or_else(|| "__all__".into());
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            let players_ref = all_players.borrow();
            let map_ref = id_to_idx.borrow();
            let mut ordered_ids: Vec<EntityId> = if query.is_empty() {
                players_ref.iter().map(|p| p.id).collect()
            } else {
                search_index.borrow().search(&query, 4_000)
            };
            // Always sort displayed players by CA descending (tie-break PA descending) so top players stay on top.
            if query.is_empty() {
                ordered_ids.sort_by(|a, b| {
                    let pa = map_ref.get(a).map(|&i| &players_ref[i]);
                    let pb = map_ref.get(b).map(|&i| &players_ref[i]);
                    let ca_a = pa.and_then(|p| p.field("attributes.ca")).and_then(FieldValue::as_f64).unwrap_or(0.0);
                    let ca_b = pb.and_then(|p| p.field("attributes.ca")).and_then(FieldValue::as_f64).unwrap_or(0.0);
                    ca_b.total_cmp(&ca_a).then_with(|| {
                        let pot_a = pa.and_then(|p| p.field("attributes.pa")).and_then(FieldValue::as_f64).unwrap_or(0.0);
                        let pot_b = pb.and_then(|p| p.field("attributes.pa")).and_then(FieldValue::as_f64).unwrap_or(0.0);
                        pot_b.total_cmp(&pot_a)
                    })
                });
            }
            let mut ids = Vec::new();
            let mut total_matched = 0usize;
            for pid in ordered_ids {
                let Some(&idx) = map_ref.get(&pid) else { continue };
                let player = &players_ref[idx];
                if sel_league != "__all__" || sel_club != "__all__" || !club_query.is_empty() {
                    let cname = match player.field("club_name") {
                        Some(FieldValue::String(s)) => s.as_str(),
                        _ => "",
                    };
                    if !club_query.is_empty() {
                        if !fmeditor_core::search::fold_ascii(cname).contains(&club_query) {
                            continue;
                        }
                    } else {
                        if sel_club != "__all__" && cname != sel_club.as_str() {
                            continue;
                        }
                        if sel_league != "__all__" && entity_league(player) != sel_league.as_str() {
                            continue;
                        }
                    }
                }
                if !pfilter_bar.matches(player) {
                    continue;
                }
                let ok = match mode.as_str() {
                    "wonderkids" => {
                        player.field("age").and_then(FieldValue::as_f64).unwrap_or(99.0) <= 21.0
                            && player.field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0) >= 150.0
                    }
                    "injured" => player.field("status.injured") == Some(&FieldValue::Bool(true)),
                    "banned" => player.field("status.banned") == Some(&FieldValue::Bool(true)),
                    "unhappy" => player.field("status.unhappy") == Some(&FieldValue::Bool(true)),
                    "expiring" => {
                        player.field("contract.years_remaining").and_then(FieldValue::as_f64).unwrap_or(99.0) <= 1.0
                    }
                    _ => true,
                };
                if !ok {
                    continue;
                }
                total_matched += 1;
                if ids.len() >= 250 {
                    continue;
                }
                ids.push(player.id);
                let row_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                let left = gtk::Box::new(gtk::Orientation::Vertical, 1);
                left.set_hexpand(true);
                let name = gtk::Label::new(Some(&player.name));
                name.set_xalign(0.0);
                name.set_ellipsize(gtk::pango::EllipsizeMode::End);
                let age = player.field("age").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let nat_disp = match player.field("nationality") {
                    Some(FieldValue::String(s)) => s.as_str(),
                    _ => "—",
                };
                let meta_text = if let Some(pos) = best_position_code(player) {
                    format!("AGE {age:.0}  •  {pos}  •  {nat_disp}")
                } else {
                    format!("AGE {age:.0}  •  {nat_disp}")
                };
                let meta = gtk::Label::new(Some(&meta_text));
                meta.add_css_class("retro-subtitle");
                meta.set_xalign(0.0);
                left.append(&name);
                left.append(&meta);
                row_box.append(&left);

                if player.field("status.injured") == Some(&FieldValue::Bool(true)) {
                    row_box.append(&chip("INJ", "chip-inj"));
                }
                if player.field("status.banned") == Some(&FieldValue::Bool(true)) {
                    row_box.append(&chip("BAN", "chip-ban"));
                }
                if player.field("status.unhappy") == Some(&FieldValue::Bool(true)) {
                    row_box.append(&chip("UNH", "chip-unh"));
                }
                let ca = player.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let pa = player.field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0);
                row_box.append(&ca_pa_badge(ca, pa));
                let add_btn = saved_lists::add_to_list_button(player.id, &state);
                add_btn.set_label("+");
                row_box.append(&add_btn);
                row_box.append(&saved_lists::quick_add_button(player.id, &state, true));

                let list_row = gtk::ListBoxRow::new();
                list_row.set_child(Some(&row_box));
                list.append(&list_row);
            }
            if total_matched > ids.len() {
                count_lbl.set_text(&format!("{} / {} SHOWN", ids.len(), total_matched));
            } else {
                count_lbl.set_text(&format!("{} SHOWN", ids.len()));
            }
            *filtered_ids.borrow_mut() = ids;
            // Restore scroll position on next GTK layout idle tick so list never jumps to the top.
            if saved_vscroll > 0.0 {
                let adj = list_scroll.vadjustment();
                gtk::glib::idle_add_local_once(move || {
                    let max_val = (adj.upper() - adj.page_size()).max(0.0);
                    adj.set_value(saved_vscroll.min(max_val));
                });
            }
        })
    };

    let render_detail: Rc<dyn Fn(EntityId)> = {
        let state = state.clone();
        let detail_box = detail_box.clone();
        Rc::new(move |id: EntityId| {
            while let Some(child) = detail_box.first_child() {
                detail_box.remove(&child);
            }
            let Ok(player) = state.backend().get_entity(id) else {
                detail_box.append(&gtk::Label::new(Some("Player no longer available.")));
                return;
            };
            populate_player_detail(&detail_box, &player, &state);
        })
    };

    let rebuild_league_combo: Rc<dyn Fn()> = {
        let all_players = Rc::clone(&all_players);
        let league_combo = league_combo.clone();
        let syncing = Rc::clone(&syncing_leagues);
        Rc::new(move || {
            syncing.set(true);
            let prev = league_combo.active_id();
            let leagues = available_leagues(&all_players.borrow());
            league_combo.remove_all();
            league_combo.append(Some("__all__"), "ALL LEAGUES");
            for l in &leagues {
                league_combo.append(Some(l), l);
            }
            if let Some(prev_id) = prev {
                if prev_id == "__all__" || leagues.iter().any(|l| l == prev_id.as_str()) {
                    league_combo.set_active_id(Some(&prev_id));
                } else {
                    league_combo.set_active_id(Some("__all__"));
                }
            } else {
                league_combo.set_active_id(Some("__all__"));
            }
            syncing.set(false);
        })
    };

    // Populate Club dropdown from loaded players for the selected League, sorted by popularity (top-5 squad CA sum).
    let rebuild_club_combo: Rc<dyn Fn()> = {
        let all_players = Rc::clone(&all_players);
        let league_combo = league_combo.clone();
        let club_combo = club_combo.clone();
        let syncing = Rc::clone(&syncing_clubs);
        Rc::new(move || {
            syncing.set(true);
            let prev = club_combo.active_id();
            let sel_league = league_combo.active_id().unwrap_or_else(|| "__all__".into());
            let players_ref = all_players.borrow();
            let live_mode = has_live_leagues(&players_ref);
            let mut club_cas: HashMap<String, Vec<f64>> = HashMap::new();
            for p in players_ref.iter() {
                if let Some(FieldValue::String(cname)) = p.field("club_name") {
                    if !cname.is_empty()
                        && (live_mode || is_first_division_club(cname))
                        && (sel_league == "__all__" || entity_league(p) == sel_league.as_str())
                    {
                        let ca = p.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
                        club_cas.entry(cname.clone()).or_default().push(ca);
                    }
                }
            }
            let mut ranked_clubs: Vec<(String, f64)> = club_cas
                .into_iter()
                .map(|(cname, mut cas)| {
                    cas.sort_by(|a, b| b.total_cmp(a));
                    let score: f64 = cas.into_iter().take(5).sum();
                    (cname, score)
                })
                .collect();
            ranked_clubs.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

            let max_clubs = if sel_league == "__all__" {
                300
            } else if live_mode {
                ranked_clubs.len()
            } else {
                league_first_division_cap(sel_league.as_str()).unwrap_or(300)
            };
            ranked_clubs.truncate(max_clubs);

            let present: BTreeSet<&str> = ranked_clubs.iter().map(|(n, _)| n.as_str()).collect();
            club_combo.remove_all();
            club_combo.append(Some("__all__"), "ALL CLUBS");
            for (cname, _score) in &ranked_clubs {
                club_combo.append(Some(cname), cname);
            }
            if let Some(prev_id) = prev {
                if prev_id == "__all__" || present.contains(prev_id.as_str()) {
                    club_combo.set_active_id(Some(&prev_id));
                } else {
                    club_combo.set_active_id(Some("__all__"));
                }
            } else {
                club_combo.set_active_id(Some("__all__"));
            }
            syncing.set(false);
        })
    };

    // Initial render
    rebuild_league_combo();
    rebuild_club_combo();
    render_list();

    let rl_search = Rc::clone(&render_list);
    let debounced_search = debounce(std::time::Duration::from_millis(60), move || rl_search());
    search.connect_search_changed(move |_| debounced_search());
    let rl_filter = Rc::clone(&render_list);
    quick_filter.connect_changed(move |_| rl_filter());
    let rcc_league = Rc::clone(&rebuild_club_combo);
    let rl_league = Rc::clone(&render_list);
    let sync_league_cb = Rc::clone(&syncing_leagues);
    league_combo.connect_changed(move |_| {
        if !sync_league_cb.get() {
            rcc_league();
            rl_league();
        }
    });
    let rl_club = Rc::clone(&render_list);
    let sync_club_cb = Rc::clone(&syncing_clubs);
    club_combo.connect_changed(move |_| {
        if !sync_club_cb.get() {
            rl_club();
        }
    });
    let rl_club_search = Rc::clone(&render_list);
    let debounced_club_search = debounce(std::time::Duration::from_millis(60), move || rl_club_search());
    club_search.connect_search_changed(move |_| debounced_club_search());
    let rl_pf = Rc::clone(&render_list);
    pfilter_bar.connect_changed(move || rl_pf());
    let st_add_all = state.clone();
    let fids_add_all = Rc::clone(&filtered_ids);
    add_shown_btn.connect_clicked(move |_| {
        let ids = fids_add_all.borrow().clone();
        saved_lists::quick_add_many(&ids, &st_add_all);
    });

    let sel_id_cb = Rc::clone(&selected_id);
    let filt_cb = Rc::clone(&filtered_ids);
    let rd_cb = Rc::clone(&render_detail);
    list.connect_row_selected(move |_, row| {
        let Some(row) = row else { return };
        if let Some(id) = filt_cb.borrow().get(row.index() as usize).copied() {
            *sel_id_cb.borrow_mut() = Some(id);
            rd_cb(id);
        }
    });

    // Global refresh hook — eliminates stale snapshots across edits, bulk, templates, undo/redo!
    let st_ref = state.clone();
    let all_ref = Rc::clone(&all_players);
    let idx_ref = Rc::clone(&search_index);
    let map_ref = Rc::clone(&id_to_idx);
    let rl_ref = Rc::clone(&render_list);
    let rd_ref = Rc::clone(&render_detail);
    let sel_ref = Rc::clone(&selected_id);
    let rebuild_league_combo_backend = Rc::clone(&rebuild_league_combo);
    let rebuild_club_combo_backend = Rc::clone(&rebuild_club_combo);
    state.on_refresh_kinds(
        vec![crate::ChangeKind::Entities, crate::ChangeKind::BackendSwapped],
        move || {
        if let Ok(fresh) = st_ref.backend().list_entities(EntityKind::Player) {
            *idx_ref.borrow_mut() = SearchIndex::build(&fresh);
            *map_ref.borrow_mut() = fresh.iter().enumerate().map(|(i, p)| (p.id, i)).collect();
            *all_ref.borrow_mut() = fresh;
            rebuild_league_combo_backend();
            rebuild_club_combo_backend();
            rl_ref();
            if let Some(id) = *sel_ref.borrow() {
                rd_ref(id);
            }
        }
        },
    );

    let st_entity = state.clone();
    let all_entity = Rc::clone(&all_players);
    let idx_entity = Rc::clone(&search_index);
    let rl_entity = Rc::clone(&render_list);
    let rd_entity = Rc::clone(&render_detail);
    let sel_entity = Rc::clone(&selected_id);
    let map_entity = Rc::clone(&id_to_idx);
    state.on_entity_updated(move |id| {
        let Some(index) = map_entity.borrow().get(&id).copied() else { return };
        let Ok(updated) = st_entity.backend().get_entity(id) else { return };
        let name_changed = {
            let mut entities = all_entity.borrow_mut();
            let name_changed = entities[index].name != updated.name;
            entities[index] = updated;
            name_changed
        };
        if name_changed {
            *idx_entity.borrow_mut() = SearchIndex::build(&all_entity.borrow());
        }
        if name_changed {
            rebuild_club_combo();
        }
        rl_entity();
        if *sel_entity.borrow() == Some(id) {
            rd_entity(id);
        }
    });
}

fn populate_player_detail(container: &gtk::Box, player: &Entity, state: &AppState) {
    // Player header card
    let header_card = gtk::Box::new(gtk::Orientation::Vertical, 6);
    header_card.add_css_class("retro-banner");
    let top_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let name_lbl = gtk::Label::new(Some(&player.name.to_uppercase()));
    name_lbl.add_css_class("retro-brand");
    name_lbl.set_hexpand(true);
    name_lbl.set_xalign(0.0);
    top_row.append(&name_lbl);

    let ca = player.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
    let pa = player.field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0);
    let rca = player.field("attributes.rca").and_then(FieldValue::as_f64).unwrap_or(0.0);
    top_row.append(&chip(&format!("CA {ca:.0}"), "chip-gold"));
    top_row.append(&chip(&format!("PA {pa:.0}"), "chip-ok"));
    top_row.append(&chip(&format!("RCA {rca:.0}"), "attr-mid"));
    top_row.append(&saved_lists::add_to_list_button(player.id, state));
    top_row.append(&saved_lists::quick_add_button(player.id, state, false));
    header_card.append(&top_row);

    let meta_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let age = player.field("age").and_then(FieldValue::as_f64).unwrap_or(0.0);
    let years = player.field("contract.years_remaining").and_then(FieldValue::as_f64).unwrap_or(0.0);
    let wage = player.field("contract.wage").map(FieldValue::format_short).unwrap_or_else(|| "—".into());
    let morale = player.field("condition.morale").and_then(FieldValue::as_f64).unwrap_or(0.0);
    let fitness = player.field("condition.fitness").and_then(FieldValue::as_f64).unwrap_or(0.0);
    let sharpness = player.field("condition.sharpness").and_then(FieldValue::as_f64).unwrap_or(0.0);
    let morale_disp = if state.backend().mode() == BackendMode::Demo {
        format!("{morale:.0}%")
    } else {
        format!("{morale:.0}/20")
    };
    let meta = gtk::Label::new(Some(&format!(
        "ID #{}  |  AGE {age:.0}  |  CONTRACT {years:.0}Y  |  WAGE {wage}  |  MORALE {morale_disp}  |  FIT {fitness:.0}%  |  SHARP {sharpness:.0}%",
        player.id.0
    )));
    meta.add_css_class("retro-mono");
    meta.set_xalign(0.0);
    meta_row.append(&meta);
    header_card.append(&meta_row);

    let chip_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    if player.field("status.injured") == Some(&FieldValue::Bool(true)) {
        let days = player.field("injury.days_remaining").and_then(FieldValue::as_f64).unwrap_or(0.0);
        chip_row.append(&chip(&format!("INJURED {days:.0}D"), "chip-inj"));
    }
    if player.field("status.banned") == Some(&FieldValue::Bool(true)) {
        let m = player.field("ban.matches_remaining").and_then(FieldValue::as_f64).unwrap_or(0.0);
        chip_row.append(&chip(&format!("BANNED {m:.0}M"), "chip-ban"));
    }
    if player.field("status.unhappy") == Some(&FieldValue::Bool(true)) {
        chip_row.append(&chip("UNHAPPY", "chip-unh"));
    }
    if player.field("status.on_loan") == Some(&FieldValue::Bool(true)) {
        chip_row.append(&chip("ON LOAN", "chip-loan"));
    }
    if let Some(FieldValue::String(traits)) = player.field("traits") {
        if !traits.is_empty() {
            chip_row.append(&chip(&format!("TRAIT: {traits}"), "chip-gold"));
        }
    }
    header_card.append(&chip_row);
    container.append(&header_card);

    // One-click quick fix strip
    let quick_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    quick_row.append(&quick_btn("[HEAL]", "retro-accent", state, player, "Heal player", vec![
        ("status.injured", FieldValue::Bool(false)),
        ("injury.days_remaining", FieldValue::U8(0)),
    ]));
    quick_row.append(&quick_btn("[CLEAR BAN]", "retro-gold", state, player, "Clear ban", vec![
        ("status.banned", FieldValue::Bool(false)),
        ("ban.matches_remaining", FieldValue::U8(0)),
    ]));
    let max_morale = if state.backend().mode() == BackendMode::Demo { 100 } else { 20 };
    quick_row.append(&quick_btn("[MAX MORALE]", "retro-accent", state, player, "Max morale", vec![
        ("condition.morale", FieldValue::U8(max_morale)),
        ("status.unhappy", FieldValue::Bool(false)),
    ]));
    quick_row.append(&quick_btn("[MAX FIT]", "retro-accent", state, player, "Max fitness & sharpness", vec![
        ("condition.fitness", FieldValue::U8(100)),
        ("condition.sharpness", FieldValue::U8(100)),
    ]));
    let ext_years = ((years + 1.0).min(99.0)) as u8;
    quick_row.append(&quick_btn("[+1YR CONTRACT]", "", state, player, "Extend contract +1yr", vec![
        ("contract.years_remaining", FieldValue::U8(ext_years)),
    ]));
    container.append(&quick_row);
    attribute_toolbar::append(container, player, state);

    // Core CA/PA/RCA & Condition quick numeric strip
    let core_panel = gtk::Box::new(gtk::Orientation::Vertical, 6);
    core_panel.add_css_class("retro-panel");
    core_panel.append(&section_label("Core Ability & Condition"));
    let core_grid = gtk::Grid::new();
    core_grid.set_row_spacing(6);
    core_grid.set_column_spacing(10);
    for (idx, path) in [
        "attributes.ca", "attributes.pa", "attributes.rca",
        "condition.morale", "condition.fitness", "condition.sharpness",
        "contract.years_remaining", "footedness.left", "footedness.right",
    ].iter().enumerate() {
        let cell = build_editable_attr_row(player, path, state, false);
        core_grid.attach(&cell, (idx % 3) as i32, (idx / 3) as i32, 1, 1);
    }
    core_panel.append(&core_grid);
    container.append(&core_panel);

    // Identity, Club, Country, Age/DOB, Height & Never Retire panel
    let id_panel = build_identity_panel(player, state);
    container.append(&id_panel);

    // Tabbed FM-style 1-20 attribute grids
    let notebook = gtk::Notebook::new();
    for (tab_title, fields) in [
        ("TECHNICAL", TECHNICAL_FIELDS),
        ("MENTAL", MENTAL_FIELDS),
        ("PHYSICAL", PHYSICAL_FIELDS),
        ("GOALKEEPING", GK_FIELDS),
        ("HIDDEN", HIDDEN_FIELDS),
        ("POSITIONS", POSITION_FIELDS),
    ] {
        let grid = gtk::Grid::new();
        grid.set_row_spacing(5);
        grid.set_column_spacing(8);
        grid.set_margin_top(10);
        grid.set_margin_bottom(10);
        grid.set_margin_start(10);
        grid.set_margin_end(10);
        for (idx, path) in fields.iter().enumerate() {
            let cell = build_editable_attr_row(player, path, state, true);
            grid.attach(&cell, (idx % 2) as i32, (idx / 2) as i32, 1, 1);
        }
        notebook.append_page(&grid, Some(&gtk::Label::new(Some(tab_title))));
    }
    container.append(&notebook);
}

fn build_identity_panel(player: &Entity, state: &AppState) -> gtk::Box {
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 6);
    panel.add_css_class("retro-panel");
    panel.append(&section_label("Identity, Age/DOB, Height, Country, Club & Career"));

    let row1 = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    // Age -> adapts DOB year automatically
    let dob_year = player.field("dob.year").and_then(FieldValue::as_f64).unwrap_or(2000.0);
    let dob_day = player.field("dob.day").and_then(FieldValue::as_f64).unwrap_or(1.0);
    let age_val = player.field("age").and_then(FieldValue::as_f64).unwrap_or(2026.0 - dob_year);
    row1.append(&gtk::Label::new(Some("AGE")));
    let age_spin = gtk::SpinButton::with_range(14.0, 60.0, 1.0);
    age_spin.set_value(age_val.clamp(14.0, 60.0));
    age_spin.set_width_chars(4);
    let age_btn = gtk::Button::with_label("SET");
    let st_age = state.clone();
    let pid_age = player.id;
    let old_age = player.fields.get(&FieldPath::from("age")).cloned();
    let age_sp_cb = age_spin.clone();
    age_btn.connect_clicked(move |_| {
        let Some(old) = old_age.clone() else { return };
        let Some(new) = old.with_numeric(age_sp_cb.value().clamp(14.0, 60.0)) else { return };
        let mut tx = BTreeMap::new();
        tx.insert(
            pid_age,
            (
                [(FieldPath::from("age"), old)].into(),
                [(FieldPath::from("age"), new)].into(),
            ),
        );
        if let Err(err) = st_age.commit_batch("Edit Age & adapt DOB", &tx) {
            st_age.status_label.set_text(&format!("[ERR] {err}"));
        }
    });
    let dob_lbl = gtk::Label::new(Some(&format!("(DOB: Day {dob_day:.0}/{dob_year:.0})")));
    dob_lbl.add_css_class("retro-dim");
    row1.append(&age_spin);
    row1.append(&age_btn);
    row1.append(&dob_lbl);

    // Height (cm)
    let h_val = player.field("height").and_then(FieldValue::as_f64).unwrap_or(180.0);
    row1.append(&gtk::Label::new(Some("HEIGHT (cm)")));
    let h_spin = gtk::SpinButton::with_range(120.0, 230.0, 1.0);
    h_spin.set_value(h_val.clamp(120.0, 230.0));
    h_spin.set_width_chars(5);
    let h_btn = gtk::Button::with_label("SET");
    let st_h = state.clone();
    let pid_h = player.id;
    let old_h = player.fields.get(&FieldPath::from("height")).cloned();
    let h_sp_cb = h_spin.clone();
    h_btn.connect_clicked(move |_| {
        let Some(old) = old_h.clone() else { return };
        let Some(new) = old.with_numeric(h_sp_cb.value().clamp(120.0, 230.0)) else { return };
        let mut tx = BTreeMap::new();
        tx.insert(
            pid_h,
            (
                [(FieldPath::from("height"), old)].into(),
                [(FieldPath::from("height"), new)].into(),
            ),
        );
        if let Err(err) = st_h.commit_batch("Edit Height", &tx) {
            st_h.status_label.set_text(&format!("[ERR] {err}"));
        }
    });
    row1.append(&h_spin);
    row1.append(&h_btn);

    // Never Retire button (sets PPM bit 50 "Will Play As Long As Possible", clears bit 49, freezes age/dob.year)
    const BIT_RETIRE_AT_TOP: u64 = 1u64 << 49;
    const BIT_PLAY_LONG: u64 = 1u64 << 50;
    let cur_mask = match player.field("traits_mask") {
        Some(FieldValue::U64(m)) => *m,
        _ => 0,
    };
    let already_never = (cur_mask & BIT_PLAY_LONG) != 0
        && state.freezes.borrow().is_frozen(player.id, &FieldPath::from("age"));
    let nr_btn = gtk::Button::with_label(if already_never {
        "[★ NEVER RETIRE: ON]"
    } else {
        "[★ NEVER RETIRE]"
    });
    nr_btn.add_css_class(if already_never { "retro-freeze-on" } else { "retro-gold" });
    nr_btn.set_tooltip_text(Some(
        "Sets career trait 'Play As Long As Possible', clears 'Retire At Top', and freezes Age/DOB against retirement.",
    ));
    let st_nr = state.clone();
    let pid_nr = player.id;
    let old_mask_opt = player.fields.get(&FieldPath::from("traits_mask")).cloned();
    let age_opt = player.fields.get(&FieldPath::from("age")).cloned();
    let dob_yr_opt = player.fields.get(&FieldPath::from("dob.year")).cloned();
    nr_btn.connect_clicked(move |_| {
        if let Some(old_m) = old_mask_opt.clone() {
            let new_m = (cur_mask & !BIT_RETIRE_AT_TOP) | BIT_PLAY_LONG;
            let mut tx = BTreeMap::new();
            tx.insert(
                pid_nr,
                (
                    [(FieldPath::from("traits_mask"), old_m)].into(),
                    [(FieldPath::from("traits_mask"), FieldValue::U64(new_m))].into(),
                ),
            );
            let _ = st_nr.commit_batch("Enable Never Retire trait", &tx);
        }
        if let Some(a) = age_opt.clone() {
            st_nr.freezes.borrow_mut().add(FreezeRule {
                entity_id: pid_nr,
                field: FieldPath::from("age"),
                value: a,
            });
        }
        if let Some(y) = dob_yr_opt.clone() {
            st_nr.freezes.borrow_mut().add(FreezeRule {
                entity_id: pid_nr,
                field: FieldPath::from("dob.year"),
                value: y,
            });
        }
        let _ = st_nr.persist_freezes_safe();
        st_nr.notify_entity_updated(pid_nr, &format!(
            "[NEVER RETIRE] Locked Age/DOB & set career longevity trait on #{}.",
            pid_nr.0
        ));
    });
    row1.append(&nr_btn);
    panel.append(&row1);

    // Row 2: Country / Nationality & Club
    let row2 = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row2.append(&gtk::Label::new(Some("COUNTRY")));
    if let Some(FieldValue::String(nat)) = player.field("nationality") {
        let nat_entry = gtk::Entry::new();
        nat_entry.set_text(nat);
        nat_entry.set_width_chars(16);
        let nat_btn = gtk::Button::with_label("SET");
        let st_n = state.clone();
        let pid_n = player.id;
        let old_n = FieldValue::String(nat.clone());
        let ne_cb = nat_entry.clone();
        nat_btn.connect_clicked(move |_| {
            let new_n = FieldValue::String(ne_cb.text().trim().to_owned());
            if new_n == old_n {
                return;
            }
            let mut tx = BTreeMap::new();
            tx.insert(
                pid_n,
                (
                    [(FieldPath::from("nationality"), old_n.clone())].into(),
                    [(FieldPath::from("nationality"), new_n)].into(),
                ),
            );
            let _ = st_n.commit_batch("Edit Country", &tx);
        });
        row2.append(&nat_entry);
        row2.append(&nat_btn);
    } else {
        let ro = gtk::Label::new(Some("Unmapped in live FM26 (safe R/O)"));
        ro.add_css_class("retro-dim");
        row2.append(&ro);
    }

    row2.append(&gtk::Label::new(Some("CLUB")));
    if let Some(old_cid) = player.fields.get(&FieldPath::from("club_id")).cloned() {
        let clubs = state.backend().list_entities(EntityKind::Club).unwrap_or_default();
        let combo = gtk::ComboBoxText::new();
        for c in clubs.iter().take(150) {
            combo.append(Some(&c.id.0.to_string()), &format!("{} (#{})", c.name, c.id.0));
        }
        if let Some(cid) = old_cid.as_f64() {
            combo.set_active_id(Some(&format!("{cid:.0}")));
        }
        let move_btn = gtk::Button::with_label("MOVE");
        move_btn.add_css_class("retro-accent");
        let st_c = state.clone();
        let pid_c = player.id;
        let cb_clone = combo.clone();
        move_btn.connect_clicked(move |_| {
            let Some(id_str) = cb_clone.active_id() else { return };
            let Ok(target_cid) = id_str.parse::<i32>() else { return };
            let mut tx = BTreeMap::new();
            tx.insert(
                pid_c,
                (
                    [(FieldPath::from("club_id"), old_cid.clone())].into(),
                    [(FieldPath::from("club_id"), FieldValue::I32(target_cid))].into(),
                ),
            );
            let _ = st_c.commit_batch(format!("Move player to club #{target_cid}"), &tx);
        });
        row2.append(&combo);
        row2.append(&move_btn);
    } else {
        let cname = match player.field("club_name") {
            Some(FieldValue::String(s)) if !s.is_empty() => s.as_str(),
            _ => "Free Agent / Unknown",
        };
        let lbl = gtk::Label::new(Some(&format!("{cname} (read-only in live FM26 to protect squad vectors)")));
        lbl.add_css_class("retro-dim");
        row2.append(&lbl);
    }
    panel.append(&row2);

    panel
}

fn build_editable_attr_row(player: &Entity, path_str: &str, state: &AppState, color_badge: bool) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.add_css_class("attr-row");
    row.set_hexpand(true);

    let path = FieldPath::from(path_str);
    let label = gtk::Label::new(Some(&pretty_field(path_str)));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_width_chars(16);
    row.append(&label);

    let current_val = player.fields.get(&path).cloned();
    let num = current_val.as_ref().and_then(FieldValue::as_f64).unwrap_or(0.0);
    let (min, max) = numeric_bounds(&path).unwrap_or((0.0, 200.0));

    let badge = if color_badge {
        attr_badge(num)
    } else {
        let lbl = gtk::Label::new(Some(&format!("{num:.0}")));
        lbl.add_css_class("attr-badge");
        lbl.add_css_class("chip-gold");
        lbl
    };
    row.append(&badge);

    let spin = gtk::SpinButton::with_range(min, max, 1.0);
    spin.set_value(num);
    spin.set_width_chars(4);
    row.append(&spin);

    let set_btn = gtk::Button::with_label("SET");
    let st_set = state.clone();
    let pid = player.id;
    let p_path = path.clone();
    let old_opt = current_val.clone();
    let spin_cb = spin.clone();
    let badge_cb = badge.clone();
    set_btn.connect_clicked(move |_| {
        let Some(old) = old_opt.clone() else { return };
        let bounded = spin_cb.value().clamp(min, max);
        let Some(new) = old.with_numeric(bounded) else { return };
        if new == old {
            return;
        }
        if color_badge {
            for c in ["attr-poor", "attr-mid", "attr-good", "attr-elite"] {
                badge_cb.remove_css_class(c);
            }
            badge_cb.add_css_class(attr_css_class(bounded));
        }
        badge_cb.set_text(&format!("{bounded:.0}"));
        let mut tx = BTreeMap::new();
        tx.insert(
            pid,
            (
                [(p_path.clone(), old)].into(),
                [(p_path.clone(), new)].into(),
            ),
        );
        if let Err(err) = st_set.commit_batch(format!("Edit {}", pretty_field(&p_path.0)), &tx) {
            st_set.status_label.set_text(&format!("[ERR] {err}"));
        }
    });
    row.append(&set_btn);

    let is_frozen = state.freezes.borrow().is_frozen(player.id, &path);
    let freeze_btn = gtk::ToggleButton::with_label("❄");
    freeze_btn.set_tooltip_text(Some("Freeze this field against drift"));
    freeze_btn.set_active(is_frozen);
    if is_frozen {
        freeze_btn.add_css_class("retro-freeze-on");
    }
    let st_frz = state.clone();
    let f_path = path;
    let f_pid = player.id;
    let f_spin = spin;
    let f_val = current_val;
    freeze_btn.connect_toggled(move |btn| {
        if btn.is_active() {
            btn.add_css_class("retro-freeze-on");
            if let Some(val) = f_val.as_ref().and_then(|v| v.with_numeric(f_spin.value().clamp(min, max))) {
                st_frz.freezes.borrow_mut().add(FreezeRule {
                    entity_id: f_pid,
                    field: f_path.clone(),
                    value: val,
                });
                let _ = st_frz.persist_freezes_safe();
                st_frz.notify_entity_updated(f_pid, &format!("[FREEZE] Locked {} on entity #{}", pretty_field(&f_path.0), f_pid.0));
            }
        } else {
            btn.remove_css_class("retro-freeze-on");
            st_frz.freezes.borrow_mut().remove(f_pid, &f_path);
            let _ = st_frz.persist_freezes_safe();
            st_frz.notify_entity_updated(f_pid, &format!("[UNFREEZE] Unlocked {} on entity #{}", pretty_field(&f_path.0), f_pid.0));
        }
    });
    row.append(&freeze_btn);
    row
}

fn quick_btn(
    label: &str,
    css: &str,
    state: &AppState,
    player: &Entity,
    action_name: &str,
    updates: Vec<(&'static str, FieldValue)>,
) -> gtk::Button {
    let btn = gtk::Button::with_label(label);
    if !css.is_empty() {
        btn.add_css_class(css);
    }
    let st = state.clone();
    let pid = player.id;
    let before_map: BTreeMap<FieldPath, FieldValue> = updates
        .iter()
        .filter_map(|(k, _)| {
            let fp = FieldPath::from(*k);
            player.fields.get(&fp).cloned().map(|v| (fp, v))
        })
        .collect();
    let after_map: BTreeMap<FieldPath, FieldValue> = updates
        .into_iter()
        .filter_map(|(k, v)| {
            let fp = FieldPath::from(k);
            if before_map.contains_key(&fp) {
                Some((fp, v))
            } else {
                None
            }
        })
        .collect();
    let label_str = format!("{action_name}: {}", player.name);
    btn.connect_clicked(move |_| {
        let mut tx = BTreeMap::new();
        tx.insert(pid, (before_map.clone(), after_map.clone()));
        if let Err(err) = st.commit_batch(label_str.clone(), &tx) {
            st.status_label.set_text(&format!("[ERR] {err}"));
        }
    });
    btn
}
