use crate::{
    views::saved_lists,
    widgets::{ca_pa_badge, chip, debounce, section_label, show_diff_dialog, stat_tile},
    AppState,
};
use adw::prelude::*;
use fmeditor_core::{
    bulk::{transaction_from_preview, BulkDiffEntry, BulkDiffPreview, DiffStatus},
    model::{EntityId, EntityKind, FieldPath, FieldValue},
    target_list::TargetList,
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

#[derive(Clone)]
struct NationSummary {
    name: String,
    player_count: usize,
    avg_ca: f64,
    top_ca: f64,
    max_pa: f64,
    wonderkids: usize,
    player_ids: Vec<EntityId>,
    wonderkid_ids: Vec<EntityId>,
}

fn aggregate_nations(state: &AppState) -> Vec<NationSummary> {
    let players = state.players();
    let mut grouped: BTreeMap<String, (String, Vec<(EntityId, f64, f64, f64)>)> = BTreeMap::new();
    for p in players.iter() {
        let Some(FieldValue::String(raw_nat)) = p.field("nationality") else { continue };
        let nat = raw_nat.trim();
        if nat.is_empty() {
            continue;
        }
        let ca = p.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
        let pa = p.field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0);
        let age = p.field("age").and_then(FieldValue::as_f64).unwrap_or(99.0);
        let key = nat.to_ascii_lowercase();
        grouped
            .entry(key)
            .or_insert_with(|| (nat.to_owned(), Vec::new()))
            .1
            .push((p.id, ca, pa, age));
    }

    let mut nations: Vec<NationSummary> = grouped
        .into_values()
        .map(|(name, mut rows)| {
            rows.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| b.2.total_cmp(&a.2)));
            let count = rows.len();
            let sum_ca: f64 = rows.iter().map(|r| r.1).sum();
            let top_ca = rows.first().map(|r| r.1).unwrap_or(0.0);
            let max_pa = rows.iter().map(|r| r.2).fold(0.0f64, f64::max);
            let wonderkid_ids: Vec<EntityId> = rows
                .iter()
                .filter(|r| r.3 <= 21.0 && r.2 >= 150.0)
                .map(|r| r.0)
                .collect();
            let player_ids: Vec<EntityId> = rows.into_iter().map(|r| r.0).collect();
            NationSummary {
                name,
                player_count: count,
                avg_ca: if count > 0 { sum_ca / count as f64 } else { 0.0 },
                top_ca,
                max_pa,
                wonderkids: wonderkid_ids.len(),
                player_ids,
                wonderkid_ids,
            }
        })
        .collect();

    nations.sort_by(|a, b| {
        b.top_ca
            .total_cmp(&a.top_ca)
            .then_with(|| b.avg_ca.total_cmp(&a.avg_ca))
            .then_with(|| b.player_count.cmp(&a.player_count))
            .then_with(|| a.name.cmp(&b.name))
    });
    nations
}

