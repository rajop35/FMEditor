use crate::{
    views::saved_lists,
    widgets::{apply_kit_swatch_color, attr_badge, chip, debounce, section_label},
    AppState,
};
use adw::prelude::*;
use fmeditor_core::{
    leagues::is_first_division_club,
    model::{Entity, EntityId, EntityKind, FieldPath, FieldValue},
    search::SearchIndex,
};
use std::{cell::RefCell, collections::{BTreeMap, HashMap}, rc::Rc};

pub fn build(page: &gtk::Box, state: &AppState) {
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search clubs…"));
    page.append(&search);

    // Fixed-split layout (no accidental slider drags/overlapping)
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
    let placeholder = gtk::Label::new(Some("Select a club to edit details."));
    placeholder.add_css_class("retro-dim");
    placeholder.set_margin_top(40);
    detail_box.append(&placeholder);
    detail_scroll.set_child(Some(&detail_box));
    split_box.append(&detail_scroll);
    page.append(&split_box);

    let init_clubs = state.backend().list_entities(EntityKind::Club).unwrap_or_default();
    let init_idx = SearchIndex::build(&init_clubs);
    let init_map: HashMap<EntityId, usize> = init_clubs.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
    let clubs = Rc::new(RefCell::new(init_clubs));
    let search_index = Rc::new(RefCell::new(init_idx));
    let id_to_idx = Rc::new(RefCell::new(init_map));
    let filtered_ids = Rc::new(RefCell::new(Vec::<EntityId>::new()));
    let selected_id = Rc::new(RefCell::new(None::<EntityId>));

    let render_list: Rc<dyn Fn()> = {
        let clubs = Rc::clone(&clubs);
        let search_index = Rc::clone(&search_index);
        let id_to_idx = Rc::clone(&id_to_idx);
        let filtered_ids = Rc::clone(&filtered_ids);
        let list = list.clone();
        let search = search.clone();
        let state = state.clone();
        Rc::new(move || {
            let q = search.text().trim().to_owned();
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            let clubs_ref = clubs.borrow();
            let map_ref = id_to_idx.borrow();
            let ordered = search_index.borrow().search(&q, 500);
            let mut ids = Vec::with_capacity(250);
            for cid in ordered {
                let Some(&idx) = map_ref.get(&cid) else { continue };
                let club = &clubs_ref[idx];
                if !is_first_division_club(&club.name) {
                    continue;
                }
                if ids.len() >= 250 {
                    break;
                }
                ids.push(club.id);
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                let left = gtk::Box::new(gtk::Orientation::Vertical, 1);
                left.set_hexpand(true);
                let name = gtk::Label::new(Some(&club.name));
                name.set_xalign(0.0);
                let bal = club.field("finances.balance").map(FieldValue::format_short).unwrap_or_else(|| "—".into());
                let rep = club.field("reputation").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let meta = gtk::Label::new(Some(&format!("ID #{} • REP {rep:.0} • BAL {bal}", club.id.0)));
                meta.add_css_class("retro-subtitle");
                meta.set_xalign(0.0);
                left.append(&name);
                left.append(&meta);
                row.append(&left);
                if club.field("finances.sugar_daddy") == Some(&FieldValue::Bool(true)) {
                    row.append(&chip("SUGAR", "chip-gold"));
                }
                row.append(&saved_lists::add_to_list_button(club.id, &state));
                row.append(&saved_lists::quick_add_button(club.id, &state, true));
                let list_row = gtk::ListBoxRow::new();
                list_row.set_child(Some(&row));
                list.append(&list_row);
            }
            *filtered_ids.borrow_mut() = ids;
        })
    };

    let render_detail: Rc<dyn Fn(EntityId)> = {
        let state = state.clone();
        let detail_box = detail_box.clone();
        Rc::new(move |id: EntityId| {
            while let Some(child) = detail_box.first_child() {
                detail_box.remove(&child);
            }
            let Ok(club) = state.backend().get_entity(id) else { return };
            populate_club_detail(&detail_box, &club, &state);
        })
    };

    render_list();

    let rl_search = Rc::clone(&render_list);
    let debounced_search = debounce(std::time::Duration::from_millis(60), move || rl_search());
    search.connect_search_changed(move |_| debounced_search());

    let filt_sel = Rc::clone(&filtered_ids);
    let sel_id = Rc::clone(&selected_id);
    let rd_sel = Rc::clone(&render_detail);
    list.connect_row_selected(move |_, row| {
        let Some(row) = row else { return };
        if let Some(id) = filt_sel.borrow().get(row.index() as usize).copied() {
            *sel_id.borrow_mut() = Some(id);
            rd_sel(id);
        }
    });

    let st_ref = state.clone();
    let clubs_ref = Rc::clone(&clubs);
    let idx_ref = Rc::clone(&search_index);
    let map_ref = Rc::clone(&id_to_idx);
    let rl_ref = Rc::clone(&render_list);
    let rd_ref = Rc::clone(&render_detail);
    let sel_ref = Rc::clone(&selected_id);
    state.on_refresh_kinds(
        vec![crate::ChangeKind::Entities, crate::ChangeKind::BackendSwapped],
        move || {
        if let Ok(fresh) = st_ref.backend().list_entities(EntityKind::Club) {
            *idx_ref.borrow_mut() = SearchIndex::build(&fresh);
            *map_ref.borrow_mut() = fresh.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
            *clubs_ref.borrow_mut() = fresh;
            rl_ref();
            if let Some(id) = *sel_ref.borrow() {
                rd_ref(id);
            }
        }
        },
    );

    let st_entity = state.clone();
    let clubs_entity = Rc::clone(&clubs);
    let map_entity = Rc::clone(&id_to_idx);
    let idx_entity = Rc::clone(&search_index);
    let rl_entity = Rc::clone(&render_list);
    let rd_entity = Rc::clone(&render_detail);
    let sel_entity = Rc::clone(&selected_id);
    state.on_entity_updated(move |id| {
        let Some(index) = map_entity.borrow().get(&id).copied() else { return };
        let Ok(updated) = st_entity.backend().get_entity(id) else { return };
        let mut entities = clubs_entity.borrow_mut();
        let name_changed = entities[index].name != updated.name;
        entities[index] = updated;
        drop(entities);
        if name_changed {
            *idx_entity.borrow_mut() = SearchIndex::build(&clubs_entity.borrow());
        }
        rl_entity();
        if *sel_entity.borrow() == Some(id) {
            rd_entity(id);
        }
    });
}

