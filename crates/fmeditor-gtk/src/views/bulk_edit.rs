use crate::{
    views::player_filters::PlayerFilterBar,
    widgets::{section_label, show_diff_dialog},
    AppState,
};
use adw::prelude::*;
use fmeditor_core::{
    bulk::{preview_bulk_edit, transaction_from_preview, DiffStatus, BulkOp},
    model::{field_catalog, EntityKind, FieldPath, FieldValue},
};
use std::rc::Rc;

pub fn build(page: &gtk::Box, state: &AppState) {
    let banner = gtk::Box::new(gtk::Orientation::Vertical, 3);
    banner.add_css_class("retro-banner");
    let desc = gtk::Label::new(Some(
        "Filter entities, apply math/floor/cap/status formulas, review EVERY old → new change in the mandatory Diff Dialog, \
         and commit as a single atomic Undo batch.",
    ));
    desc.set_wrap(true);
    desc.set_xalign(0.0);
    banner.append(&desc);
    page.append(&banner);

    let panel = gtk::Box::new(gtk::Orientation::Vertical, 10);
    panel.add_css_class("retro-panel");
    panel.append(&section_label("1. Target Scope & Filter"));

    let row1 = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let scope = gtk::ComboBoxText::new();
    for (id, name) in [("players", "PLAYERS"), ("staff", "STAFF"), ("clubs", "CLUBS")] {
        scope.append(Some(id), name);
    }
    scope.set_active_id(Some("players"));

    let preset = gtk::ComboBoxText::new();
    for (id, name) in [
        ("all", "ALL IN SCOPE"),
        ("wonderkids", "WONDERKIDS (≤21, PA≥150)"),
        ("injured", "INJURED ONLY"),
        ("banned", "BANNED ONLY"),
        ("unhappy", "UNHAPPY ONLY"),
        ("expiring", "EXPIRING (≤1 YR)"),
    ] {
        preset.append(Some(id), name);
    }
    preset.set_active_id(Some("all"));

    let filter = gtk::Entry::new();
    filter.set_hexpand(true);
    filter.set_placeholder_text(Some("Optional name substring filter…"));

    row1.append(&scope);
    row1.append(&preset);
    row1.append(&filter);
    panel.append(&row1);

    let pfilter_bar = PlayerFilterBar::new(true);
    panel.append(&pfilter_bar.widget);
    let pf_init = pfilter_bar.clone();
    let st_lg = state.clone();
    let refresh_pf_leagues = move || {
        if let Ok(players) = st_lg.backend().list_entities(EntityKind::Player) {
            pf_init.set_leagues(&fmeditor_core::leagues::available_leagues(&players));
        }
    };
    refresh_pf_leagues();
    state.on_refresh_kinds(vec![crate::ChangeKind::BackendSwapped], refresh_pf_leagues);

    panel.append(&section_label("2. Field & Operation"));
    let row2 = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let field_combo = gtk::ComboBoxText::new();
    field_combo.set_hexpand(true);
    populate_fields(&field_combo, EntityKind::Player);

    let op_combo = gtk::ComboBoxText::new();
    for op in [
        "Add", "Subtract", "Set", "Set True", "Set False",
        "Multiply", "Percent (%)", "Floor (min)", "Cap (max)", "Clamp",
        "Extend contract (+yrs)", "Transfer to club ID",
        "Heal injury", "Clear ban", "Max morale/fitness",
    ] {
        op_combo.append_text(op);
    }
    op_combo.set_active(Some(0));

    let min_spin = gtk::SpinButton::with_range(-1_000_000_000.0, 1_000_000_000.0, 1.0);
    min_spin.set_value(1.0);
    min_spin.set_width_chars(8);
    min_spin.set_tooltip_text(Some("Clamp minimum"));
    let amount = gtk::SpinButton::with_range(-1_000_000_000.0, 1_000_000_000.0, 1.0);
    amount.set_value(2.0);
    amount.set_width_chars(10);

    let preview_btn = gtk::Button::with_label("[PREVIEW & APPLY DIFF]");
    preview_btn.add_css_class("retro-accent");

    row2.append(&field_combo);
    row2.append(&op_combo);
    row2.append(&min_spin);
    row2.append(&amount);
    row2.append(&preview_btn);
    panel.append(&row2);

    // Hint row
    let hint = gtk::Label::new(Some("Note: First numeric box is only used as Clamp MIN. Second box is value/delta/club ID."));
    hint.add_css_class("retro-dim");
    hint.set_xalign(0.0);
    panel.append(&hint);
    page.append(&panel);

    let summary = gtk::Label::new(Some("Ready. Choose a field & operation, then press [PREVIEW & APPLY DIFF]."));
    summary.add_css_class("retro-mono");
    summary.set_xalign(0.0);
    summary.set_wrap(true);
    page.append(&summary);

    let field_combo_scope = field_combo.clone();
    let pf_scope = pfilter_bar.clone();
    scope.connect_changed(move |cb| {
        let kind = match cb.active_id().as_deref() {
            Some("staff") => EntityKind::Staff,
            Some("clubs") => EntityKind::Club,
            _ => EntityKind::Player,
        };
        pf_scope.widget.set_visible(kind == EntityKind::Player);
        populate_fields(&field_combo_scope, kind);
    });

    let st = state.clone();
    let sc = scope;
    let pr = preset;
    let flt = filter;
    let fc = field_combo;
    let oc = op_combo;
    let min_sp = min_spin;
    let amt_sp = amount;
    let sum_lbl = summary;
    let pf_apply = pfilter_bar;
    preview_btn.connect_clicked(move |_| {
        let kind = match sc.active_id().as_deref() {
            Some("staff") => EntityKind::Staff,
            Some("clubs") => EntityKind::Club,
            _ => EntityKind::Player,
        };
        let Some(field_str) = fc.active_id() else { return };
        let field_path = FieldPath::from(field_str.as_str());
        let name_q = flt.text().to_lowercase();
        let mode = pr.active_id().unwrap_or_else(|| "all".into());

        let entities: Vec<_> = match st.backend().list_entities(kind) {
            Ok(all) => all
                .into_iter()
                .filter(|e| name_q.is_empty() || e.name.to_lowercase().contains(&name_q))
                .filter(|e| kind != EntityKind::Player || pf_apply.matches(e))
                .filter(|e| match mode.as_str() {
                    "wonderkids" => {
                        e.field("age").and_then(FieldValue::as_f64).unwrap_or(99.0) <= 21.0
                            && e.field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0) >= 150.0
                    }
                    "injured" => e.field("status.injured") == Some(&FieldValue::Bool(true)),
                    "banned" => e.field("status.banned") == Some(&FieldValue::Bool(true)),
                    "unhappy" => e.field("status.unhappy") == Some(&FieldValue::Bool(true)),
                    "expiring" => {
                        e.field("contract.years_remaining").and_then(FieldValue::as_f64).unwrap_or(99.0) <= 1.0
                    }
                    _ => true,
                })
                .collect(),
            Err(err) => {
                sum_lbl.set_text(&format!("[ERR] Could not load entities: {err}"));
                return;
            }
        };

        let val = amt_sp.value();
        let op = match oc.active_text().as_deref() {
            Some("Set") => {
                let sample = entities.iter().find_map(|e| e.fields.get(&field_path));
                match sample.and_then(|v| v.with_numeric(val)) {
                    Some(v) => BulkOp::Set(v),
                    None => {
                        sum_lbl.set_text("[ERR] Selected field is not numeric for Set.");
                        return;
                    }
                }
            }
            Some("Set True") => BulkOp::SetBool(true),
            Some("Set False") => BulkOp::SetBool(false),
            Some("Subtract") => BulkOp::Sub(val),
            Some("Multiply") => BulkOp::Multiply(val),
            Some("Percent (%)") => BulkOp::Percent(val),
            Some("Floor (min)") => BulkOp::Floor(val),
            Some("Cap (max)") => BulkOp::Cap(val),
            Some("Clamp") => BulkOp::Clamp {
                min: min_sp.value().min(val),
                max: min_sp.value().max(val),
            },
            Some("Extend contract (+yrs)") => BulkOp::ExtendContractYears(val.max(0.0).min(50.0) as u8),
            Some("Transfer to club ID") => BulkOp::TransferToClub(val.max(0.0) as u32),
            Some("Heal injury") => BulkOp::HealInjury,
            Some("Clear ban") => BulkOp::ClearBan,
            Some("Max morale/fitness") => BulkOp::MaxMoraleAndFitness,
            _ => BulkOp::Add(val),
        };

        let preview = preview_bulk_edit(&entities, &field_path, &op);
        let changed = preview
            .entries
            .iter()
            .filter(|e| matches!(e.status, DiffStatus::Changed | DiffStatus::Clamped))
            .count();
        sum_lbl.set_text(&format!(
            "Preview generated for {} matched entity/entities — {changed} will change.",
            entities.len()
        ));

        let tx = transaction_from_preview(&preview);
        let st_apply = st.clone();
        let sum_apply = sum_lbl.clone();
        let label = format!("Bulk edit {}", field_path.0);
        let parent = st.window.borrow().clone();
        show_diff_dialog(
            parent.as_ref(),
            &format!("Bulk Edit: {}", field_path.0),
            &preview,
            Rc::new(move || match st_apply.commit_batch(label.clone(), &tx) {
                Ok(n) => sum_apply.set_text(&format!("[COMMITTED] {n} field change(s) applied as 1 Undo batch.")),
                Err(err) => sum_apply.set_text(&format!("[REJECTED] {err}")),
            }),
        );
    });
}

fn populate_fields(combo: &gtk::ComboBoxText, kind: EntityKind) {
    combo.remove_all();
    for meta in field_catalog(kind) {
        combo.append(Some(&meta.path.0), &format!("{} — {}", meta.category.to_uppercase(), meta.path.0));
    }
    match kind {
        EntityKind::Player => {
            combo.set_active_id(Some("attributes.technical.finishing"));
        }
        EntityKind::Staff => {
            combo.set_active_id(Some("attributes.coaching"));
        }
        EntityKind::Club => {
            combo.set_active_id(Some("finances.transfer_budget"));
        }
    }
}