pub fn build(page: &gtk::Box, state: &AppState) {
    let top_bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let search = gtk::SearchEntry::new();
    search.set_hexpand(true);
    search.set_placeholder_text(Some("Search nations…"));
    let load_all_nations = gtk::CheckButton::with_label("Load All");
    load_all_nations.set_active(false);
    load_all_nations.set_tooltip_text(Some("Unchecked: top 20 nations (fast). Checked: show every nation."));
    let nation_count_lbl = gtk::Label::new(Some("0"));
    nation_count_lbl.add_css_class("chip");
    nation_count_lbl.add_css_class("chip-gold");
    top_bar.append(&search);
    top_bar.append(&load_all_nations);
    top_bar.append(&nation_count_lbl);
    page.append(&top_bar);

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
    list_scroll.set_size_request(360, -1);
    split_box.append(&list_scroll);
    split_box.append(&gtk::Separator::new(gtk::Orientation::Vertical));

    let detail_scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .build();
    let detail_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    detail_box.set_margin_start(6);
    detail_box.set_margin_end(6);
    let placeholder = gtk::Label::new(Some("Select a nation to inspect its pool and apply safe edits."));
    placeholder.add_css_class("retro-dim");
    placeholder.set_margin_top(40);
    detail_box.append(&placeholder);
    detail_scroll.set_child(Some(&detail_box));
    split_box.append(&detail_scroll);
    page.append(&split_box);

    let all_nations: Rc<RefCell<Vec<NationSummary>>> = Rc::new(RefCell::new(Vec::new()));
    let filtered_names: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let selected_name: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let dirty: Rc<std::cell::Cell<bool>> = Rc::new(std::cell::Cell::new(true));

    let render_detail: Rc<dyn Fn(&str)> = {
        let state = state.clone();
        let detail_box = detail_box.clone();
        let all_nations = Rc::clone(&all_nations);
        Rc::new(move |nation_name: &str| {
            while let Some(child) = detail_box.first_child() {
                detail_box.remove(&child);
            }
            let summary = all_nations
                .borrow()
                .iter()
                .find(|n| n.name.eq_ignore_ascii_case(nation_name))
                .cloned();
            let Some(summary) = summary else {
                let lbl = gtk::Label::new(Some("Nation not found in current database."));
                lbl.add_css_class("retro-dim");
                lbl.set_margin_top(30);
                detail_box.append(&lbl);
                return;
            };
            populate_nation_detail(&detail_box, &summary, &state);
        })
    };

    let render_list: Rc<dyn Fn()> = {
        let all_nations = Rc::clone(&all_nations);
        let filtered_names = Rc::clone(&filtered_names);
        let list = list.clone();
        let search = search.clone();
        let load_all = load_all_nations.clone();
        let count_lbl = nation_count_lbl.clone();
        Rc::new(move || {
            const MAX_TOP_NATIONS: usize = 20;
            let q = search.text().trim().to_ascii_lowercase();
            let show_all = load_all.is_active() || !q.is_empty();
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            let nations_ref = all_nations.borrow();
            let total_available = nations_ref.len();
            let mut names = Vec::new();
            let mut matched_total = 0usize;
            for n in nations_ref.iter() {
                if !q.is_empty() && !n.name.to_ascii_lowercase().contains(&q) {
                    continue;
                }
                matched_total += 1;
                if !show_all && names.len() >= MAX_TOP_NATIONS {
                    continue;
                }
                names.push(n.name.clone());
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                let left = gtk::Box::new(gtk::Orientation::Vertical, 1);
                left.set_hexpand(true);
                let title = gtk::Label::new(Some(&n.name));
                title.set_xalign(0.0);
                let meta = gtk::Label::new(Some(&format!(
                    "{} players • AVG CA {:.0} • TOP {:.0}/{:.0}",
                    n.player_count, n.avg_ca, n.top_ca, n.max_pa
                )));
                meta.add_css_class("retro-subtitle");
                meta.set_xalign(0.0);
                left.append(&title);
                left.append(&meta);
                row.append(&left);
                if n.wonderkids > 0 {
                    row.append(&chip(&format!("{} U21", n.wonderkids), "chip-ok"));
                }
                let list_row = gtk::ListBoxRow::new();
                list_row.set_child(Some(&row));
                list.append(&list_row);
            }
            if !show_all && matched_total > MAX_TOP_NATIONS {
                let note = gtk::Label::new(Some(&format!(
                    "Showing top {MAX_TOP_NATIONS} of {matched_total} nations — search or enable Load All."
                )));
                note.add_css_class("retro-dim");
                note.set_margin_top(6);
                note.set_margin_bottom(6);
                let note_row = gtk::ListBoxRow::new();
                note_row.set_selectable(false);
                note_row.set_activatable(false);
                note_row.set_child(Some(&note));
                list.append(&note_row);
                count_lbl.set_text(&format!("{MAX_TOP_NATIONS}/{total_available}"));
            } else {
                count_lbl.set_text(&format!("{}/{}", names.len(), total_available));
            }
            *filtered_names.borrow_mut() = names;
        })
    };

    let rebuild_all: Rc<dyn Fn()> = {
        let state = state.clone();
        let all_nations = Rc::clone(&all_nations);
        let render_list = Rc::clone(&render_list);
        let render_detail = Rc::clone(&render_detail);
        let selected_name = Rc::clone(&selected_name);
        Rc::new(move || {
            *all_nations.borrow_mut() = aggregate_nations(&state);
            render_list();
            if let Some(sel) = selected_name.borrow().clone() {
                render_detail(&sel);
            }
        })
    };

    // Lazy visibility rendering: never scan all 39k players while viewing other tabs!
    let rebuild_on_map = Rc::clone(&rebuild_all);
    let dirty_on_map = Rc::clone(&dirty);
    page.connect_map(move |_| {
        if dirty_on_map.replace(false) {
            rebuild_on_map();
        }
    });

    let rl_search = Rc::clone(&render_list);
    let debounced_search = debounce(std::time::Duration::from_millis(60), move || rl_search());
    search.connect_search_changed(move |_| debounced_search());

    let rl_all = Rc::clone(&render_list);
    let debounced_all = debounce(std::time::Duration::from_millis(25), move || rl_all());
    load_all_nations.connect_toggled(move |_| debounced_all());

    let fn_sel = Rc::clone(&filtered_names);
    let sn_sel = Rc::clone(&selected_name);
    let rd_sel = Rc::clone(&render_detail);
    list.connect_row_selected(move |_, row| {
        let Some(row) = row else { return };
        if let Some(name) = fn_sel.borrow().get(row.index() as usize).cloned() {
            *sn_sel.borrow_mut() = Some(name.clone());
            rd_sel(&name);
        }
    });

    let rebuild_ref = Rc::clone(&rebuild_all);
    let dirty_ref = Rc::clone(&dirty);
    let page_vis = page.clone();
    state.on_refresh_kinds(
        vec![crate::ChangeKind::Entities, crate::ChangeKind::BackendSwapped],
        move || {
            if page_vis.is_mapped() {
                dirty_ref.set(false);
                rebuild_ref();
            } else {
                dirty_ref.set(true);
            }
        },
    );
}