fn populate_club_detail(container: &gtk::Box, club: &Entity, state: &AppState) {
    let banner = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    banner.add_css_class("retro-banner");
    let title = gtk::Label::new(Some(&format!("{}  (ID #{})", club.name.to_uppercase(), club.id.0)));
    title.add_css_class("retro-brand");
    title.set_xalign(0.0);
    title.set_hexpand(true);
    banner.append(&title);
    let rep = club.field("reputation").and_then(FieldValue::as_f64).unwrap_or(0.0);
    banner.append(&chip(&format!("REP {rep:.0}"), "chip-gold"));
    if club.field("finances.sugar_daddy") == Some(&FieldValue::Bool(true)) {
        banner.append(&chip("SUGAR DADDY", "chip-ok"));
    }
    banner.append(&saved_lists::add_to_list_button(club.id, state));
    banner.append(&saved_lists::quick_add_button(club.id, state, false));
    container.append(&banner);

    let notebook = gtk::Notebook::new();

    // Tab 1: Overview & Finances
    let fin_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    fin_box.set_margin_top(12);
    fin_box.set_margin_bottom(12);
    fin_box.set_margin_start(12);
    fin_box.set_margin_end(12);

    fin_box.append(&section_label("One-Click Rich Club Boosts (Atomic Undo • Safe i32 Ceiling)"));
    let boost_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let max_bal_btn = club_finance_btn(
        "Max Balance",
        "retro-gold",
        state,
        club,
        "Max bank balance (2B)",
        vec![("finances.balance", 2_000_000_000)],
        false,
    );
    let add_100m_btn = club_finance_btn(
        "+100M",
        "",
        state,
        club,
        "Add +100M balance",
        vec![("finances.balance", 100_000_000)],
        true,
    );
    let max_all_btn = club_finance_btn(
        "Max All Finances",
        "retro-accent",
        state,
        club,
        "Max all club finances",
        vec![
            ("finances.balance", 2_000_000_000),
            ("finances.transfer_budget", 1_500_000_000),
            ("finances.transfer_remaining", 1_500_000_000),
            ("finances.wage_budget", 50_000_000),
        ],
        false,
    );
    boost_row.append(&max_bal_btn);
    boost_row.append(&add_100m_btn);
    boost_row.append(&max_all_btn);
    fin_box.append(&boost_row);

    let ceiling_note = gtk::Label::new(Some(
        "Safe ceiling: 2.0B balance (leaves 147M headroom under FM26's 32-bit signed max 2,147,483,647 so matchday income won't overflow negative).",
    ));
    ceiling_note.add_css_class("retro-dim");
    ceiling_note.set_wrap(true);
    ceiling_note.set_xalign(0.0);
    fin_box.append(&ceiling_note);

    fin_box.append(&section_label("Reputation & Finances"));
    for (label, path, min, max, step) in [
        ("Reputation (1–10000)", "reputation", 1.0, 10_000.0, 100.0),
        ("Bank Balance", "finances.balance", -1_000_000_000.0, 2_000_000_000.0, 1_000_000.0),
        ("Transfer Budget", "finances.transfer_budget", 0.0, 1_500_000_000.0, 1_000_000.0),
        ("Transfer Remaining", "finances.transfer_remaining", 0.0, 1_500_000_000.0, 1_000_000.0),
        ("Wage Budget", "finances.wage_budget", 0.0, 50_000_000.0, 50_000.0),
        ("FFP Limit", "finances.ffp_limit", 0.0, 2_000_000_000.0, 1_000_000.0),
        ("FFP Spend", "finances.ffp_spend", 0.0, 2_000_000_000.0, 1_000_000.0),
    ] {
        fin_box.append(&numeric_row(club, label, path, min, max, step, state));
    }
    let sd_path = FieldPath::from("finances.sugar_daddy");
    let sd_val = club.fields.get(&sd_path) == Some(&FieldValue::Bool(true));
    let sd_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    sd_row.add_css_class("attr-row");
    let sd_lbl = gtk::Label::new(Some("Sugar Daddy Mode"));
    sd_lbl.set_xalign(0.0);
    sd_lbl.set_hexpand(true);
    let sd_toggle = gtk::CheckButton::with_label(if sd_val { "ENABLED" } else { "DISABLED" });
    sd_toggle.set_active(sd_val);
    let st_sd = state.clone();
    let cid = club.id;
    let old_sd = club.fields.get(&sd_path).cloned().unwrap_or(FieldValue::Bool(false));
    sd_toggle.connect_toggled(move |btn| {
        let new_sd = FieldValue::Bool(btn.is_active());
        if new_sd == old_sd {
            return;
        }
        let mut tx = BTreeMap::new();
        tx.insert(cid, ([(sd_path.clone(), old_sd.clone())].into(), [(sd_path.clone(), new_sd)].into()));
        let _ = st_sd.commit_batch("Toggle Sugar Daddy", &tx);
    });
    sd_row.append(&sd_lbl);
    sd_row.append(&sd_toggle);
    fin_box.append(&sd_row);
    notebook.append_page(&fin_box, Some(&gtk::Label::new(Some("FINANCES & REP"))));

    // Tab 2: Facilities & Stadium
    let fac_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    fac_box.set_margin_top(12);
    fac_box.set_margin_bottom(12);
    fac_box.set_margin_start(12);
    fac_box.set_margin_end(12);
    fac_box.append(&section_label("Facilities (1–20)"));
    for (label, path) in [
        ("Training Facilities", "facilities.training"),
        ("Youth Facilities", "facilities.youth"),
        ("Medical Facilities", "facilities.medical"),
        ("Youth Recruitment", "facilities.recruitment"),
    ] {
        fac_box.append(&facility_row(club, label, path, state));
    }
    fac_box.append(&section_label("Stadium"));
    if let Some(FieldValue::String(sname)) = club.field("stadium.name") {
        let sn = gtk::Label::new(Some(&format!("Home Ground: {sname}")));
        sn.add_css_class("retro-mono");
        sn.set_xalign(0.0);
        fac_box.append(&sn);
    }
    fac_box.append(&numeric_row(club, "Stadium Capacity (seats)", "stadium.capacity", 0.0, 250_000.0, 1_000.0, state));
    fac_box.append(&numeric_row(club, "Seated Capacity", "stadium.seated", 0.0, 250_000.0, 1_000.0, state));
    fac_box.append(&numeric_row(club, "Expansion Capacity", "stadium.expansion", 0.0, 250_000.0, 1_000.0, state));
    notebook.append_page(&fac_box, Some(&gtk::Label::new(Some("FACILITIES & STADIUM"))));

    // Tab 3: Kit Colors
    let kit_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    kit_box.set_margin_top(12);
    kit_box.set_margin_bottom(12);
    kit_box.set_margin_start(12);
    kit_box.set_margin_end(12);
    kit_box.append(&section_label("Kit Colours (Home / Away / Third)"));
    for (label, path) in [
        ("HOME KIT", "kits.home"),
        ("AWAY KIT", "kits.away"),
        ("THIRD KIT", "kits.third"),
    ] {
        kit_box.append(&kit_row(club, label, path, state));
    }
    notebook.append_page(&kit_box, Some(&gtk::Label::new(Some("KIT COLOURS"))));

    // Tab 4: Squad Quick Actions
    let sq_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    sq_box.set_margin_top(12);
    sq_box.set_margin_bottom(12);
    sq_box.set_margin_start(12);
    sq_box.set_margin_end(12);
    sq_box.append(&section_label("Club-Wide Squad Quick Fixes (Atomic Undo Batch)"));
    let squad_count = state
        .backend()
        .list_entities(EntityKind::Player)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.field("club_id").and_then(FieldValue::as_f64) == Some(f64::from(club.id.0)))
        .count();
    let cnt = gtk::Label::new(Some(&format!("{squad_count} player(s) currently assigned to {}.", club.name)));
    cnt.add_css_class("retro-mono");
    cnt.set_xalign(0.0);
    sq_box.append(&cnt);

    let heal_all = squad_action_btn("Heal Squad", "retro-accent", state, club.id, "Heal squad", |p, before, after| {
        if p.field("status.injured") == Some(&FieldValue::Bool(true)) {
            set_pair(p, "status.injured", FieldValue::Bool(false), before, after);
            set_pair(p, "injury.days_remaining", FieldValue::U8(0), before, after);
        }
    });
    let clear_bans = squad_action_btn("Clear Bans", "retro-gold", state, club.id, "Clear squad bans", |p, before, after| {
        if p.field("status.banned") == Some(&FieldValue::Bool(true)) {
            set_pair(p, "status.banned", FieldValue::Bool(false), before, after);
            set_pair(p, "ban.matches_remaining", FieldValue::U8(0), before, after);
        }
    });
    let max_morale = squad_action_btn("Max Squad Condition", "retro-accent", state, club.id, "Max squad condition", |p, before, after| {
        set_pair(p, "condition.morale", FieldValue::U8(100), before, after);
        set_pair(p, "condition.fitness", FieldValue::U8(100), before, after);
        set_pair(p, "condition.sharpness", FieldValue::U8(100), before, after);
        set_pair(p, "status.unhappy", FieldValue::Bool(false), before, after);
    });
    let extend_exp = squad_action_btn("[+1 YR TO EXPIRING CONTRACTS (≤1 YR)]", "", state, club.id, "Extend expiring contracts", |p, before, after| {
        if let Some(y) = p.field("contract.years_remaining").and_then(FieldValue::as_f64) {
            if y <= 1.0 {
                set_pair(p, "contract.years_remaining", FieldValue::U8((y as u8).saturating_add(1)), before, after);
            }
        }
    });
    sq_box.append(&heal_all);
    sq_box.append(&clear_bans);
    sq_box.append(&max_morale);
    sq_box.append(&extend_exp);
    notebook.append_page(&sq_box, Some(&gtk::Label::new(Some("SQUAD ACTIONS"))));

    container.append(&notebook);
}

