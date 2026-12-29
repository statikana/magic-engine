//! A compiled card, written back in English from what the engine will do with it. Next to the card's
//! own text it shows what was read but simplified: "other", "nontoken" or "an opponent" that got lost
//! on the way. That's what no other check sees.
//!
//! Sentences say what the engine does, not what a field is called. A part that has no words yet is
//! printed as it is, in ⟦⟧, and so is whatever else is set on a part that has (see [`rest`]), so
//! nothing is left out quietly. ⟨⟩ says what "it" is.

mod always;
mod costs;
mod effects;
mod events;
mod lost;
mod things;
mod values;

use std::cell::{Cell, RefCell};

use magic_ir::{
    AbilityDef, ActivatedAbility, CardDatabase, CardDef, KeywordDef, LayerMod, ModalDef, Span,
    SpellAbility, StaticBody, TargetSpec, Timing, TriggeredAbility, ZoneMask,
};
use serde::Serialize;
use serde_json::Value;

pub use lost::{Differs, differs};

/// The one that gives an ability, inside of it, where "~" is what has it.
const GIVER: &str = "~⟨what gives this⟩";

/// One ability.
#[derive(Debug, Clone)]
pub struct Said {
    pub face: usize,
    /// Where it stands in the text of the face.
    pub span: Span,
    pub words: String,
    pub is_keyword: bool,
    /// The card doesn't say it in words: a land type's mana, what a given keyword stands for.
    pub goes_without_saying: bool,
}

/// Every ability of a card, in its order.
pub fn card(db: &CardDatabase, card: &CardDef) -> Vec<Said> {
    let mut out = Vec::new();
    for (face, def) in card.faces.iter().enumerate() {
        let host = host(db, def);
        for ability in &def.abilities {
            let mut words = Words::new(db);
            words.host.clone_from(&host);
            let words = named_in_full(&words.ability(ability));
            let span = span_of(ability);
            let is_keyword = matches!(ability, AbilityDef::Keyword(_));
            let goes_without_saying = match ability {
                AbilityDef::Activated(a) => a.intrinsic,
                AbilityDef::Static(s) => matches!(
                    &s.static_def.body,
                    StaticBody::Continuous {
                        modifier: LayerMod::GrantAbility { .. },
                        ..
                    }
                ),
                _ => false,
            };
            out.push(Said {
                face,
                span,
                words,
                is_keyword,
                goes_without_saying,
            });
        }
    }
    out
}

/// What an Aura or an Equipment calls what it's attached to.
fn host(db: &CardDatabase, face: &magic_ir::FaceDef) -> String {
    let is = |name| {
        db.subtype_id(name)
            .is_some_and(|t| face.characteristics.subtypes.contains(&t))
    };
    if is("Equipment") {
        return "equipped creature".into();
    }
    if is("Fortification") {
        return "fortified land".into();
    }
    let enchants = face.abilities.iter().find_map(|a| match a {
        AbilityDef::Keyword(k) => k.keyword.enchant_filter.as_deref(),
        _ => None,
    });
    let what = enchants.map(|f| things::types(f.types_any | f.types_all));
    match what.as_deref() {
        Some([one]) => format!("enchanted {one}"),
        // "Enchant Swamp".
        Some([]) if enchants.is_some_and(|f| !f.subtypes_any.is_empty()) => "enchanted land".into(),
        Some(_) => "enchanted permanent".into(),
        None => "enchanted creature".into(),
    }
}

fn span_of(ability: &AbilityDef) -> Span {
    match ability {
        AbilityDef::Keyword(a) => a.span,
        AbilityDef::Spell(a) => a.span,
        AbilityDef::Activated(a) => a.span,
        AbilityDef::Triggered(a) => a.span,
        AbilityDef::Static(a) => a.span,
        AbilityDef::Replacement(a) => a.span,
        AbilityDef::Unsupported(a) => a.span,
    }
}

/// What has been mentioned while one ability is written down.
struct Words<'a> {
    db: &'a CardDatabase,
    targets: RefCell<Vec<TargetSpec>>,
    /// Which targets were named in full already.
    aimed: Cell<u32>,
    /// What a step called something, and what that was.
    bound: RefCell<Vec<(String, String)>>,
    /// What the event is about.
    event: RefCell<String>,
    /// "Enchanted creature", "equipped creature".
    host: String,
    /// An ability in quotes can give another one in quotes.
    depth: u8,
}

impl<'a> Words<'a> {
    fn new(db: &'a CardDatabase) -> Self {
        Self {
            db,
            targets: RefCell::default(),
            aimed: Cell::new(0),
            bound: RefCell::default(),
            event: RefCell::default(),
            host: "enchanted creature".into(),
            depth: 0,
        }
    }