fn populate_nation_detail(container: &gtk::Box, nation: &NationSummary, state: &AppState) {
    let banner = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    banner.add_css_class("retro-banner");
    let title = gtk::Label::new(Some(&nation.name.to_uppercase()));
    title.add_css_class("retro-brand");
    title.set_xalign(0.0);
    title.set_hexpand(true);
    banner.append(&title);
    banner.append(&chip(&format!("{} PLAYERS", nation.player_count), "chip-gold"));
    banner.append(&chip(&format!("TOP CA {:.0}", nation.top_ca), "chip-ok"));
    container.append(&banner);

    let stats_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let (t1, _) = stat_tile("Players", &nation.player_count.to_string());
    let (t2, _) = stat_tile("Avg CA", &format!("{:.1}", nation.avg_ca));
    let (t3, _) = stat_tile("Top CA", &format!("{:.0}", nation.top_ca));
    let (t4, _) = stat_tile("Max PA", &format!("{:.0}", nation.max_pa));
    let (t5, _) = stat_tile("U21 PA 150+", &nation.wonderkids.to_string());
    stats_row.append(&t1);
    stats_row.append(&t2);
    stats_row.append(&t3);
    stats_row.append(&t4);
    stats_row.append(&t5);
    container.append(&stats_row);

    let status = gtk::Label::new(Some("Ready — live player pool boosts use verified offsets and atomic Undo."));
    status.add_css_class("retro-mono");
    status.set_xalign(0.0);
    status.set_wrap(true);

    let notebook = gtk::Notebook::new();

    // Tab 1: Overview & Safe Live Pool Actions
    let overview = gtk::Box::new(gtk::Orientation::Vertical, 10);
    overview.set_margin_top(12);
    overview.set_margin_bottom(12);
    overview.set_margin_start(12);
    overview.set_margin_end(12);

    overview.append(&section_label("Build a Nation — Safe Live Player Pool Actions (Diff Preview + Undo)"));
    let action_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let boost_10_btn = make_pool_boost_btn(
        "Top 25: +10 CA/PA",
        "retro-accent",
        state,
        nation,
        &nation.player_ids.iter().copied().take(25).collect::<Vec<_>>(),
        10,
        false,
        &status,
    );
    let boost_20_btn = make_pool_boost_btn(
        "Top 25: +20 CA/PA",
        "retro-gold",
        state,
        nation,
        &nation.player_ids.iter().copied().take(25).collect::<Vec<_>>(),
        20,
        false,
        &status,
    );
    let wk_pa_btn = make_pool_boost_btn(
        "U21 Wonderkids: PA 200",
        "retro-accent",
        state,
        nation,
        &nation.wonderkid_ids,
        0,
        true,
        &status,
    );
    if nation.wonderkid_ids.is_empty() {
        wk_pa_btn.set_sensitive(false);
    }
    action_row.append(&boost_10_btn);
    action_row.append(&boost_20_btn);
    action_row.append(&wk_pa_btn);
    overview.append(&action_row);

    overview.append(&section_label("Save National Pool to Target List (For GOAT / Maldini / MiddleClass Templates)"));
    let list_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let save_top30_btn = make_save_list_btn(
        "Save Top 30 → List",
        state,
        &format!("{} — Top 30", nation.name),
        nation.player_ids.iter().copied().take(30).collect(),
        &status,
    );
    let save_top100_btn = make_save_list_btn(
        "Save Top 100 → List",
        state,
        &format!("{} — Pool 100", nation.name),
        nation.player_ids.iter().copied().take(100).collect(),
        &status,
    );
    list_row.append(&save_top30_btn);
    list_row.append(&save_top100_btn);
    overview.append(&list_row);

    let tip = gtk::Label::new(Some(
        "Tip: Save a nation's top players to a Target List, then switch to Templates to apply any player preset in one click.",
    ));
    tip.add_css_class("retro-dim");
    tip.set_wrap(true);
    tip.set_xalign(0.0);
    overview.append(&tip);
    overview.append(&status);

    notebook.append_page(&overview, Some(&gtk::Label::new(Some("OVERVIEW & ACTIONS"))));

    // Tab 2: Raw Nation Struct Stats (honestly locked until FM26 Nation offsets are verified)
    let stats_tab = gtk::Box::new(gtk::Orientation::Vertical, 10);
    stats_tab.set_margin_top(12);
    stats_tab.set_margin_bottom(12);
    stats_tab.set_margin_start(12);
    stats_tab.set_margin_end(12);

    let lock_banner = gtk::Label::new(Some(
        "READ-ONLY / LOCKED: Verified FM26 game_plugin.dll offsets for raw Nation structs are not yet published. \
         Editing raw nation bytes without verified offsets would risk crashing FM26 or corrupting your save. \
         Use the Overview tab to boost real players from this nation safely.",
    ));
    lock_banner.add_css_class("retro-panel");
    lock_banner.set_wrap(true);
    lock_banner.set_xalign(0.0);
    stats_tab.append(&lock_banner);

    stats_tab.append(&section_label("Nation Database Fields (Awaiting Verified FM26 Offsets)"));
    for (label, range) in [
        ("Youth Rating", "1 – 200"),
        ("Nation Reputation", "0 – 10,000"),
        ("Game Importance", "1 – 20"),
        ("Economic Factor", "1 – 20"),
        ("FA Financial Power", "1 – 20"),
        ("FIFA Ranking Points", "0 – 2,500"),
    ] {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.add_css_class("attr-row");
        let lbl = gtk::Label::new(Some(label));
        lbl.set_xalign(0.0);
        lbl.set_hexpand(true);
        let rng = gtk::Label::new(Some(range));
        rng.add_css_class("retro-dim");
        let spin = gtk::SpinButton::with_range(0.0, 10_000.0, 1.0);
        spin.set_sensitive(false);
        row.append(&lbl);
        row.append(&rng);
        row.append(&chip("LOCKED", "chip-inj"));
        row.append(&spin);
        stats_tab.append(&row);
    }

    notebook.append_page(&stats_tab, Some(&gtk::Label::new(Some("NATION STATS"))));

    // Tab 3: National Pool Roster (default top 20 sorted by CA, with Load All toggle)
    let roster_outer = gtk::Box::new(gtk::Orientation::Vertical, 6);
    roster_outer.set_margin_top(8);
    roster_outer.set_margin_bottom(8);
    roster_outer.set_margin_start(8);
    roster_outer.set_margin_end(8);
    let roster_hdr = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let roster_info = gtk::Label::new(Some(""));
    roster_info.add_css_class("retro-dim");
    roster_info.set_xalign(0.0);
    roster_info.set_hexpand(true);
    let roster_load_all = gtk::CheckButton::with_label("Load All");
    roster_load_all.set_active(false);
    roster_hdr.append(&roster_info);
    roster_hdr.append(&roster_load_all);
    roster_outer.append(&roster_hdr);

    let roster_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
    roster_outer.append(&roster_box);

    let render_roster: Rc<dyn Fn(bool)> = {
        let state = state.clone();
        let ids = nation.player_ids.clone();
        let roster_box = roster_box.clone();
        let roster_info = roster_info.clone();
        Rc::new(move |show_all: bool| {
            const MAX_TOP_POOL: usize = 20;
            const MAX_ALL_POOL: usize = 200;
            while let Some(c) = roster_box.first_child() {
                roster_box.remove(&c);
            }
            let cap = if show_all { MAX_ALL_POOL } else { MAX_TOP_POOL };
            let players = state.players();
            let pmap = state.player_map();
            for pid in ids.iter().take(cap) {
                let Some(&idx) = pmap.get(pid) else { continue };
                let p = &players[idx];
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                row.add_css_class("attr-row");
                let left = gtk::Box::new(gtk::Orientation::Vertical, 1);
                left.set_hexpand(true);
                let nm = gtk::Label::new(Some(&p.name));
                nm.set_xalign(0.0);
                let age = p.field("age").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let club = match p.field("club_name") {
                    Some(FieldValue::String(s)) if !s.is_empty() => s.as_str(),
                    _ => "Free Agent",
                };
                let meta = gtk::Label::new(Some(&format!("AGE {age:.0} • {club}")));
                meta.add_css_class("retro-subtitle");
                meta.set_xalign(0.0);
                left.append(&nm);
                left.append(&meta);
                row.append(&left);
                let ca = p.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let pa = p.field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0);
                row.append(&ca_pa_badge(ca, pa));
                row.append(&saved_lists::add_to_list_button(p.id, &state));
                row.append(&saved_lists::quick_add_button(p.id, &state, true));
                roster_box.append(&row);
            }
            let shown = ids.len().min(cap);
            if ids.len() > cap {
                roster_info.set_text(&format!(
                    "Showing top {shown} of {} players sorted by CA{}",
                    ids.len(),
                    if show_all { " (capped at 200 for UI speed)." } else { " — check Load All for more." }
                ));
            } else {
                roster_info.set_text(&format!("Showing all {shown} player(s) sorted by CA."));
            }
        })
    };
    render_roster(false);
    let rr_toggle = Rc::clone(&render_roster);
    roster_load_all.connect_toggled(move |cb| rr_toggle(cb.is_active()));

    notebook.append_page(&roster_outer, Some(&gtk::Label::new(Some("NATIONAL POOL"))));
    container.append(&notebook);
}

