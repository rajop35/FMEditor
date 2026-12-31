use crate::{
    views::attribute_toolbar,
    views::saved_lists,
    widgets::{attr_badge, chip, debounce, pretty_field, section_label},
    AppState,
};
use adw::prelude::*;
use fmeditor_core::{
    backend::BackendMode,
    model::{Entity, EntityId, FieldPath, FieldValue},
    search::fold_ascii,
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

const STAFF_ATTRS: &[&str] = &[
    // Coaching
    "attributes.coaching", // FM26 Attacking coaching (0x032)
    "attributes.defending_coaching",
    "attributes.fitness_coaching",
    "attributes.goalkeeping_coaching",
    "attributes.possession_coaching",
    "attributes.technical_coaching",
    "attributes.tactical",
    "attributes.set_pieces_coaching",
    "attributes.working_with_youngsters",
    // Mental
    "attributes.determination",
    "attributes.man_management",
    "attributes.motivating",
    "attributes.discipline",
    // Knowledge
    "attributes.judging_ability",
    "attributes.judging_potential",
    "attributes.judging_staff",
    "attributes.tactical_knowledge",
    "attributes.data_analysis",
    "attributes.negotiating",
    // Medical
    "attributes.physiotherapy",
    "attributes.sports_science",
    // Personality / Hidden
    "attributes.adaptability",
    "attributes.hidden.ambition",
    "attributes.hidden.loyalty",
    "attributes.hidden.pressure",
    "attributes.hidden.professionalism",
    "attributes.hidden.sportsmanship",
    "attributes.hidden.temperament",
    "attributes.hidden.controversy",
];

pub fn build(page: &gtk::Box, state: &AppState) {
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let search = gtk::SearchEntry::new();
    search.set_hexpand(true);
    search.set_placeholder_text(Some("Search staff…"));
    let club_search = gtk::SearchEntry::new();
    club_search.set_placeholder_text(Some("Filter club…"));
    club_search.set_width_chars(18);
    let role_combo = gtk::ComboBoxText::new();
    for (id, label) in [
        ("all", "All Roles"),
        ("Manager", "Manager"),
        ("Asst Manager", "Asst Manager"),
        ("Coach", "Coach"),
        ("GK Coach", "GK Coach"),
        ("Fitness Coach", "Fitness Coach"),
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
    let count_lbl = gtk::Label::new(Some("0"));
    count_lbl.add_css_class("chip");
    count_lbl.add_css_class("chip-gold");
    controls.append(&search);
    controls.append(&club_search);
    controls.append(&role_combo);
    controls.append(&count_lbl);
    page.append(&controls);

    let paned = gtk::Paned::new(gtk::Orientation::Horizontal);
    paned.set_vexpand(true);
    paned.set_position(330);

    let list = gtk::ListBox::new();
    list.add_css_class("retro-list");
    list.set_selection_mode(gtk::SelectionMode::Single);
    let list_scroll = gtk::ScrolledWindow::builder()
        .min_content_width(280)
        .vexpand(true)
        .child(&list)
        .build();
    paned.set_start_child(Some(&list_scroll));

    let detail_scroll = gtk::ScrolledWindow::builder().vexpand(true).build();
    let detail_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    detail_box.set_margin_start(14);
    let placeholder = gtk::Label::new(Some("Select a staff member to edit."));
    placeholder.add_css_class("retro-dim");
    placeholder.set_margin_top(40);
    detail_box.append(&placeholder);
    detail_scroll.set_child(Some(&detail_box));
    paned.set_end_child(Some(&detail_scroll));
    page.append(&paned);

    // Mass staff transfer bar (preserving roles)
    let transfer_panel = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    transfer_panel.add_css_class("retro-panel");
    transfer_panel.append(&section_label("Mass Transfer (Preserve Roles):"));
    let source_combo = gtk::ComboBoxText::new();
    let target_combo = gtk::ComboBoxText::new();
    let arrow = gtk::Label::new(Some("→"));
    arrow.add_css_class("retro-section");
    let transfer_btn = gtk::Button::with_label("Transfer Staff");
    transfer_btn.add_css_class("retro-gold");
    transfer_panel.append(&source_combo);
    transfer_panel.append(&arrow);
    transfer_panel.append(&target_combo);
    transfer_panel.append(&transfer_btn);
    page.append(&transfer_panel);

    let rebuild_transfer_clubs: Rc<dyn Fn()> = {
        let state = state.clone();
        let source_combo = source_combo.clone();
        let target_combo = target_combo.clone();
        let transfer_panel = transfer_panel.clone();
        Rc::new(move || {
            let live_mode = state.backend().mode() != BackendMode::Demo;
            transfer_panel.set_visible(!live_mode);
            if live_mode {
                return;
            }
            let clubs = state.clubs();
            source_combo.remove_all();
            target_combo.remove_all();
            source_combo.append(Some("all"), "All Staff");
            for club in clubs.iter().take(150) {
                let id_str = club.id.0.to_string();
                let label = format!("{} (#{})", club.name, club.id.0);
                source_combo.append(Some(&id_str), &label);
                target_combo.append(Some(&id_str), &label);
            }
            source_combo.set_active_id(Some("all"));
            if let Some(first) = clubs.first() {
                target_combo.set_active_id(Some(&first.id.0.to_string()));
            }
        })
    };
    rebuild_transfer_clubs();

    let st_tx = state.clone();
    transfer_btn.connect_clicked(move |_| {
        let Some(target_str) = target_combo.active_id() else { return };
        let Ok(target_id) = target_str.parse::<i32>() else { return };
        let src_filter = source_combo.active_id().and_then(|s| s.parse::<i32>().ok());
        let staff = st_tx.staff();
        let path = FieldPath::from("club_id");
        let mut tx = BTreeMap::new();
        for entity in staff.iter() {
            let Some(old) = entity.fields.get(&path).cloned() else { continue };
            let cur_club = old.as_f64().unwrap_or(-1.0) as i32;
            if let Some(only) = src_filter {
                if cur_club != only {
                    continue;
                }
            }
            if cur_club == target_id {
                continue;
            }
            tx.insert(entity.id, ([(path.clone(), old)].into(), [(path.clone(), FieldValue::I32(target_id))].into()));
        }
        if tx.is_empty() {
            st_tx.status_label.set_text("No staff needed transfer.");
        } else if let Err(err) = st_tx.commit_batch(format!("Mass staff transfer → club #{target_id}"), &tx) {
            st_tx.status_label.set_text(&format!("Error: {err}"));
        }
    });

    let filtered_ids = Rc::new(RefCell::new(Vec::<EntityId>::new()));
    let selected_id = Rc::new(RefCell::new(None::<EntityId>));

    let render_list: Rc<dyn Fn()> = {
        let filtered_ids = Rc::clone(&filtered_ids);
        let list = list.clone();
        let search = search.clone();
        let club_search = club_search.clone();
        let role_combo = role_combo.clone();
        let count_lbl = count_lbl.clone();
        let state = state.clone();
        Rc::new(move || {
            let q = search.text().trim().to_owned();
            let club_q = fold_ascii(club_search.text().trim());
            let want_role = role_combo.active_id().unwrap_or_else(|| "all".into());
            while let Some(child) = list.first_child() {
                list.remove(&child);
            }
            let staff_ref = state.staff();
            let map_ref = state.staff_map();
            let mut ordered: Vec<EntityId> = if q.is_empty() {
                staff_ref.iter().map(|s| s.id).collect()
            } else {
                state.staff_index().search(&q, 5_000)
            };
            if q.is_empty() {
                ordered.sort_by(|a, b| {
                    let ca_a = map_ref.get(a).and_then(|&i| staff_ref[i].field("attributes.ca")).and_then(FieldValue::as_f64).unwrap_or(0.0);
                    let ca_b = map_ref.get(b).and_then(|&i| staff_ref[i].field("attributes.ca")).and_then(FieldValue::as_f64).unwrap_or(0.0);
                    ca_b.total_cmp(&ca_a)
                });
            }
            let mut ids = Vec::new();
            let mut matched = 0usize;
            for sid in ordered {
                let Some(&idx) = map_ref.get(&sid) else { continue };
                let s = &staff_ref[idx];
                let cname = match s.field("club_name") {
                    Some(FieldValue::String(c)) => c.as_str(),
                    _ => "",
                };
                if !club_q.is_empty() && !fold_ascii(cname).contains(&club_q) {
                    continue;
                }
                if want_role != "all" {
                    let srole = match s.field("role") {
                        Some(FieldValue::String(r)) => r.as_str(),
                        _ => "Staff",
                    };
                    if srole != want_role.as_str() {
                        continue;
                    }
                }
                matched += 1;
                if ids.len() >= 250 {
                    continue;
                }
                ids.push(s.id);
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                let left = gtk::Box::new(gtk::Orientation::Vertical, 1);
                left.set_hexpand(true);
                let name = gtk::Label::new(Some(&s.name));
                name.set_xalign(0.0);
                name.set_ellipsize(gtk::pango::EllipsizeMode::End);
                let ca = s.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let pa = s.field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let meta_txt = if cname.is_empty() {
                    format!("CA {ca:.0} / PA {pa:.0}")
                } else {
                    format!("{cname}  •  CA {ca:.0} / PA {pa:.0}")
                };
                let meta = gtk::Label::new(Some(&meta_txt));
                meta.add_css_class("retro-subtitle");
                meta.set_xalign(0.0);
                left.append(&name);
                left.append(&meta);
                row.append(&left);
                let role = match s.field("role") {
                    Some(FieldValue::String(r)) => r.as_str(),
                    _ => "Staff",
                };
                row.append(&chip(&role.to_uppercase(), if role == "Manager" { "chip-gold" } else { "chip-ok" }));
                row.append(&saved_lists::add_to_list_button(s.id, &state));
                row.append(&saved_lists::quick_add_button(s.id, &state, true));
                let lr = gtk::ListBoxRow::new();
                lr.set_child(Some(&row));
                list.append(&lr);
            }
            if matched > ids.len() {
                count_lbl.set_text(&format!("{} / {} SHOWN", ids.len(), matched));
            } else {
                count_lbl.set_text(&format!("{} SHOWN", ids.len()));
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
            let Ok(staff) = state.backend().get_entity(id) else { return };
            populate_staff_detail(&detail_box, &staff, &state);
        })
    };

    render_list();

    let rl_search = Rc::clone(&render_list);
    let debounced_search = debounce(std::time::Duration::from_millis(60), move || rl_search());
    search.connect_search_changed(move |_| debounced_search());
    let rl_club = Rc::clone(&render_list);
    let debounced_club = debounce(std::time::Duration::from_millis(60), move || rl_club());
    club_search.connect_search_changed(move |_| debounced_club());
    let rl_role = Rc::clone(&render_list);
    let debounced_role = debounce(std::time::Duration::from_millis(25), move || rl_role());
    role_combo.connect_changed(move |_| debounced_role());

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

    let rl_ref = Rc::clone(&render_list);
    let rd_ref = Rc::clone(&render_detail);
    let sel_ref = Rc::clone(&selected_id);
    let rtc_ref = Rc::clone(&rebuild_transfer_clubs);
    state.on_refresh_kinds(
        vec![crate::ChangeKind::Entities, crate::ChangeKind::BackendSwapped],
        move || {
            rtc_ref();
            rl_ref();
            if let Some(id) = *sel_ref.borrow() {
                rd_ref(id);
            }
        },
    );

    let rl_entity = Rc::clone(&render_list);
    let rd_entity = Rc::clone(&render_detail);
    let sel_entity = Rc::clone(&selected_id);
    state.on_entity_updated(move |id| {
        rl_entity();
        if *sel_entity.borrow() == Some(id) {
            rd_entity(id);
        }
    });
}

fn populate_staff_detail(container: &gtk::Box, staff: &Entity, state: &AppState) {
    let banner = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    banner.add_css_class("retro-banner");
    let title = gtk::Label::new(Some(&staff.name.to_uppercase()));
    title.add_css_class("retro-brand");
    title.set_xalign(0.0);
    title.set_hexpand(true);
    let role = match staff.field("role") {
        Some(FieldValue::String(r)) => r.as_str(),
        _ => "Staff",
    };
    let ca = staff.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
    let pa = staff.field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0);
    let rep = staff.field("reputation").and_then(FieldValue::as_f64).unwrap_or(0.0);
    banner.append(&title);
    banner.append(&chip(&role.to_uppercase(), "chip-gold"));
    banner.append(&chip(&format!("CA {ca:.0}/{pa:.0}"), "chip-ok"));
    if rep > 0.0 {
        banner.append(&chip(&format!("REP {rep:.0}"), "chip-loan"));
    }
    banner.append(&saved_lists::add_to_list_button(staff.id, state));
    banner.append(&saved_lists::quick_add_button(staff.id, state, false));
    container.append(&banner);
    attribute_toolbar::append(container, staff, state);

    const CATEGORIES: &[(&str, &[(&str, &str)])] = &[
        (
            "COACHING",
            &[
                ("attributes.coaching", "Attacking (Coaching)"),
                ("attributes.defending_coaching", "Defending"),
                ("attributes.fitness_coaching", "Fitness"),
                ("attributes.goalkeeping_coaching", "Goalkeeping"),
                ("attributes.possession_coaching", "Possession"),
                ("attributes.technical_coaching", "Technical"),
                ("attributes.tactical", "Tactical"),
                ("attributes.set_pieces_coaching", "Set Pieces"),
                ("attributes.working_with_youngsters", "Working w/ Youngsters"),
            ],
        ),
        (
            "MENTAL",
            &[
                ("attributes.determination", "Determination"),
                ("attributes.man_management", "Man Management"),
                ("attributes.motivating", "Motivating"),
                ("attributes.discipline", "Discipline (Authority)"),
            ],
        ),
        (
            "KNOWLEDGE",
            &[
                ("attributes.judging_ability", "Judging Ability"),
                ("attributes.judging_potential", "Judging Potential"),
                ("attributes.judging_staff", "Judging Staff"),
                ("attributes.tactical_knowledge", "Tactical Knowledge"),
                ("attributes.data_analysis", "Data Analysis"),
                ("attributes.negotiating", "Negotiating"),
            ],
        ),
        (
            "MEDICAL",
            &[
                ("attributes.physiotherapy", "Physiotherapy"),
                ("attributes.sports_science", "Sports Science"),
            ],
        ),
        (
            "PERSONALITY",
            &[
                ("attributes.adaptability", "Adaptability"),
                ("attributes.hidden.ambition", "Ambition"),
                ("attributes.hidden.loyalty", "Loyalty"),
                ("attributes.hidden.pressure", "Pressure"),
                ("attributes.hidden.professionalism", "Professionalism"),
                ("attributes.hidden.sportsmanship", "Sportsmanship"),
                ("attributes.hidden.temperament", "Temperament"),
                ("attributes.hidden.controversy", "Controversy"),
            ],
        ),
    ];

    let notebook = gtk::Notebook::new();
    notebook.set_vexpand(true);
    for &(tab_title, items) in CATEGORIES {
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 6);
        panel.set_margin_top(12);
        panel.set_margin_bottom(12);
        panel.set_margin_start(10);
        panel.set_margin_end(10);
        let grid = gtk::Grid::new();
        grid.set_row_spacing(6);
        grid.set_column_spacing(10);
        for (idx, &(path_str, label_text)) in items.iter().enumerate() {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.add_css_class("attr-row");
            row.set_hexpand(true);
            let lbl = gtk::Label::new(Some(label_text));
            lbl.set_xalign(0.0);
            lbl.set_hexpand(true);
            let path = FieldPath::from(path_str);
            let old = staff.fields.get(&path).cloned();
            let has_field = old.is_some();
            let val = old.as_ref().and_then(FieldValue::as_f64).unwrap_or(1.0);
            let spin = gtk::SpinButton::with_range(1.0, 20.0, 1.0);
            spin.set_value(val);
            spin.set_sensitive(has_field);
            let btn = gtk::Button::with_label("SET");
            btn.set_sensitive(has_field);
            let st = state.clone();
            let sid = staff.id;
            let spin_cb = spin.clone();
            btn.connect_clicked(move |_| {
                let Some(old_v) = old.clone() else { return };
                let Some(new_v) = old_v.with_numeric(spin_cb.value().clamp(1.0, 20.0)) else { return };
                let mut tx = BTreeMap::new();
                tx.insert(sid, ([(path.clone(), old_v)].into(), [(path.clone(), new_v)].into()));
                let _ = st.commit_batch(format!("Staff edit {}", pretty_field(&path.0)), &tx);
            });
            row.append(&lbl);
            row.append(&attr_badge(val));
            row.append(&spin);
            row.append(&btn);
            grid.attach(&row, (idx % 2) as i32, (idx / 2) as i32, 1, 1);
        }
        panel.append(&grid);
        notebook.append_page(&panel, Some(&gtk::Label::new(Some(tab_title))));
    }
    container.append(&notebook);
    let _ = STAFF_ATTRS;
}