    fn ability(&self, ability: &AbilityDef) -> String {
        match ability {
            AbilityDef::Keyword(a) => self.keyword(&a.keyword),
            AbilityDef::Spell(a) => self.spell(a),
            AbilityDef::Activated(a) => self.activated(a),
            AbilityDef::Triggered(a) => self.triggered(a),
            AbilityDef::Static(a) => self.always(&a.static_def),
            AbilityDef::Replacement(a) => self.replacement(&a.replacement),
            AbilityDef::Unsupported(a) => format!("⟦not compiled: {}⟧", a.text),
        }
    }

    fn aim(&self, targets: &[TargetSpec]) {
        *self.targets.borrow_mut() = targets.to_vec();
        self.aimed.set(0);
    }

    /// Targets that no sentence named: they're chosen, and nothing happens to them.
    fn left_over_targets(&self) -> String {
        let n = self.targets.borrow().len();
        let unsaid = (0..n).filter(|i| self.aimed.get() & (1 << i) == 0);
        let unsaid: Vec<String> = unsaid.map(|i| self.target(i as u16)).collect();
        match unsaid.is_empty() {
            true => String::new(),
            false => format!(" ⟨also chosen: {}⟩", unsaid.join(", ")),
        }
    }

    fn spell(&self, a: &SpellAbility) -> String {
        self.aim(&a.targets);
        let mut out = Vec::new();
        for cost in &a.additional_costs {
            let cost = self.cost(cost);
            out.push(format!("as an additional cost to cast ~, {cost}."));
        }
        if !a.cast_restrictions.is_empty() {
            let when: Vec<_> = a.cast_restrictions.iter().map(name_of).collect();
            out.push(format!("cast ~ only {}.", when.join(" and ")));
        }
        if let Some(c) = &a.cast_condition {
            out.push(format!("cast ~ only if {}.", self.condition(c)));
        }
        if a.x_cant_be_zero {
            out.push("X can't be 0.".into());
        }
        out.push(self.does_it(&a.effect, a.modal.as_ref()));
        out.retain(|s| !s.is_empty());
        out.join(" ") + &self.left_over_targets()
    }

    fn activated(&self, a: &ActivatedAbility) -> String {
        self.aim(&a.targets);
        let what = self.does_it(&a.effect, a.modal.as_ref()) + &self.left_over_targets();
        let cost: Vec<_> = a.cost.iter().map(|c| self.cost(c)).collect();
        let mut out = format!("{}: {what}", cost.join(", "));
        if let Some(k) = a.cost_keyword {
            out = format!("({}) {out}", self.keyword_name(k));
        }
        let loyalty = |c: &magic_ir::CostDef| matches!(c, magic_ir::CostDef::Loyalty { .. });
        if a.timing == Timing::Sorcery && !a.cost.iter().any(loyalty) {
            out += " activate only as a sorcery.";
        }
        let mut only = String::new();
        for when in &a.activation_restrictions {
            only += &format!(" activate only {}.", name_of(when));
        }
        if let Some(c) = &a.activation_condition {
            only += &format!(" activate only if {}.", self.condition(c));
        }
        // "Boast", "Level 2" say that by themselves.
        let level =
            |s: &magic_ir::EffectStep| matches!(s.op, magic_ir::EffectOp::SetClassLevel { .. });
        out += &match a.cost_keyword.is_some() || a.effect.iter().any(level) {
            true if !only.is_empty() => format!(" ⟨{}⟩", only.trim()),
            _ => only,
        };
        match a.activator_who {
            None | Some(magic_ir::ActivatorWho::You) => {}
            Some(magic_ir::ActivatorWho::Any) => out += " any player may activate this ability.",
            Some(magic_ir::ActivatorWho::Opponent) => {
                out += " only your opponents may activate this ability.";
            }
        }
        if a.x_cant_be_zero {
            out += " X can't be 0.";
        }
        if let Some(less) = &a.activation_cost_reduction {
            out += &format!(" this ability costs {}", self.delta(&less.delta));
            if let Some(c) = &less.condition {
                out += &format!(" if {}", self.condition(c));
            }
            out += ".";
        }
        let there = ZoneMask::BATTLEFIELD;
        if a.activation_zones != there && !a.activation_zones.is_empty() {
            out += &format!(" ⟨works in {}⟩", things::zones(a.activation_zones));
        }
        if a.is_mana {
            out += " ⟨mana ability⟩";
        }
        const SAID: &str = "id cost targets effect modal timing is_mana activation_restrictions \
            activation_condition activator_who x_cant_be_zero \
            activation_cost_reduction activation_zones cost_keyword intrinsic";
        out + &rest(a, SAID)
    }

