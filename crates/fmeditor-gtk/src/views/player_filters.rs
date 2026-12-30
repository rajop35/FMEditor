use crate::widgets::debounce;
use adw::prelude::*;
use fmeditor_core::{
    leagues::{entity_league, player_best_slot, PositionSlot, KNOWN_LEAGUES},
    model::{Entity, EntityKind, FieldValue},
    search::fold_ascii,
};
use std::{rc::Rc, time::Duration};

#[derive(Clone)]
pub struct PlayerFilterSnapshot {
    pub is_default: bool,
    league: Option<String>,
    club_folded: String,
    target_pos: Option<PositionSlot>,
    filter_pos: bool,
    age_min: f64,
    age_max: f64,
    ca_min: f64,
    ca_max: f64,
    pa_min: f64,
    pa_max: f64,
}

impl PlayerFilterSnapshot {
    pub fn matches(&self, player: &Entity) -> bool {
        if self.is_default || player.kind != EntityKind::Player {
            return true;
        }
        if let Some(sel) = &self.league {
            if entity_league(player) != sel.as_str() {
                return false;
            }
        }
        if !self.club_folded.is_empty() {
            let cname = match player.field("club_name") {
                Some(FieldValue::String(s)) => s.as_str(),
                _ => "",
            };
            if !fold_ascii(cname).contains(&self.club_folded) {
                return false;
            }
        }
        if self.filter_pos && player_best_slot(player) != self.target_pos {
            return false;
        }
        if self.age_min > 14.0 || self.age_max < 60.0 {
            let age = player.field("age").and_then(FieldValue::as_f64).unwrap_or(-1.0);
            if age < self.age_min || age > self.age_max {
                return false;
            }
        }
        if self.ca_min > 1.0 || self.ca_max < 200.0 {
            let ca = player.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(-1.0);
            if ca < self.ca_min || ca > self.ca_max {
                return false;
            }
        }
        if self.pa_min > 1.0 || self.pa_max < 200.0 {
            let pa = player.field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(-1.0);
            if pa < self.pa_min || pa > self.pa_max {
                return false;
            }
        }
        true
    }
}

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
    syncing: Rc<std::cell::Cell<bool>>,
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
            cl.set_placeholder_text(Some("Club…"));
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

        let reset_btn = gtk::Button::with_label("Reset");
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
            syncing: Rc::new(std::cell::Cell::new(false)),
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

    pub fn snapshot(&self) -> PlayerFilterSnapshot {
        let league = self
            .league_combo
            .as_ref()
            .and_then(|c| c.active_id())
            .map(|id| id.to_string())
            .filter(|id| id != "__all__");
        let club_folded = self
            .club_entry
            .as_ref()
            .map(|e| fold_ascii(e.text().trim()))
            .unwrap_or_default();
        let want_pos = self.pos_combo.active_id().unwrap_or_else(|| "all".into());
        let filter_pos = want_pos != "all";
        let target_pos = match want_pos.as_str() {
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
        let age_min = self.age_min.value();
        let age_max = self.age_max.value();
        let ca_min = self.ca_min.value();
        let ca_max = self.ca_max.value();
        let pa_min = self.pa_min.value();
        let pa_max = self.pa_max.value();
        let is_default = league.is_none()
            && club_folded.is_empty()
            && !filter_pos
            && age_min <= 14.0
            && age_max >= 60.0
            && ca_min <= 1.0
            && ca_max >= 200.0
            && pa_min <= 1.0
            && pa_max >= 200.0;
        PlayerFilterSnapshot {
            is_default,
            league,
            club_folded,
            target_pos,
            filter_pos,
            age_min,
            age_max,
            ca_min,
            ca_max,
            pa_min,
            pa_max,
        }
    }

    pub fn set_leagues(&self, leagues: &[String]) {
        let Some(lg) = &self.league_combo else { return };
        self.syncing.set(true);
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
        self.syncing.set(false);
    }

    pub fn connect_changed(&self, on_change: impl Fn() + 'static) {
        let cb = Rc::new(on_change);
        let debounced = Rc::new(debounce(Duration::from_millis(60), {
            let cb = Rc::clone(&cb);
            move || cb()
        }));

        if let Some(lg) = &self.league_combo {
            let cb = Rc::clone(&cb);
            let sync = Rc::clone(&self.syncing);
            lg.connect_changed(move |_| {
                if !sync.get() {
                    cb();
                }
            });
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