#[allow(clippy::too_many_arguments)]
fn make_pool_boost_btn(
    label: &str,
    css: &str,
    state: &AppState,
    nation: &NationSummary,
    target_ids: &[EntityId],
    delta: i32,
    max_pa_only: bool,
    status: &gtk::Label,
) -> gtk::Button {
    let btn = gtk::Button::with_label(label);
    if !css.is_empty() {
        btn.add_css_class(css);
    }
    let st = state.clone();
    let ids = target_ids.to_vec();
    let nat_name = nation.name.clone();
    let status_lbl = status.clone();
    let action_title = label.to_owned();
    btn.connect_clicked(move |_| {
        let backend = st.backend();
        let mut preview = BulkDiffPreview::default();
        let ca_path = FieldPath::from_static("attributes.ca");
        let pa_path = FieldPath::from_static("attributes.pa");
        for &id in &ids {
            let Ok(ent) = backend.get_entity(id) else { continue };
            if max_pa_only {
                if let Some(old_pa) = ent.field("attributes.pa") {
                    if let Some(cur) = old_pa.as_f64() {
                        if let Some(new_pa) = old_pa.with_numeric(200.0) {
                            let status = if (cur - 200.0).abs() < f64::EPSILON {
                                DiffStatus::Unchanged
                            } else {
                                DiffStatus::Changed
                            };
                            preview.entries.push(BulkDiffEntry {
                                entity_id: id,
                                entity_name: ent.name.clone(),
                                field: pa_path.clone(),
                                old: Some(old_pa.clone()),
                                new: Some(new_pa),
                                status,
                                warning: None,
                            });
                        }
                    }
                }
            } else {
                for path in [&pa_path, &ca_path] {
                    if let Some(old_v) = ent.field(path.as_str()) {
                        if let Some(cur) = old_v.as_f64() {
                            let raw_target = cur + f64::from(delta);
                            let target = raw_target.clamp(1.0, 200.0);
                            if let Some(new_v) = old_v.with_numeric(target) {
                                let status = if new_v == *old_v {
                                    DiffStatus::Unchanged
                                } else if (target - raw_target).abs() > f64::EPSILON {
                                    DiffStatus::Clamped
                                } else {
                                    DiffStatus::Changed
                                };
                                preview.entries.push(BulkDiffEntry {
                                    entity_id: id,
                                    entity_name: ent.name.clone(),
                                    field: path.clone(),
                                    old: Some(old_v.clone()),
                                    new: Some(new_v),
                                    status,
                                    warning: None,
                                });
                            }
                        }
                    }
                }
            }
        }
        let tx = transaction_from_preview(&preview);
        let st_ok = st.clone();
        let lbl_ok = status_lbl.clone();
        let batch_label = format!("Nation {nat_name}: {action_title}");
        let batch_label_cb = batch_label.clone();
        let parent = st.window.borrow().clone();
        show_diff_dialog(
            parent.as_ref(),
            &batch_label,
            &preview,
            Rc::new(move || match st_ok.commit_batch(batch_label_cb.clone(), &tx) {
                Ok(n) => lbl_ok.set_text(&format!("[OK] Applied {n} change(s) — {batch_label_cb}")),
                Err(err) => lbl_ok.set_text(&err),
            }),
        );
    });
    btn
}