    fn triggered(&self, a: &TriggeredAbility) -> String {
        self.aim(&a.targets);
        let when = self.trigger(&a.trigger);
        let mut out = format!("{when}, ");
        if let Some(c) = &a.condition {
            out += &format!("if {}, ", self.condition(c));
        }
        if let Some(c) = &a.grant_condition {
            out += &format!("⟨only while {}⟩ ", self.condition(c));
        }
        out += &self.does_it(&a.effect, a.modal.as_ref());
        out + &self.left_over_targets() + &self.trigger_limits(&a.trigger)
    }

    /// What a spell or an ability does: its steps, or the choice between several of them.
    fn does_it(&self, steps: &[magic_ir::EffectStep], modal: Option<&ModalDef>) -> String {
        let mut out = self.steps(steps);
        if let Some(m) = modal {
            let choice = self.modal(m);
            out = [out, choice].join(" ").trim().to_string();
        }
        out
    }

    fn modal(&self, m: &ModalDef) -> String {
        let mut out = self.steps(&m.prefix_effect);
        let many = m.modes.len();
        let (min, max) = (usize::from(m.min), usize::from(m.max));
        let how_many = match (min, max) {
            (1, 1) => "one".into(),
            (1, 2) if many == 2 => "one or both".into(),
            (1, n) if n >= many => "one or more".into(),
            (0, n) => format!("up to {n}"),
            (a, b) if a == b => a.to_string(),
            (a, b) => format!("{a} to {b}"),
        };
        out += &format!(" choose {how_many}");
        if m.up_to && min != 0 {
            out += " ⟨up to⟩";
        }
        if m.random_mode {
            out += " at random";
        }
        if m.allow_repeat {
            out += ". you may choose the same mode more than once";
        }
        if m.once_per_turn_unique {
            out += " that hasn't been chosen this turn";
        }
        if m.unchosen_permanent {
            out += " that hasn't been chosen";
        }
        if let Some(n) = &m.dynamic_max {
            out += &format!(", at most {}", self.amount(n));
        }
        if let Some(c) = &m.conditional_choose_all {
            out += &format!(". if {}, choose all instead", self.condition(c));
        }
        if let Some(r) = &m.conditional_choose_range {
            let c = self.condition(&r.condition);
            out += &format!(". if {c}, choose {} to {} instead", r.min, r.max);
        }
        let mut modes = Vec::new();
        for (i, mode) in m.modes.iter().enumerate() {
            self.aim(&mode.targets);
            let price = m.per_mode_costs.get(i).filter(|c| !c.is_empty());
            let price = price.map(|c| {
                let c: Vec<_> = c.iter().map(|c| self.cost(c)).collect();
                format!("{} — ", c.join(", "))
            });
            let does = self.steps(&mode.effect) + &self.left_over_targets();
            modes.push(format!(" • {}{does}", price.unwrap_or_default()));
        }
        self.aim(&[]);
        out += &format!(" —{}", modes.concat());
        out += &self.steps(&m.suffix_effect);
        const SAID: &str = "min max up_to allow_repeat once_per_turn_unique unchosen_permanent \
            random_mode dynamic_max conditional_choose_all \
            conditional_choose_range modes per_mode_costs prefix_effect \
            suffix_effect";
        out.trim().to_string() + &rest(m, SAID)
    }

    fn keyword(&self, k: &KeywordDef) -> String {
        let mut out = self.keyword_name(k.keyword);
        if let Some(n) = k.n {
            out += &format!(" {n}");
        }
        if let Some(p) = k.param.as_ref().filter(|_| k.whole_price().is_empty()) {
            out += &format!(" {p}");
        }
        let filters = [
            &k.equip_filter,
            &k.enchant_filter,
            &k.affinity_filter,
            &k.cycling_filter,
            &k.emerge_filter,
            &k.champion_filter,
            &k.devour_filter,
            &k.splice_filter,
            &k.landwalk_filter,
        ];
        for f in filters.into_iter().flatten() {
            out += &format!(" {}", self.kind(f, false));
        }
        if let Some(p) = &k.enchant_player {
            out += &format!(" {}", self.players(p));
        }
        let price: Vec<_> = k.whole_price().iter().map(|c| self.cost(c)).collect();
        if !price.is_empty() {
            out += &format!(" {}", price.join(", "));
        }
        // The first one is the price above.
        for extra in k.kicker_costs.iter().skip(1) {
            let cost: Vec<_> = extra.cost_defs.iter().map(|c| self.cost(c)).collect();
            out += &format!(" and/or {}", cost.join(", "));
        }
        if let Some(n) = &k.dynamic_amount {
            out += &format!(", where X is {}", self.amount(n));
        }
        if !k.craft_materials.is_empty() {
            let with = k.craft_materials.iter().map(|f| self.kind(f, false));
            out += &format!(" with {}", with.collect::<Vec<_>>().join(" and "));
        }
        if let Some(less) = &k.equip_cost_reduction {
            out += &format!(". costs {}", self.delta(&less.delta));
            if let Some(c) = &less.condition {
                out += &format!(" if {}", self.condition(c));
            }
        }
        const SAID: &str = "keyword n param equip_filter enchant_filter affinity_filter \
            cycling_filter cycling_desc emerge_filter champion_filter \
            devour_filter splice_filter landwalk_filter enchant_player cost \
            cost_defs kicker_costs dynamic_amount craft_materials \
            equip_cost_reduction backup_ability_start_index";
        out + &rest(k, SAID)
    }