fn numeric_row(club: &Entity, label_text: &str, path_str: &str, min: f64, max: f64, step: f64, state: &AppState) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.add_css_class("attr-row");
    let label = gtk::Label::new(Some(label_text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    let path = FieldPath::from(path_str);
    let old = club.fields.get(&path).cloned();
    let val = old.as_ref().and_then(FieldValue::as_f64).unwrap_or(0.0);
    let spin = gtk::SpinButton::with_range(min, max, step);
    spin.set_value(val);
    spin.set_width_chars(14);
    let btn = gtk::Button::with_label("APPLY");
    btn.add_css_class("retro-accent");
    let st = state.clone();
    let cid = club.id;
    let p_lbl = label_text.to_owned();
    let spin_cb = spin.clone();
    btn.connect_clicked(move |_| {
        let Some(old_v) = old.clone() else { return };
        let Some(new_v) = old_v.with_numeric(spin_cb.value()) else { return };
        let mut tx = BTreeMap::new();
        tx.insert(cid, ([(path.clone(), old_v)].into(), [(path.clone(), new_v)].into()));
        let _ = st.commit_batch(format!("Club {p_lbl}"), &tx);
    });
    row.append(&label);
    row.append(&spin);
    row.append(&btn);
    row
}

fn facility_row(club: &Entity, label_text: &str, path_str: &str, state: &AppState) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.add_css_class("attr-row");
    let label = gtk::Label::new(Some(label_text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    let path = FieldPath::from(path_str);
    let old = club.fields.get(&path).cloned();
    let val = old.as_ref().and_then(FieldValue::as_f64).unwrap_or(1.0);
    row.append(&label);
    row.append(&attr_badge(val));
    let spin = gtk::SpinButton::with_range(1.0, 20.0, 1.0);
    spin.set_value(val);
    let btn = gtk::Button::with_label("SET");
    let st = state.clone();
    let cid = club.id;
    let p_lbl = label_text.to_owned();
    let spin_cb = spin.clone();
    btn.connect_clicked(move |_| {
        let Some(old_v) = old.clone() else { return };
        let Some(new_v) = old_v.with_numeric(spin_cb.value().clamp(1.0, 20.0)) else { return };
        let mut tx = BTreeMap::new();
        tx.insert(cid, ([(path.clone(), old_v)].into(), [(path.clone(), new_v)].into()));
        let _ = st.commit_batch(format!("Club {p_lbl}"), &tx);
    });
    row.append(&spin);
    row.append(&btn);
    row
}

fn kit_row(club: &Entity, label_text: &str, path_str: &str, state: &AppState) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row.add_css_class("retro-panel");
    let path = FieldPath::from(path_str);
    let (r0, g0, b0) = match club.fields.get(&path) {
        Some(FieldValue::Rgb { r, g, b }) => (*r, *g, *b),
        _ => (180, 180, 180),
    };
    let swatch = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    swatch.add_css_class("kit-swatch");
    apply_kit_swatch_color(&swatch, r0, g0, b0);

    let title = gtk::Label::new(Some(label_text));
    title.add_css_class("retro-section");
    title.set_width_chars(11);
    title.set_xalign(0.0);

    let r_sp = gtk::SpinButton::with_range(0.0, 255.0, 1.0);
    let g_sp = gtk::SpinButton::with_range(0.0, 255.0, 1.0);
    let b_sp = gtk::SpinButton::with_range(0.0, 255.0, 1.0);
    r_sp.set_value(f64::from(r0));
    g_sp.set_value(f64::from(g0));
    b_sp.set_value(f64::from(b0));
    let btn = gtk::Button::with_label("Save Color");
    btn.add_css_class("retro-gold");

    let st = state.clone();
    let cid = club.id;
    let old_rgb = FieldValue::Rgb { r: r0, g: g0, b: b0 };
    let k_lbl = label_text.to_owned();
    let r_cb = r_sp.clone();
    let g_cb = g_sp.clone();
    let b_cb = b_sp.clone();
    btn.connect_clicked(move |_| {
        let new_rgb = FieldValue::Rgb {
            r: r_cb.value() as u8,
            g: g_cb.value() as u8,
            b: b_cb.value() as u8,
        };
        let mut tx = BTreeMap::new();
        tx.insert(cid, ([(path.clone(), old_rgb.clone())].into(), [(path.clone(), new_rgb)].into()));
        let _ = st.commit_batch(format!("Kit {k_lbl}"), &tx);
    });

    row.append(&swatch);
    row.append(&title);
    row.append(&gtk::Label::new(Some("R")));
    row.append(&r_sp);
    row.append(&gtk::Label::new(Some("G")));
    row.append(&g_sp);
    row.append(&gtk::Label::new(Some("B")));
    row.append(&b_sp);
    row.append(&btn);
    row
}

fn club_finance_btn(
    label: &str,
    css: &str,
    state: &AppState,
    club: &Entity,
    action_name: &str,
    targets: Vec<(&'static str, i64)>,
    relative: bool,
) -> gtk::Button {
    let btn = gtk::Button::with_label(label);
    if !css.is_empty() {
        btn.add_css_class(css);
    }
    let st = state.clone();
    let cid = club.id;
    let act = action_name.to_owned();
    let cname = club.name.clone();
    btn.connect_clicked(move |_| {
        let Ok(fresh) = st.backend().get_entity(cid) else { return };
        let mut before = BTreeMap::new();
        let mut after = BTreeMap::new();
        for (key, amount) in &targets {
            let path = FieldPath::from(*key);
            let Some(old) = fresh.fields.get(&path) else { continue };
            let Some(cur) = old.as_f64() else { continue };
            let next_num = if relative {
                (cur + *amount as f64).clamp(-1_000_000_000.0, 2_000_000_000.0)
            } else {
                *amount as f64
            };
            let Some(new_val) = old.with_numeric(next_num) else { continue };
            if &new_val != old {
                before.insert(path.clone(), old.clone());
                after.insert(path, new_val);
            }
        }
        if after.is_empty() {
            st.status_label.set_text(&format!("{cname}: finance fields already at target or unavailable."));
            return;
        }
        let mut tx = BTreeMap::new();
        tx.insert(cid, (before, after));
        if let Err(err) = st.commit_batch(format!("{act}: {cname}"), &tx) {
            st.status_label.set_text(&format!("Error: {err}"));
        }
    });
    btn
}

fn set_pair(
    entity: &Entity,
    key: &str,
    new_val: FieldValue,
    before: &mut BTreeMap<FieldPath, FieldValue>,
    after: &mut BTreeMap<FieldPath, FieldValue>,
) {
    let path = FieldPath::from(key);
    if let Some(old) = entity.fields.get(&path) {
        if old != &new_val {
            before.insert(path.clone(), old.clone());
            after.insert(path, new_val);
        }
    }
}

fn squad_action_btn(
    label: &str,
    css: &str,
    state: &AppState,
    club_id: EntityId,
    action_name: &str,
    op: impl Fn(&Entity, &mut BTreeMap<FieldPath, FieldValue>, &mut BTreeMap<FieldPath, FieldValue>) + 'static,
) -> gtk::Button {
    let btn = gtk::Button::with_label(label);
    if !css.is_empty() {
        btn.add_css_class(css);
    }
    let st = state.clone();
    let act = action_name.to_owned();
    btn.connect_clicked(move |_| {
        let Ok(players) = st.backend().list_entities(EntityKind::Player) else { return };
        let mut tx = BTreeMap::new();
        for p in players {
            if p.field("club_id").and_then(FieldValue::as_f64) != Some(f64::from(club_id.0)) {
                continue;
            }
            let mut before = BTreeMap::new();
            let mut after = BTreeMap::new();
            op(&p, &mut before, &mut after);
            if !after.is_empty() {
                tx.insert(p.id, (before, after));
            }
        }
        if tx.is_empty() {
            st.status_label.set_text(&format!("{act}: no squad players needed changes."));
        } else if let Err(err) = st.commit_batch(format!("{act} (club #{})", club_id.0), &tx) {
            st.status_label.set_text(&format!("Error: {err}"));
        }
    });
    btn
}
