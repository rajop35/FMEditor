use crate::{
    views::attribute_toolbar,
    views::saved_lists,
    widgets::{attr_badge, chip, debounce, pretty_field, section_label},
    AppState,
};
use adw::prelude::*;
use fmeditor_core::{
    model::{Entity, EntityId, EntityKind, FieldPath, FieldValue},
    search::SearchIndex,
};
use std::{cell::RefCell, collections::{BTreeMap, HashMap}, rc::Rc};

const STAFF_ATTRS: &[&str] = &[
    "attributes.coaching",
    "attributes.tactical",
    "attributes.working_with_youngsters",
    "attributes.judging_ability",
    "attributes.judging_potential",
    "attributes.man_management",
    "attributes.motivating",
    "attributes.discipline",
    "attributes.adaptability",
];

pub fn build(page: &gtk::Box, state: &AppState) {
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search staff name (e.g. Guardiola, Flick, Maldini)…"));
    page.append(&search);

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
    let placeholder = gtk::Label::new(Some("← Select a staff member to edit attributes or contract."));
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
    let clubs = state.backend().list_entities(EntityKind::Club).unwrap_or_default();
    let source_combo = gtk::ComboBoxText::new();
    source_combo.append(Some("all"), "ALL STAFF");
    let target_combo = gtk::ComboBoxText::new();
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
    let arrow = gtk::Label::new(Some("→"));
    arrow.add_css_class("retro-section");
    let transfer_btn = gtk::Button::with_label("[TRANSFER STAFF]");
    transfer_btn.add_css_class("retro-gold");
    transfer_panel.append(&source_combo);
    transfer_panel.append(&arrow);
    transfer_panel.append(&target_combo);
    transfer_panel.append(&transfer_btn);
    page.append(&transfer_panel);

    let st_tx = state.clone();
    transfer_btn.connect_clicked(move |_| {
        let Some(target_str) = target_combo.active_id() else { return };
        let Ok(target_id) = target_str.parse::<i32>() else { return };
        let src_filter = source_combo.active_id().and_then(|s| s.parse::<i32>().ok());
        let Ok(staff) = st_tx.backend().list_entities(EntityKind::Staff) else { return };
        let path = FieldPath::from("club_id");
        let mut tx = BTreeMap::new();
        for entity in staff {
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
            st_tx.status_label.set_text("[INFO] No staff needed transfer.");
        } else if let Err(err) = st_tx.commit_batch(format!("Mass staff transfer → club #{target_id}"), &tx) {
            st_tx.status_label.set_text(&format!("[ERR] {err}"));
        }
    });

    let init_staff = state.backend().list_entities(EntityKind::Staff).unwrap_or_default();
    let init_idx = SearchIndex::build(&init_staff);
    let init_map: HashMap<EntityId, usize> = init_staff.iter().enumerate().map(|(i, s)| (s.id, i)).collect();
    let staff_vec = Rc::new(RefCell::new(init_staff));
    let search_index = Rc::new(RefCell::new(init_idx));
    let id_to_idx = Rc::new(RefCell::new(init_map));
    let filtered_ids = Rc::new(RefCell::new(Vec::<EntityId>::new()));
    let selected_id = Rc::new(RefCell::new(None::<EntityId>));

    let render_list: Rc<dyn Fn()> = {
        let staff_vec = Rc::clone(&staff_vec);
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
            let staff_ref = staff_vec.borrow();
            let map_ref = id_to_idx.borrow();
            let ordered = search_index.borrow().search(&q, 250);
            let mut ids = Vec::with_capacity(ordered.len());
            for sid in ordered {
                let Some(&idx) = map_ref.get(&sid) else { continue };
                let s = &staff_ref[idx];
                ids.push(s.id);
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                let left = gtk::Box::new(gtk::Orientation::Vertical, 1);
                left.set_hexpand(true);
                let name = gtk::Label::new(Some(&s.name));
                name.set_xalign(0.0);
                let ca = s.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let pa = s.field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0);
                let meta = gtk::Label::new(Some(&format!("CA {ca:.0} / PA {pa:.0}")));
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
    let staff_ref = Rc::clone(&staff_vec);
    let idx_ref = Rc::clone(&search_index);
    let map_ref = Rc::clone(&id_to_idx);
    let rl_ref = Rc::clone(&render_list);
    let rd_ref = Rc::clone(&render_detail);
    let sel_ref = Rc::clone(&selected_id);
    state.on_refresh_kinds(
        vec![crate::ChangeKind::Entities, crate::ChangeKind::BackendSwapped],
        move || {
        if let Ok(fresh) = st_ref.backend().list_entities(EntityKind::Staff) {
            *idx_ref.borrow_mut() = SearchIndex::build(&fresh);
            *map_ref.borrow_mut() = fresh.iter().enumerate().map(|(i, s)| (s.id, i)).collect();
            *staff_ref.borrow_mut() = fresh;
            rl_ref();
            if let Some(id) = *sel_ref.borrow() {
                rd_ref(id);
            }
        }
        },
    );

    let st_entity = state.clone();
    let staff_entity = Rc::clone(&staff_vec);
    let map_entity = Rc::clone(&id_to_idx);
    let idx_entity = Rc::clone(&search_index);
    let rl_entity = Rc::clone(&render_list);
    let rd_entity = Rc::clone(&render_detail);
    let sel_entity = Rc::clone(&selected_id);
    state.on_entity_updated(move |id| {
        let Some(index) = map_entity.borrow().get(&id).copied() else { return };
        let Ok(updated) = st_entity.backend().get_entity(id) else { return };
        let mut entities = staff_entity.borrow_mut();
        let name_changed = entities[index].name != updated.name;
        entities[index] = updated;
        drop(entities);
        if name_changed {
            *idx_entity.borrow_mut() = SearchIndex::build(&staff_entity.borrow());
        }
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
    banner.append(&title);
    banner.append(&chip(&role.to_uppercase(), "chip-gold"));
    banner.append(&saved_lists::add_to_list_button(staff.id, state));
    banner.append(&saved_lists::quick_add_button(staff.id, state, false));
    container.append(&banner);
    attribute_toolbar::append(container, staff, state);

    let panel = gtk::Box::new(gtk::Orientation::Vertical, 6);
    panel.add_css_class("retro-panel");
    panel.append(&section_label("Coaching, Mental & Scouting Attributes (1–20)"));
    let grid = gtk::Grid::new();
    grid.set_row_spacing(6);
    grid.set_column_spacing(8);
    for (idx, path_str) in STAFF_ATTRS.iter().enumerate() {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        row.add_css_class("attr-row");
        row.set_hexpand(true);
        let lbl = gtk::Label::new(Some(&pretty_field(path_str)));
        lbl.set_xalign(0.0);
        lbl.set_hexpand(true);
        let path = FieldPath::from(*path_str);
        let old = staff.fields.get(&path).cloned();
        let val = old.as_ref().and_then(FieldValue::as_f64).unwrap_or(1.0);
        let spin = gtk::SpinButton::with_range(1.0, 20.0, 1.0);
        spin.set_value(val);
        let btn = gtk::Button::with_label("SET");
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
    container.append(&panel);
}