    /// What stands in quotes, from what it was compiled to.
    fn quoted(&self, texts: &[String]) -> String {
        let mut out = Vec::new();
        for text in texts {
            let known = self
                .db
                .quoted
                .abilities
                .get(text)
                .filter(|_| self.depth < 2);
            let Some(abilities) = known else {
                out.push(format!("⟦\"{text}\"⟧"));
                continue;
            };
            for ability in abilities {
                let mut inside = Words::new(self.db);
                inside.depth = self.depth + 1;
                out.push(format!("\"{}\"", inside.ability(ability)));
            }
        }
        out.join(" and ")
    }
}

/// A target is described where it's first mentioned. The order it was looked at in isn't always the
/// order of the sentence.
fn named_in_full(said: &str) -> String {
    const AGAIN: &str = "that one⟨";
    let mut out = String::new();
    let mut left = said;
    while let Some(at) = left.find(AGAIN) {
        let (before, after) = left.split_at(at);
        out += before;
        let note = &after[AGAIN.len()..];
        let mut depth = 1;
        let end = note.char_indices().find(|(_, c)| {
            depth += match c {
                '⟨' => 1,
                '⟩' => -1,
                _ => 0,
            };
            depth == 0
        });
        let Some((end, _)) = end else {
            out += after;
            return out;
        };
        let what = &note[..end];
        let bare = lost::without_notes(what);
        match lost::without_notes(&out).contains(&bare) {
            true => out += &format!("{AGAIN}{what}⟩"),
            false => out += what,
        }
        left = &note[end + '⟩'.len_utf8()..];
    }
    out + left
}

/// "camelCase" as words.
fn name_of<T: Serialize>(what: &T) -> String {
    let name = match serde_json::to_value(what) {
        Ok(Value::String(s)) => s,
        Ok(Value::Object(o)) => o.keys().next().cloned().unwrap_or_default(),
        _ => String::new(),
    };
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() || c == '_' {
            out.push(' ');
        }
        if c != '_' {
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

/// Only what is set.
fn only_set(v: Value) -> Option<Value> {
    match v {
        Value::Null | Value::Bool(false) => None,
        Value::Number(n) if n.as_f64() == Some(0.0) => None,
        Value::String(s) if s.is_empty() => None,
        Value::Array(a) => {
            let a: Vec<Value> = a.into_iter().filter_map(only_set).collect();
            (!a.is_empty()).then_some(Value::Array(a))
        }
        Value::Object(o) => {
            let echoes = ["span", "text", "id"];
            let set = o.into_iter().filter(|(k, _)| !echoes.contains(&&**k));
            let set: serde_json::Map<_, _> = set
                .filter_map(|(k, v)| match (&*k, v) {
                    ("n", v) => Some((k, v)),
                    (_, v) => only_set(v).map(|v| (k, v)),
                })
                .collect();
            (!set.is_empty()).then_some(Value::Object(set))
        }
        v => Some(v),
    }
}

/// Whatever else is set on it, besides the fields that `said` names.
fn rest<T: Serialize>(what: &T, said: &str) -> String {
    let Ok(Value::Object(mut fields)) = serde_json::to_value(what) else {
        return String::new();
    };
    fields.retain(|k, _| !said.split_whitespace().any(|s| s == k));
    let Some(Value::Object(left)) = only_set(Value::Object(fields)) else {
        return String::new();
    };
    let left: Vec<String> = left.iter().map(|(k, v)| format!("{k}: {v}")).collect();
    format!(" ⟦{}⟧", left.join(", ").replace('"', ""))
}

/// The same for one kind of an enum.
fn rest_of<T: Serialize>(what: &T, said: &str) -> String {
    match serde_json::to_value(what) {
        Ok(Value::Object(o)) => o
            .into_iter()
            .next()
            .map_or(String::new(), |(_, v)| rest(&v, said)),
        _ => String::new(),
    }
}

/// Its name and everything that's set on it.
fn raw<T: Serialize>(what: &T) -> String {
    format!("⟦{}⟧{}", name_of(what), rest_of(what, ""))
}
