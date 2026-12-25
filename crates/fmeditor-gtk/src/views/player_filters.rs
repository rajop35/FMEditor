use crate::widgets::debounce;
use adw::prelude::*;
use fmeditor_core::{
    leagues::{entity_league, player_best_slot, PositionSlot, KNOWN_LEAGUES},
    model::{Entity, EntityKind, FieldValue},
    search::fold_ascii,
};
use std::{rc::Rc, time::Duration};

/// Reusable compact player filter bar supporting Age, CA, PA, Position, and optionally
/// League + Club name search. Used across Players, Bulk Edit, and the Target-List picker.
#[derive(Clone)]
pub struct PlayerFilterBar {
    pub widget: gtk::Box,
    league_combo: Option<gtk::ComboBoxText>,
    club_entry: Option<gtk::SearchEntry>,
    pos_combo: gtk::ComboBoxText,
    age_min: gtk::SpinButton,
    age_max: gtk::SpinButton,
    ca_min: gtk::SpinButton,
    ca_max: gtk::SpinButton,
    pa_min: gtk::SpinButton,
    pa_max: gtk::SpinButton,
    reset_btn: gtk::Button,
}

impl PlayerFilterBar {
    pub fn new(include_league_club: bool) -> Self {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.set_hexpand(true);
        let flow = gtk::FlowBox::new();
        flow.set_selection_mode(gtk::SelectionMode::None);
        flow.set_row_spacing(4);
        flow.set_column_spacing(6);
        flow.set_hexpand(true);
        widget.append(&flow);

        let group = |items: Vec<gtk::Widget>| {
            let b = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            for item in items {
                b.append(&item);
            }
            b
        };

        let (league_combo, club_entry) = if include_league_club {
            let lg = gtk::ComboBoxText::new();
            lg.append(Some("__all__"), "ALL LEAGUES");
            for league in KNOWN_LEAGUES {
                lg.append(Some(league), league);
            }
            lg.set_active_id(Some("__all__"));
            flow.insert(&lg, -1);

            let cl = gtk::SearchEntry::new();
            cl.set_placeholder_text(Some("Club name…"));
            cl.set_width_chars(14);
            flow.insert(&cl, -1);
            (Some(lg), Some(cl))
        } else {
            (None, None)
        };

        let pos_combo = gtk::ComboBoxText::new();
        for (id, label) in [
            ("all", "ALL POS"),
            ("gk", "GK"),
            ("cb", "CB"),
            ("fb", "FB (RB/LB)"),
            ("dm", "CDM"),
            ("cm", "CM"),
            ("cam", "CAM"),
            ("wing", "W (LW/RW)"),
            ("st", "ST"),
        ] {
            pos_combo.append(Some(id), label);
        }
        pos_combo.set_active_id(Some("all"));

        let mk_spin = |min: f64, max: f64, init: f64, tip: &str| {
            let s = gtk::SpinButton::with_range(min, max, 1.0);
            s.set_value(init);
            s.set_width_chars(3);
            s.set_tooltip_text(Some(tip));
            s
        };
        let mk_lbl = |text: &str| {
            let l = gtk::Label::new(Some(text));
            l.add_css_class("retro-dim");
            l
        };

        let age_min = mk_spin(14.0, 60.0, 14.0, "Minimum age");
        let age_max = mk_spin(14.0, 60.0, 60.0, "Maximum age");
        let ca_min = mk_spin(1.0, 200.0, 1.0, "Minimum CA");
        let ca_max = mk_spin(1.0, 200.0, 200.0, "Maximum CA");
        let pa_min = mk_spin(1.0, 200.0, 1.0, "Minimum PA");
        let pa_max = mk_spin(1.0, 200.0, 200.0, "Maximum PA");

        let reset_btn = gtk::Button::with_label("[RESET]");
        reset_btn.set_tooltip_text(Some("Reset all player filters"));

        flow.insert(&group(vec![mk_lbl("POS").upcast(), pos_combo.clone().upcast()]), -1);
        flow.insert(
            &group(vec![
                mk_lbl("AGE").upcast(),
                age_min.clone().upcast(),
                mk_lbl("–").upcast(),
                age_max.clone().upcast(),
            ]),
            -1,
        );
        flow.insert(
            &group(vec![
                mk_lbl("CA").upcast(),
                ca_min.clone().upcast(),
                mk_lbl("–").upcast(),
                ca_max.clone().upcast(),
            ]),
            -1,
        );
        flow.insert(
            &group(vec![
                mk_lbl("PA").upcast(),
                pa_min.clone().upcast(),
                mk_lbl("–").upcast(),
                pa_max.clone().upcast(),
            ]),
            -1,
        );
        flow.insert(&reset_btn, -1);

        let bar = Self {
            widget,
            league_combo,
            club_entry,
            pos_combo,
            age_min,
            age_max,
            ca_min,
            ca_max,
            pa_min,
            pa_max,
            reset_btn,
        };

        let reset_clone = bar.clone();
        bar.reset_btn.connect_clicked(move |_| {
            if let Some(lg) = &reset_clone.league_combo {
                lg.set_active_id(Some("__all__"));
            }
            if let Some(cl) = &reset_clone.club_entry {
                cl.set_text("");
            }
            reset_clone.pos_combo.set_active_id(Some("all"));
            reset_clone.age_min.set_value(14.0);
            reset_clone.age_max.set_value(60.0);
            reset_clone.ca_min.set_value(1.0);
            reset_clone.ca_max.set_value(200.0);
            reset_clone.pa_min.set_value(1.0);
            reset_clone.pa_max.set_value(200.0);
        });

        bar
    }