fn make_save_list_btn(
    label: &str,
    state: &AppState,
    base_name: &str,
    player_ids: Vec<EntityId>,
    status: &gtk::Label,
) -> gtk::Button {
    let btn = gtk::Button::with_label(label);
    btn.add_css_class("retro-accent");
    let st = state.clone();
    let base = base_name.to_owned();
    let status_lbl = status.clone();
    btn.connect_clicked(move |_| {
        let mut store = st.target_lists.borrow().clone();
        let mut name = base.clone();
        let mut suffix = 2usize;
        while store.get(&name).is_some() {
            name = format!("{base} ({suffix})");
            suffix += 1;
        }
        let mut list = TargetList::with_kind(name.clone(), EntityKind::Player);
        let players = st.players();
        let pmap = st.player_map();
        let mut added = 0usize;
        for pid in &player_ids {
            if let Some(&idx) = pmap.get(pid) {
                if list.try_add_entity(&players[idx]).unwrap_or(false) {
                    added += 1;
                }
            }
        }
        store.lists.push(list);
        store.set_last_used(name.clone());
        let msg = format!("Saved {added} player(s) to list '{name}'. Open Templates to apply presets.");
        match st.commit_target_lists(store, &msg) {
            Ok(()) => status_lbl.set_text(&msg),
            Err(err) => status_lbl.set_text(&format!("Could not save list: {err}")),
        }
    });
    btn
}
