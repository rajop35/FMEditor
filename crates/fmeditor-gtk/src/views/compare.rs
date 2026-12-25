use crate::{
    widgets::{attr_badge, chip, debounce, pretty_field, section_label},
    AppState,
};
use adw::prelude::*;
use fmeditor_core::{
    leagues::player_best_slot,
    leagues::PositionSlot,
    model::{Entity, EntityId, EntityKind, FieldValue},
    search::SearchIndex,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

const COMPARE_GROUPS: &[(&str, &[&str])] = &[
    (
        "Ability & Contract",
        &[
            "attributes.ca",
            "attributes.pa",
            "age",
            "height",
            "contract.wage",
            "contract.years_remaining",
            "contract.expiry_year",
        ],
    ),
    (
        "Technical (1–20)",
        &[
            "attributes.technical.corners", "attributes.technical.crossing",
            "attributes.technical.dribbling", "attributes.technical.finishing",
            "attributes.technical.first_touch", "attributes.technical.free_kicks",
            "attributes.technical.heading", "attributes.technical.long_shots",
            "attributes.technical.long_throws", "attributes.technical.marking",
            "attributes.technical.passing", "attributes.technical.penalty_taking",
            "attributes.technical.tackling", "attributes.technical.technique",
        ],
    ),
    (
        "Mental (1–20)",
        &[
            "attributes.mental.aggression", "attributes.mental.anticipation",
            "attributes.mental.bravery", "attributes.mental.composure",
            "attributes.mental.concentration", "attributes.mental.decisions",
            "attributes.mental.determination", "attributes.mental.flair",
            "attributes.mental.leadership", "attributes.mental.off_the_ball",
            "attributes.mental.positioning", "attributes.mental.teamwork",
            "attributes.mental.vision", "attributes.mental.work_rate",
        ],
    ),
    (
        "Physical (1–20)",
        &[
            "attributes.physical.acceleration", "attributes.physical.agility",
            "attributes.physical.balance", "attributes.physical.jumping_reach",
            "attributes.physical.natural_fitness", "attributes.physical.pace",
            "attributes.physical.stamina", "attributes.physical.strength",
        ],
    ),
    (
        "Hidden (1–20)",
        &[
            "attributes.hidden.adaptability", "attributes.hidden.ambition",
            "attributes.hidden.controversy", "attributes.hidden.loyalty",
            "attributes.hidden.pressure", "attributes.hidden.professionalism",
            "attributes.hidden.sportsmanship", "attributes.hidden.temperament",
        ],
    ),
];

fn slot_code(p: &Entity) -> &'static str {
    match player_best_slot(p) {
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
    let pick_row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    pick_row.add_css_class("retro-panel");

    let build_picker = |label_txt: &str| {
        let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
        col.set_hexpand(true);
        let lbl = section_label(label_txt);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Search player…"));
        let combo = gtk::ComboBoxText::new();
        combo.set_hexpand(true);
        col.append(&lbl);
        col.append(&search);
        col.append(&combo);
        (col, search, combo)
    };

    let (col_a, search_a, combo_a) = build_picker("Player A");
    let (col_b, search_b, combo_b) = build_picker("Player B");
    pick_row.append(&col_a);
    pick_row.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    pick_row.append(&col_b);
    page.append(&pick_row);

    let scroll = gtk::ScrolledWindow::builder().vexpand(true).build();
    let results = gtk::Box::new(gtk::Orientation::Vertical, 8);
    scroll.set_child(Some(&results));
    page.append(&scroll);

    let init_players = state.backend().list_entities(EntityKind::Player).unwrap_or_default();
    let init_idx = SearchIndex::build(&init_players);
    let init_map: HashMap<EntityId, usize> = init_players.iter().enumerate().map(|(i, p)| (p.id, i)).collect();
    let players = Rc::new(RefCell::new(init_players));
    let search_idx = Rc::new(RefCell::new(init_idx));
    let id_map = Rc::new(RefCell::new(init_map));
    let syncing = Rc::new(std::cell::Cell::new(false));

    let fill_combo = {
        let players = Rc::clone(&players);
        let search_idx = Rc::clone(&search_idx);
        let id_map = Rc::clone(&id_map);
        let syncing = Rc::clone(&syncing);
        Rc::new(move |combo: &gtk::ComboBoxText, q: &str, default_idx: usize| {
            syncing.set(true);
            let prev = combo.active_id();
            let pref = players.borrow();
            let mref = id_map.borrow();
            let ids: Vec<EntityId> = if q.trim().is_empty() {
                pref.iter().take(40).map(|p| p.id).collect()
            } else {
                search_idx.borrow().search(q.trim(), 40)
            };
            combo.remove_all();
            for id in &ids {
                if let Some(&i) = mref.get(id) {
                    let p = &pref[i];
                    let ca = p.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
                    combo.append(Some(&id.0.to_string()), &format!("{} (CA {ca:.0})", p.name));
                }
            }
            if let Some(pid) = prev.filter(|id| ids.iter().any(|x| x.0.to_string() == id.as_str())) {
                combo.set_active_id(Some(&pid));
            } else if let Some(pick) = ids.get(default_idx).or_else(|| ids.first()) {
                combo.set_active_id(Some(&pick.0.to_string()));
            }
            syncing.set(false);
        })
    };

    let render_diff: Rc<dyn Fn()> = {
        let players = Rc::clone(&players);
        let id_map = Rc::clone(&id_map);
        let combo_a = combo_a.clone();
        let combo_b = combo_b.clone();
        let results = results.clone();
        Rc::new(move || {
            while let Some(c) = results.first_child() {
                results.remove(&c);
            }
            let pref = players.borrow();
            let mref = id_map.borrow();
            let pa = combo_a
                .active_id()
                .and_then(|s| s.parse::<u32>().ok())
                .and_then(|id| mref.get(&EntityId(id)).map(|&i| &pref[i]));
            let pb = combo_b
                .active_id()
                .and_then(|s| s.parse::<u32>().ok())
                .and_then(|id| mref.get(&EntityId(id)).map(|&i| &pref[i]));
            let (Some(a), Some(b)) = (pa, pb) else {
                let empty = gtk::Label::new(Some("Select two players above to compare side-by-side."));
                empty.add_css_class("retro-dim");
                empty.set_margin_top(24);
                results.append(&empty);
                return;
            };

            // Summary header
            let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            head.add_css_class("retro-panel");
            let card_for = |p: &Entity| {
                let bx = gtk::Box::new(gtk::Orientation::Vertical, 2);
                bx.set_hexpand(true);
                let nm = gtk::Label::new(Some(&p.name));
                nm.add_css_class("retro-heading");
                nm.set_xalign(0.0);
                nm.set_ellipsize(gtk::pango::EllipsizeMode::End);
                let nat = match p.field("nationality") {
                    Some(FieldValue::String(s)) => s.as_str(),
                    _ => "—",
                };
                let lg = match p.field("league") {
                    Some(FieldValue::String(s)) => s.as_str(),
                    _ => "—",
                };
                let meta = gtk::Label::new(Some(&format!("{}  •  {nat}  •  {lg}", slot_code(p))));
                meta.add_css_class("retro-dim");
                meta.set_xalign(0.0);
                bx.append(&nm);
                bx.append(&meta);
                bx
            };
            head.append(&card_for(a));
            head.append(&chip("VS", "chip-gold"));
            head.append(&card_for(b));
            results.append(&head);

            // Side-by-side attribute rows
            for &(group_name, fields) in COMPARE_GROUPS {
                let panel = gtk::Box::new(gtk::Orientation::Vertical, 4);
                panel.add_css_class("retro-panel");
                panel.append(&section_label(group_name));
                for &field in fields {
                    let va = a.field(field).and_then(FieldValue::as_f64);
                    let vb = b.field(field).and_then(FieldValue::as_f64);
                    if va.is_none() && vb.is_none() {
                        continue;
                    }
                    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                    row.add_css_class("attr-row");

                    let is_attr20 = field.starts_with("attributes.")
                        && !matches!(field, "attributes.ca" | "attributes.pa");
                    let fmt_v = |v: Option<f64>| match v {
                        Some(n) if field == "contract.wage" => FieldValue::I64(n as i64).format_short(),
                        Some(n) => format!("{n:.0}"),
                        None => "—".into(),
                    };

                    let left_w: gtk::Widget = if is_attr20 {
                        if let Some(n) = va { attr_badge(n).upcast() } else { gtk::Label::new(Some("—")).upcast() }
                    } else {
                        let l = gtk::Label::new(Some(&fmt_v(va)));
                        l.add_css_class("retro-mono");
                        l.set_width_chars(8);
                        l.set_xalign(1.0);
                        l.upcast()
                    };

                    let mid = gtk::Label::new(Some(&pretty_field(field)));
                    mid.set_hexpand(true);
                    mid.set_xalign(0.5);
                    mid.add_css_class("retro-dim");

                    let diff_txt = match (va, vb) {
                        (Some(x), Some(y)) if (x - y).abs() >= 1.0 => {
                            let d = x - y;
                            if field == "attributes.hidden.controversy" {
                                if d < 0.0 { (format!("{d:+.0}"), "diff-changed") } else { (format!("{d:+.0}"), "diff-skipped") }
                            } else if d > 0.0 {
                                (format!("{d:+.0}"), "diff-changed")
                            } else {
                                (format!("{d:+.0}"), "diff-skipped")
                            }
                        }
                        _ => ("0".into(), "diff-unchanged"),
                    };
                    let diff_lbl = gtk::Label::new(Some(&diff_txt.0));
                    diff_lbl.add_css_class(diff_txt.1);
                    diff_lbl.set_width_chars(6);

                    let right_w: gtk::Widget = if is_attr20 {
                        if let Some(n) = vb { attr_badge(n).upcast() } else { gtk::Label::new(Some("—")).upcast() }
                    } else {
                        let l = gtk::Label::new(Some(&fmt_v(vb)));
                        l.add_css_class("retro-mono");
                        l.set_width_chars(8);
                        l.set_xalign(0.0);
                        l.upcast()
                    };

                    row.append(&left_w);
                    row.append(&diff_lbl);
                    row.append(&mid);
                    row.append(&right_w);
                    panel.append(&row);
                }
                results.append(&panel);
            }
        })
    };

    fill_combo(&combo_a, "", 0);
    fill_combo(&combo_b, "", 1);
    render_diff();

    let da = {
        let fc = Rc::clone(&fill_combo);
        let ca = combo_a.clone();
        let sa = search_a.clone();
        let rd = Rc::clone(&render_diff);
        debounce(std::time::Duration::from_millis(60), move || {
            fc(&ca, sa.text().as_str(), 0);
            rd();
        })
    };
    search_a.connect_search_changed(move |_| da());

    let db = {
        let fc = Rc::clone(&fill_combo);
        let cb = combo_b.clone();
        let sb = search_b.clone();
        let rd = Rc::clone(&render_diff);
        debounce(std::time::Duration::from_millis(60), move || {
            fc(&cb, sb.text().as_str(), 0);
            rd();
        })
    };
    search_b.connect_search_changed(move |_| db());

    let sy_a = Rc::clone(&syncing);
    let rd_a = Rc::clone(&render_diff);
    combo_a.connect_changed(move |_| if !sy_a.get() { rd_a() });
    let sy_b = Rc::clone(&syncing);
    let rd_b = Rc::clone(&render_diff);
    combo_b.connect_changed(move |_| if !sy_b.get() { rd_b() });

    let st_swap = state.clone();
    let p_swap = Rc::clone(&players);
    let idx_swap = Rc::clone(&search_idx);
    let map_swap = Rc::clone(&id_map);
    let fc_swap = Rc::clone(&fill_combo);
    let ca_swap = combo_a;
    let cb_swap = combo_b;
    let sa_swap = search_a;
    let sb_swap = search_b;
    let rd_swap = Rc::clone(&render_diff);
    state.on_refresh_kinds(vec![crate::ChangeKind::BackendSwapped], move || {
        if let Ok(fresh) = st_swap.backend().list_entities(EntityKind::Player) {
            *idx_swap.borrow_mut() = SearchIndex::build(&fresh);
            *map_swap.borrow_mut() = fresh.iter().enumerate().map(|(i, p)| (p.id, i)).collect();
            *p_swap.borrow_mut() = fresh;
            fc_swap(&ca_swap, sa_swap.text().as_str(), 0);
            fc_swap(&cb_swap, sb_swap.text().as_str(), 1);
            rd_swap();
        }
    });
}