    pub fn is_default(&self) -> bool {
        let lg_default = self
            .league_combo
            .as_ref()
            .and_then(|c| c.active_id())
            .is_none_or(|id| id == "__all__");
        let cl_default = self
            .club_entry
            .as_ref()
            .is_none_or(|e| e.text().trim().is_empty());
        let pos_default = self.pos_combo.active_id().is_none_or(|id| id == "all");
        lg_default
            && cl_default
            && pos_default
            && self.age_min.value() <= 14.0
            && self.age_max.value() >= 60.0
            && self.ca_min.value() <= 1.0
            && self.ca_max.value() >= 200.0
            && self.pa_min.value() <= 1.0
            && self.pa_max.value() >= 200.0
    }

    pub fn matches(&self, player: &Entity) -> bool {
        if player.kind != EntityKind::Player {
            return true;
        }
        if self.is_default() {
            return true;
        }

        if let Some(lg) = &self.league_combo {
            let sel = lg.active_id().unwrap_or_else(|| "__all__".into());
            if sel != "__all__" && entity_league(player) != sel.as_str() {
                return false;
            }
        }

        if let Some(cl) = &self.club_entry {
            let q = fold_ascii(cl.text().trim());
            if !q.is_empty() {
                let cname = match player.field("club_name") {
                    Some(FieldValue::String(s)) => s.as_str(),
                    _ => "",
                };
                if !fold_ascii(cname).contains(&q) {
                    return false;
                }
            }
        }

        let want_pos = self.pos_combo.active_id().unwrap_or_else(|| "all".into());
        if want_pos != "all" {
            let target = match want_pos.as_str() {
                "gk" => Some(PositionSlot::Gk),
                "cb" => Some(PositionSlot::Cb),
                "fb" => Some(PositionSlot::Fb),
                "dm" => Some(PositionSlot::Dm),
                "cm" => Some(PositionSlot::Cm),
                "cam" => Some(PositionSlot::Cam),
                "wing" => Some(PositionSlot::Wing),
                "st" => Some(PositionSlot::St),
                _ => None,
            };
            if player_best_slot(player) != target {
                return false;
            }
        }

        let amin = self.age_min.value();
        let amax = self.age_max.value();
        if amin > 14.0 || amax < 60.0 {
            let age = player.field("age").and_then(FieldValue::as_f64).unwrap_or(-1.0);
            if age < amin || age > amax {
                return false;
            }
        }

        let cmin = self.ca_min.value();
        let cmax = self.ca_max.value();
        if cmin > 1.0 || cmax < 200.0 {
            let ca = player.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(-1.0);
            if ca < cmin || ca > cmax {
                return false;
            }
        }

        let pmin = self.pa_min.value();
        let pmax = self.pa_max.value();
        if pmin > 1.0 || pmax < 200.0 {
            let pa = player.field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(-1.0);
            if pa < pmin || pa > pmax {
                return false;
            }
        }

        true
    }

    pub fn set_leagues(&self, leagues: &[String]) {
        let Some(lg) = &self.league_combo else { return };
        let prev = lg.active_id();
        lg.remove_all();
        lg.append(Some("__all__"), "ALL LEAGUES");
        for l in leagues {
            lg.append(Some(l), l);
        }
        if let Some(prev_id) = prev.filter(|id| id == "__all__" || leagues.iter().any(|l| l == id.as_str())) {
            lg.set_active_id(Some(&prev_id));
        } else {
            lg.set_active_id(Some("__all__"));
        }
    }

    pub fn connect_changed(&self, on_change: impl Fn() + 'static) {
        let cb = Rc::new(on_change);
        let debounced = Rc::new(debounce(Duration::from_millis(60), {
            let cb = Rc::clone(&cb);
            move || cb()
        }));

        if let Some(lg) = &self.league_combo {
            let cb = Rc::clone(&cb);
            lg.connect_changed(move |_| cb());
        }
        if let Some(cl) = &self.club_entry {
            let d = Rc::clone(&debounced);
            cl.connect_search_changed(move |_| d());
        }
        {
            let cb = Rc::clone(&cb);
            self.pos_combo.connect_changed(move |_| cb());
        }
        for spin in [
            &self.age_min,
            &self.age_max,
            &self.ca_min,
            &self.ca_max,
            &self.pa_min,
            &self.pa_max,
        ] {
            let d = Rc::clone(&debounced);
            spin.connect_value_changed(move |_| d());
        }
    }
}
