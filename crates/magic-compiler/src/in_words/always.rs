//! What is always so, and what happens instead of something else.

use magic_ir::{
    AbilityGrantSource, Affected, CombatRuleSpec, DamageModMode, DamageModTarget, EtbChoiceSpec,
    LayerMod, MultiplierTarget, ReplacementDef, ReplacementWith, RestrictionKind, RuleMod,
    SlotMode, SpellOrAbilityFilter, StaticBody, StaticDef, Zone, ZoneChangeMod,
};

use super::costs::mana;
use super::effects::gets;
use super::things::{a, colors, list, name_to_choose, relative, supertypes, types, zone, zones};
use super::{Words, name_of, raw, rest, rest_of};

/// "If a creature dying causes".
fn b_cause(words: &Words<'_>, b: &StaticBody) -> String {
    let StaticBody::Multiplier {
        cause, cause_or, ..
    } = b
    else {
        return String::new();
    };
    let all = cause.iter().chain(cause_or);
    let all: Vec<_> = all
        .map(|p| words.pattern(p).replacen("whenever ", "", 1))
        .collect();
    if all.is_empty() {
        return String::new();
    }
    format!("if {} causes it, ", all.join(" or "))
}

impl Words<'_> {
    pub(super) fn affected(&self, x: &Affected) -> String {
        match x {
            Affected::SelfObj => "~".into(),
            Affected::AttachedTo => self.host.clone(),
            Affected::Filter { filter } => format!("all {}", self.kind(filter, true)),
        }
    }

    pub(super) fn always(&self, s: &StaticDef) -> String {
        let says = self.body(&s.body);
        match &s.condition {
            None => format!("{says}."),
            Some(c) => format!("as long as {}, {says}.", self.condition(c)),
        }
    }

    pub(super) fn body(&self, b: &StaticBody) -> String {
        let extra = |said: &str| rest_of(b, said);
        let mark = |on: bool, words: &str| if on { words.to_string() } else { String::new() };
        match b {
            StaticBody::Continuous {
                affected,
                modifier,
                active_in_zone,
                ..
            } => {
                let it = self.affected(affected);
                let z = active_in_zone.filter(|z| *z != Zone::Battlefield);
                let z = z.map(|z| format!(" ⟨works in {}⟩", zone(z)));
                self.modifier(&it, modifier) + &z.unwrap_or_default()
            }
            StaticBody::CostModifier {
                affects,
                delta,
                who,
                active_zones,
                ..
            } => {
                let what = match affects {
                    SpellOrAbilityFilter::SelfObj => "~".into(),
                    SpellOrAbilityFilter::Spell {
                        filter,
                        alt_cost_keyword,
                    } => {
                        let by = alt_cost_keyword.map_or(String::new(), |k| {
                            format!(" ⟨cast with {}⟩", self.keyword_name(k))
                        });
                        {
                            let what = self.kind_of(filter, true, "spell");
                            format!("{what} {} cast{by}", self.players(who))
                        }
                    }
                    SpellOrAbilityFilter::Ability {
                        keyword,
                        filter,
                        targets_self,
                        targets_attached,
                        targets_filter,
                        ..
                    } => {
                        let k = keyword
                            .map(|k| self.keyword_name(k) + " ")
                            .unwrap_or_default();
                        let of = filter
                            .as_ref()
                            .map(|f| format!(" of {}", self.kind(f, true)));
                        let who = self.players(who);
                        let at = match targets_filter {
                            Some(f) => format!(" that target {}", self.kind(f, false)),
                            None if *targets_self => " that target ~".into(),
                            None if *targets_attached => {
                                " that target what it's attached to".into()
                            }
                            None => String::new(),
                        };
                        let read = "keyword filter targets_self targets_attached targets_filter";
                        format!(
                            "{k}abilities{} ⟨{who} activate⟩{at}",
                            of.unwrap_or_default()
                        ) + &rest_of(affects, read)
                    }
                };
                let free = delta.mode == magic_ir::CostDeltaMode::SetZero;
                if free && matches!(affects, SpellOrAbilityFilter::SelfObj) {
                    return "you may cast ~ without paying its mana cost".into();
                }
                let own = matches!(affects, SpellOrAbilityFilter::SelfObj);
                if own && *active_zones == magic_ir::ZoneMask::GRAVEYARD {
                    let price = self.delta(delta);
                    return format!("{what} costs {price} when it's cast from a graveyard");
                }
                format!("{what} costs {}", self.delta(delta)) + &extra("affects delta who")
            }
            StaticBody::RuleModifier { rule, who } => {
                format!("{}: {}", self.players(who), self.rule(rule))
            }
            StaticBody::Restriction {
                affected,
                restriction,
            } => {
                let it = self.affected(affected);
                let what = match restriction {
                    RestrictionKind::CantAttack => "can't attack",
                    RestrictionKind::CantBlock => "can't block",
                    RestrictionKind::CantAttackOrBlock => "can't attack or block",
                    RestrictionKind::CantBeBlocked => "can't be blocked",
                    RestrictionKind::AttacksEachCombat => "attacks each combat if able",
                    RestrictionKind::BlocksEachCombat => "blocks each combat if able",
                    RestrictionKind::AttacksOrBlocksEachCombat => {
                        "attacks or blocks each combat if able"
                    }
                    RestrictionKind::CantAttackYou => "can't attack you",
                    RestrictionKind::CantAttackYouOrPlaneswalkers => {
                        "can't attack you or planeswalkers you control"
                    }
                    RestrictionKind::CantBeCountered => "can't be countered",
                    RestrictionKind::DoesntUntap => {
                        "doesn't untap during its controller's untap step"
                    }
                    RestrictionKind::CantCrewVehicles => "can't crew Vehicles",
                    RestrictionKind::CantHaveCounters => "can't have counters put on it",
                    RestrictionKind::CantBeCopied => "can't be copied",
                    RestrictionKind::CantBeSacrificed => "can't be sacrificed",
                };
                format!("{it} {what}")
            }
            StaticBody::Multiplier {
                what,
                factor,
                delta,
                filter,
                counter,
                on_players,
                who_places,
                ..
            } => {
                let what = match what {
                    MultiplierTarget::Counters => "counters",
                    MultiplierTarget::Tokens => "tokens",
                    MultiplierTarget::Triggers => "triggers",
                };
                let kind = counter
                    .map(|c| self.counter_name(c) + " ")
                    .unwrap_or_default();
                let on = filter
                    .as_ref()
                    .map(|f| format!(" for {}", a(&self.kind_of(f, false, "permanent"))));
                let by = b_cause(self, b);
                if matches!(
                    b,
                    StaticBody::Multiplier {
                        what: MultiplierTarget::Triggers,
                        ..
                    }
                ) {
                    return format!(
                        "{by}a triggered ability{} triggers an additional time",
                        on.unwrap_or_default().replace(" for ", " of ")
                    ) + &extra("what factor delta filter counter cause cause_or");
                }
                let many = match delta {
                    0 if *factor == 2.0 => "twice as many".into(),
                    0 => format!("{factor} times as many"),
                    d => format!("{factor} times as many and {d} more"),
                };
                let players = on_players.map(|p| match p {
                    magic_ir::RelativeControl::You => " for you",
                    _ => " for players",
                });
                let by = who_places.map(|p| format!("when {} puts them there, ", relative(p)));
                let on = on.unwrap_or_default() + players.unwrap_or_default();
                format!("{}{many} {kind}{what}{on}", by.unwrap_or_default())
                    + &extra("what factor delta filter counter on_players who_places")
            }
            StaticBody::PregameBeginOnBattlefield {
                with_counter,
                exile_a_card,
            } => {
                let with = with_counter.map_or(String::new(), |c| {
                    format!(" with a {} counter on it", self.counter_name(c))
                });
                let then = match exile_a_card {
                    true => ", and exile a card from your hand if you do",
                    false => "",
                };
                format!(
                    "if ~ is in your opening hand, you may begin the game with it on the battlefield{with}{then}"
                )
            }
            StaticBody::CombatRule { affected, rule } => {
                self.combat(&self.affected(affected), rule)
            }
            StaticBody::CantActivateAbilities {
                affected,
                allow_mana_abilities,
            } => {
                let but = mark(*allow_mana_abilities, " unless they're mana abilities");
                format!(
                    "activated abilities of {} can't be activated{but}",
                    self.affected(affected)
                )
            }
            StaticBody::TopOfLibraryVisibility {
                reveal_to_all,
                all_players,
            } => {
                let who = if *all_players { "each player" } else { "you" };
                match reveal_to_all {
                    true => format!("{who} plays with the top card of their library revealed"),
                    false => format!("{who} may look at the top card of your library any time"),
                }
            }
            StaticBody::ZonePlayPermission {
                zone: z,
                allow_lands,
                allow_spells,
                spell_filter,
                self_only,
                during_your_turn_only,
                slot_mode,
                exile_if_put_into_graveyard,
                exiled_with_self,
                spend_mana_as_any_color,
                alt_cost_defs,
                grant_flash,
                enters_tapped,
                enters_with,
                ..
            } => {
                let what = match (self_only, allow_lands, allow_spells) {
                    (true, ..) => "~".to_string(),
                    (_, true, true) => "lands and cast spells".into(),
                    (_, true, false) => "lands".into(),
                    _ => "spells".into(),
                };
                let play = if *allow_lands { "play" } else { "cast" };
                let kind = spell_filter
                    .as_ref()
                    .map(|f| format!(" ⟨{}⟩", self.kind(f, true)));
                let from = match z {
                    Zone::Library => "from the top of your library".into(),
                    z => format!("from your {}", zone(*z)),
                };
                let mut out = format!("you may {play} {what}{} {from}", kind.unwrap_or_default());
                out += &mark(*exiled_with_self, " ⟨exiled with ~⟩");
                out += &mark(*during_your_turn_only, " during your turn");
                out += match slot_mode {
                    None | Some(SlotMode::Unlimited) => "",
                    Some(SlotMode::OncePerTurn) => " once each turn",
                    Some(SlotMode::PerPermanentType) => " ⟨one of each permanent type each turn⟩",
                };
                if !alt_cost_defs.is_empty() {
                    out += &format!(" by paying {}", self.costs(alt_cost_defs));
                }
                out += &mark(
                    *spend_mana_as_any_color,
                    ", and mana of any type can be spent",
                );
                out += &mark(*grant_flash, " as though it had flash");
                out += &mark(*enters_tapped, " and it enters tapped");
                let gone = ". if it would be put into a graveyard, exile it instead";
                out += &mark(*exile_if_put_into_graveyard, gone);
                for w in enters_with {
                    out += &format!(". it enters {}", self.with_counters(w));
                }
                out + &extra(
                    "zone allow_lands allow_spells spell_filter self_only \
            during_your_turn_only slot_mode exile_if_put_into_graveyard \
            exiled_with_self spend_mana_as_any_color alt_cost_defs grant_flash enters_with \
            enters_tapped",
                )
            }
            StaticBody::AdditionalCastCost { costs } => {
                format!("as an additional cost to cast ~, {}", self.costs(costs))
            }
            StaticBody::ExtraPrice {
                price,
                often,
                of_spells,
                its_mana_cost,
                ..
            } => {
                let what = of_spells.as_ref().map_or("~".into(), |f| {
                    format!("{} you cast", self.kind_of(f, true, "spell"))
                });
                let mut costs = Vec::new();
                if !price.is_empty() {
                    costs.push(self.costs(price));
                }
                if *its_mana_cost {
                    costs.push("pay its mana cost".into());
                }
                let often = mark(*often, " any number of times");
                let costs = costs.join(" and ");
                format!("as an additional cost to cast {what}, you may {costs}{often}")
            }
            StaticBody::CardsHave { filter, given } => {
                let what = self.kind_of(filter, true, "card");
                format!("{what} have {}", self.given(given))
            }
            StaticBody::AltCastPermission {
                mana_cost,
                use_printed_mana_cost,
                cost_defs,
                affected,
                allowed_zones,
                once_each_turn,
                during_your_turn_only,
                grant_flash,
                pay_life_equal_to_mv,
                ..
            } => {
                let it = self.affected(affected);
                let mut price = Vec::new();
                if !use_printed_mana_cost && (cost_defs.is_empty() || mana(mana_cost) != "{0}") {
                    price.push(match mana(mana_cost).as_str() {
                        "{0}" => "nothing".into(),
                        m => format!("pay {m}"),
                    });
                }
                price.extend(cost_defs.iter().map(|c| self.cost(c)));
                let mut out = match price.is_empty() {
                    true => format!("you may cast {it}"),
                    false => format!(
                        "you may {} rather than pay the mana cost of {it}",
                        price.join(" and ")
                    ),
                };
                let z = *allowed_zones;
                if !z.is_empty() && z != magic_ir::ZoneMask::HAND {
                    out += &format!(" from {}", zones(z));
                }
                out += &mark(*pay_life_equal_to_mv, ", with life equal to its mana value");
                out += &mark(*once_each_turn, " once each turn");
                out += &mark(*during_your_turn_only, " during your turn");
                out += &mark(*grant_flash, " as though it had flash");
                out + &extra(
                    "mana_cost use_printed_mana_cost cost_defs affected allowed_zones \
            once_each_turn during_your_turn_only grant_flash \
            pay_life_equal_to_mv",
                )
            }
            StaticBody::MayChooseNotToUntap { affected } => {
                let it = self.affected(affected);
                format!("you may choose not to untap {it} during your untap step")
            }
            StaticBody::AssignCombatDamageByToughness { affected } => {
                let it = self.affected(affected);
                format!("{it} assigns combat damage equal to its toughness rather than its power")
            }
            StaticBody::CommanderDesignation => "~ can be your commander".into(),
            StaticBody::DeckCopyLimit { limit } => {
                let n = limit.map_or("any number of".into(), |n| format!("up to {n}"));
                format!("a deck can have {n} cards named ~")
            }
            StaticBody::StaticDamagePrevention {
                damage,
                much,
                then,
                phantom_counter_removal,
                instead,
            } => {
                let mut out = self.prevented(damage, much, Default::default());
                out = self.done_with(out, instead.as_ref());
                if let Some(one) = phantom_counter_removal {
                    let n = if one.remove_that_many {
                        "that many"
                    } else {
                        "a"
                    };
                    let has = if one.require_counter_present {
                        ", while there is one,"
                    } else {
                        ""
                    };
                    let kind = self.counter_name(one.counter);
                    out += &format!("{has} and remove {n} {kind} counter from ~");
                }
                let said = "damage much then phantom_counter_removal instead";
                out + &extra(said) + &self.after_prevented(then.as_deref())
            }
            StaticBody::LoyaltyActivationsPerTurn { max } => {
                format!("you may activate loyalty abilities {max} times each turn")
            }
            StaticBody::HandVisibility { players } => {
                format!("{} plays with their hand revealed", relative(*players))
            }
            StaticBody::UntapDuringOtherUntapSteps { affected } => {
                let it = self.affected(affected);
                format!("untap {it} during each other player's untap step")
            }
            StaticBody::SpellGrantKeyword {
                filter, keywords, ..
            } => {
                let what = self.kind_of(filter, true, "spell");
                format!("{what} you cast have {}", self.keyword_names(keywords))
                    + &extra("filter keywords")
            }
            StaticBody::CantBeTargetedBy {
                affected,
                source_filter,
                spells_only,
                abilities_only,
                opponent_controller_only,
            } => {
                let by = match (spells_only, abilities_only) {
                    (true, _) => "spells",
                    (_, true) => "abilities",
                    _ => "spells or abilities",
                };
                let of = source_filter
                    .as_ref()
                    .map(|f| format!(" from {}", self.kind(f, true)));
                let whose = mark(*opponent_controller_only, " your opponents control");
                let it = self.affected(affected);
                format!(
                    "{it} can't be the target of {by}{whose}{}",
                    of.unwrap_or_default()
                )
            }
            StaticBody::UnpreventableDamage {
                combat_only,
                source_filter,
            } => {
                let combat = mark(*combat_only, "combat ");
                let by = source_filter
                    .as_ref()
                    .map(|s| format!(" by {}", self.affected(s)));
                format!(
                    "{combat}damage dealt{} can't be prevented",
                    by.unwrap_or_default()
                )
            }
            StaticBody::ActivateAsThoughHaste { filter } => {
                let what = self.kind(filter, true);
                format!("you may activate abilities of {what} as though they had haste")
            }
            StaticBody::OffBattlefieldCharacteristics {
                zones: z,
                filter,
                all_players,
                add_all_creature_types,
                add_chosen_subtype,
                add_types,
                add_subtypes,
                add_chosen_color,
                add_colors,
            } if *z == magic_ir::ZoneMask::ALL & !magic_ir::ZoneMask::BATTLEFIELD => {
                let it = filter
                    .as_ref()
                    .map_or("card".into(), |f| self.kind(f, false));
                let whose = if *all_players { "" } else { " of yours" };
                let mut is = Vec::new();
                if *add_all_creature_types {
                    is.push("every creature type".to_string());
                }
                if *add_chosen_subtype {
                    is.push("the chosen type".into());
                }
                if *add_chosen_color {
                    is.push("the chosen color".into());
                }
                is.extend(add_subtypes.iter().map(|s| self.subtype(*s).to_string()));
                is.extend(types(*add_types).iter().map(ToString::to_string));
                is.extend(colors(*add_colors).iter().map(ToString::to_string));
                let is = is.join(" ");
                format!(
                    "{}{whose} that isn't on the battlefield is also {is}",
                    a(&it)
                )
            }
            StaticBody::CantEnterFromZones {
                filter,
                zones: z,
                who,
            } => {
                let whose = who
                    .map(|w| format!(" ⟨{}⟩", relative(w)))
                    .unwrap_or_default();
                format!(
                    "{} can't enter from {}{whose}",
                    self.kind(filter, true),
                    zones(*z)
                )
            }
            StaticBody::SelfCastRestriction {
                restrictions,
                cast_condition,
                x_cant_be_zero,
            } => {
                let mut only: Vec<_> = restrictions.iter().map(name_of).collect();
                only.extend(
                    cast_condition
                        .as_ref()
                        .map(|c| format!("if {}", self.condition(c))),
                );
                let x = mark(*x_cant_be_zero, " X can't be 0");
                format!("cast ~ only {}{x}", only.join(" and "))
            }
            other => raw(other),
        }
    }

    fn modifier(&self, it: &str, m: &LayerMod) -> String {
        match m {
            LayerMod::SetController { controller } => {
                format!("{} control {it}", self.player(controller))
            }
            LayerMod::Pt { power, toughness } => {
                let size = self.size(Some(power), Some(toughness));
                format!("{} {size}", gets(it, "get"))
            }
            LayerMod::SetBasePt { power, toughness }
                if power == toughness && !matches!(**power, magic_ir::Amount::Const { .. }) =>
            {
                let n = self.amount(power);
                format!("{it}'s power and toughness are each equal to {n}")
            }
            LayerMod::SetBasePt { power, toughness } => {
                let (p, t) = (self.amount(power), self.amount(toughness));
                format!("{} base power and toughness {p}/{t}", gets(it, "have"))
            }
            LayerMod::SetBasePower { power } => format!("{it}'s power is {}", self.amount(power)),
            LayerMod::SetBaseToughness { toughness } => {
                format!("{it}'s toughness is {}", self.amount(toughness))
            }
            LayerMod::AddKeywords { keywords, .. } => {
                format!("{} {}", gets(it, "have"), self.keyword_names(keywords))
                    + &rest_of(m, "keywords")
            }
            LayerMod::RemoveKeywords {
                keywords,
                cant_have_or_gain,
            } => {
                let ever = if *cant_have_or_gain {
                    " and can't have or gain it"
                } else {
                    ""
                };
                format!(
                    "{} {}{ever}",
                    gets(it, "lose"),
                    self.keyword_names(keywords)
                )
            }
            LayerMod::RemoveAllAbilities {
                keep_mana_abilities,
            } => {
                let but = if *keep_mana_abilities {
                    " except mana abilities"
                } else {
                    ""
                };
                format!("{} all abilities{but}", gets(it, "lose"))
            }
            LayerMod::AddTypes { types: t, subtypes } => {
                let mut is: Vec<_> = subtypes.iter().map(|s| self.subtype(*s)).collect();
                is.extend(types(*t));
                format!(
                    "{it} is {} in addition to its other types",
                    a(&is.join(" "))
                )
            }
            LayerMod::SetTypes { types: t, subtypes } => {
                let mut is: Vec<_> = subtypes.iter().map(|s| self.subtype(*s)).collect();
                is.extend(types(*t));
                format!("{it} is {}", a(&is.join(" ")))
            }
            LayerMod::RemoveTypes { types: t } => {
                format!("{it} isn't {}", a(&list(&types(*t), "or")))
            }
            LayerMod::SetSubtypes { subtypes } => {
                let is: Vec<_> = subtypes.iter().map(|s| self.subtype(*s)).collect();
                format!("{it} is {}", a(&is.join(" ")))
            }
            LayerMod::AllCreatureTypes => format!("{it} is every creature type"),
            LayerMod::AddSupertypes { supertypes: s } => {
                format!("{it} is {}", list(&supertypes(*s), "and"))
            }
            LayerMod::AddChosenSubtype => {
                format!("{it} is the chosen type in addition to its other types")
            }
            LayerMod::SetChosenSubtype => format!("{it} is the chosen type"),
            LayerMod::SetColors { colors: c } if c.is_empty() => format!("{it} is colorless"),
            LayerMod::SetColors { colors: c } => format!("{it} is {}", list(&colors(*c), "and")),
            LayerMod::AddColors { colors: c } => {
                format!(
                    "{it} is {} in addition to its other colors",
                    list(&colors(*c), "and")
                )
            }
            LayerMod::SetChosenColor => format!("{it} is the chosen color"),
            LayerMod::AddChosenColor => {
                format!("{it} is the chosen color in addition to its other colors")
            }
            LayerMod::GrantAbility { ability, .. } => {
                let mut inside = Words::new(self.db);
                inside.depth = self.depth + 1;
                format!("{} \"{}\"", gets(it, "have"), inside.ability(ability))
            }
            LayerMod::ProtectionFromChosenColor { .. } => {
                format!("{it} has protection from the chosen color")
            }
            LayerMod::ProtectionFromChosenPlayer => {
                format!("{it} has protection from the chosen player")
            }
            LayerMod::SetName { name } => format!("{it}'s name is {name}"),
            LayerMod::GrantAbilitiesFromObjects {
                from,
                activated_only,
                ..
            } => {
                let of = match from {
                    AbilityGrantSource::ExiledWithSelf { filter } => {
                        format!("{} exiled with ~", self.kind(filter, true))
                    }
                    AbilityGrantSource::Battlefield { filter } => self.kind(filter, true),
                    other => raw(other),
                };
                let which = if *activated_only { "activated " } else { "" };
                format!("{it} has all {which}abilities of {of}")
                    + &rest_of(m, "from activated_only")
            }
            other => format!("{it} {}", raw(other)),
        }
    }

    fn combat(&self, it: &str, r: &CombatRuleSpec) -> String {
        use CombatRuleSpec as R;
        let one = |f| a(&self.kind(f, false));
        match r {
            R::CantBlockExcept { filter } => {
                format!("{it} can block only {}", self.kind(filter, true))
            }
            R::AdditionalBlockCount { count: None } => {
                format!("{it} can block any number of creatures")
            }
            R::AdditionalBlockCount { count: Some(n) } => {
                format!("{it} can block an additional {n} creatures each combat")
            }
            R::AdditionalBlockCountDynamic { amount } => {
                let n = self.amount(amount);
                format!("{it} can block additional creatures each combat: {n}")
            }
            R::CantBeBlockedBy { filter } => {
                format!("{it} can't be blocked by {}", self.kind(filter, true))
            }
            R::CantBeBlockedByPowerLessThanSelf => {
                format!("{it} can't be blocked by creatures with power less than ~'s power")
            }
            R::CantBeBlockedByPowerGreaterThanSelf => {
                format!("{it} can't be blocked by creatures with greater power")
            }
            R::CantBeBlockedExceptBy { filter, or_filter } => {
                let or = or_filter.as_ref();
                let or = or
                    .map(|f| format!(" or {}", self.kind(f, true)))
                    .unwrap_or_default();
                format!(
                    "{it} can't be blocked except by {}{or}",
                    self.kind(filter, true)
                )
            }
            R::MaxBlockers { max } => {
                format!("{it} can't be blocked by more than {max} creatures")
            }
            R::MinBlockers { min } => {
                format!("{it} can't be blocked except by {min} or more creatures")
            }
            R::MustBeBlockedIfAble => format!("{it} must be blocked if able"),
            R::AllAbleBlockers => format!("all creatures able to block {it} do so"),
            R::CantAttackUnlessDefenderControls { filter } => {
                format!(
                    "{it} can't attack unless defending player controls {}",
                    one(filter)
                )
            }
            R::CantAttackIfDefenderControls { filter } => {
                format!(
                    "{it} can't attack if defending player controls {}",
                    one(filter)
                )
            }
            R::CantBeBlockedIfDefenderControls { filter } => {
                let what = one(filter);
                format!("{it} can't be blocked as long as defending player controls {what}")
            }
            R::CantBlockIfYouControl { filter } => {
                format!("{it} can't block if you control {}", one(filter))
            }
            R::CantAttackAlone => format!("{it} can't attack alone"),
            R::CantBlockAlone => format!("{it} can't block alone"),
            R::GlobalMaxAttackers {
                max,
                against_you_only,
            } => {
                let you = if *against_you_only { " you" } else { "" };
                format!("no more than {max} creatures can attack{you} each combat")
            }
            R::GlobalMaxBlockers { max } => {
                format!("no more than {max} creatures can block each combat")
            }
            R::AssignCombatDamageAsThoughUnblocked => {
                format!("{it} may assign its combat damage as though it weren't blocked")
            }
            R::CanAttackDespiteDefender => {
                format!("{it} can attack as though it didn't have defender")
            }
            R::CantBlockFilter { filter } => {
                format!("{it} can't block {}", self.kind(filter, true))
            }
            R::CantBlockPowerGreaterThanSelf => {
                format!("{it} can't block creatures with greater power")
            }
            R::CantBlockPowerLessThanSelf => {
                format!("{it} can't block creatures with power less than ~'s power")
            }
            R::IsGoaded => format!("{it} is goaded"),
            R::IgnoreLandwalk { keyword } => {
                let k = self.keyword_name(*keyword);
                format!("{it} with {k} can be blocked as though they didn't have {k}")
            }
            R::CanAttackAsThoughHaste => format!("{it} can attack as though it had haste"),
            other => format!("{it} {}", raw(other)),
        }
    }

    pub(super) fn rule(&self, r: &RuleMod) -> String {
        let spells = |f: &Option<Box<magic_ir::ObjectFilter>>| {
            f.as_ref().map_or("spells".into(), |f| self.kind(f, true))
        };
        match r {
            RuleMod::NoMaxHandSize => "no maximum hand size".into(),
            RuleMod::VentureOnce => "venture into the dungeon only once each turn".into(),
            RuleMod::OneMoreDie => "one more die, and the lowest roll ignored".into(),
            RuleMod::TwoCoins => "two coins for each, and one of them ignored".into(),
            RuleMod::MaxHandSizeDelta { delta } => {
                format!("maximum hand size changes by {delta:+}")
            }
            RuleMod::SetMaxHandSize { size } => format!("maximum hand size is {size}"),
            RuleMod::CantLose => "can't lose the game".into(),
            RuleMod::OpponentsCantWin => "opponents can't win the game".into(),
            RuleMod::OneSpellPerTurn => "can't cast more than one spell each turn".into(),
            RuleMod::FilteredSpellCapPerTurn { filter, max } => {
                format!("can't cast more than {max} {} each turn", spells(filter))
            }
            RuleMod::CastAsThoughFlash {
                spells: f,
                self_only,
                ..
            } => {
                let what = if *self_only { "~".into() } else { spells(f) };
                format!("may cast {what} as though they had flash")
                    + &rest_of(r, "spells self_only")
            }
            RuleMod::PriceToFight { price } => self.price_to_fight(price),
            RuleMod::PlayerHexproof => "has hexproof".into(),
            RuleMod::PlayerHexproofFrom { colors: from } => {
                format!("has hexproof from {}", list(&colors(*from), "and"))
            }
            RuleMod::LosesTwiceTheLife => {
                "loses twice that much life whenever they would lose life".into()
            }
            RuleMod::PlayerShroud => "has shroud".into(),
            RuleMod::SpellsCantBeCountered { filter } => {
                format!("{} they control can't be countered", spells(filter))
            }
            RuleMod::NextSpell {
                spells: f,
                gets,
                every,
            } => {
                let kind = f.as_ref().map(|f| self.kind(f, *every));
                match (every, kind) {
                    (true, None) => format!("all spells they cast: {}", self.body(gets)),
                    (true, Some(kind)) => format!("all {kind} they cast: {}", self.body(gets)),
                    (false, kind) => {
                        let kind = kind.unwrap_or("spell".into());
                        format!("the next {kind} they cast: {}", self.body(gets))
                    }
                }
            }
            RuleMod::CastOnlySorcerySpeed => {
                "can cast spells only any time they could cast a sorcery".into()
            }
            RuleMod::CastOnlyDuringOwnTurn => "can cast spells only during their own turns".into(),
            RuleMod::OnlyManaAbilities => {
                "can't activate abilities that aren't mana abilities".into()
            }
            RuleMod::CantCastDuringCombat => "can't cast spells during combat".into(),
            RuleMod::CantCastChosenName => "can't cast spells with the chosen name".into(),
            RuleMod::CastOnlyFromHand => {
                "can't cast spells from anywhere other than their hands".into()
            }
            RuleMod::ExtraLandPlays { count } => {
                format!("may play {count} additional lands on each of your turns")
            }
            RuleMod::DamageCantBePrevented => "damage can't be prevented".into(),
            RuleMod::CantGainLife => "can't gain life".into(),
            RuleMod::LifeTotalCantChange => "life total can't change".into(),
            RuleMod::DamageLeavesLife { n } => {
                format!("damage that would leave less than {n} life leaves {n}")
            }
            RuleMod::DontLoseAtZeroOrLessLife => {
                "don't lose the game for having 0 or less life".into()
            }
            RuleMod::SkipDrawStep => "skip your draw step".into(),
            RuleMod::CantDrawExtraCards => "can't draw more than one card each turn".into(),
            RuleMod::CantCastMatchingSpells { filter, from_zones } => {
                let from = match from_zones.is_empty() {
                    true => String::new(),
                    false => format!(" from {}", zones(*from_zones)),
                };
                format!("can't cast {}{from}", spells(filter))
            }
            RuleMod::UntapStepCap { filter, max } => {
                let what = filter
                    .as_ref()
                    .map_or("permanents".into(), |f| self.kind(f, true));
                format!("can't untap more than {max} {what} during their untap steps")
            }
            other => raw(other),
        }
    }

    pub(super) fn replacement(&self, r: &ReplacementDef) -> String {
        let does = match r.replaces.event {
            magic_ir::EventKind::Scry => Some("scry"),
            magic_ir::EventKind::PlayerLostGame => Some("lose the game"),
            _ => None,
        };
        let when = match does {
            Some(does) => format!("if a player would {does}"),
            None => self.pattern(&r.replaces).replacen("whenever ", "if ", 1),
        };
        let only = r.condition.as_ref();
        let only = only
            .map(|c| format!(" and {}", self.condition(c)))
            .unwrap_or_default();
        let who = r
            .who
            .as_ref()
            .map(|p| format!(" ⟨{}⟩", self.players(p)))
            .unwrap_or_default();
        let instead = match &r.with {
            ReplacementWith::Skip => "it doesn't happen".into(),
            ReplacementWith::Execute { steps } => {
                let may = if r.optional { "you may " } else { "" };
                format!("instead {may}{}", self.steps(steps))
            }
            ReplacementWith::CountScale {
                spec: magic_ir::CountScaleSpec { factor, delta },
            } => {
                let times = factor.map_or("that many".into(), |f| format!("{f} times that many"));
                let more = delta.map_or(String::new(), |d| format!(", {d:+}"));
                format!("instead {times}{more}")
            }
            ReplacementWith::ZoneChange { mod_spec } => self.changes(mod_spec),
            ReplacementWith::DamageScale { spec } => {
                let how = match spec.mode {
                    DamageModMode::Double => "it deals double that damage".into(),
                    DamageModMode::Triple => "it deals triple that damage".into(),
                    DamageModMode::Add => {
                        let n = spec.add.as_ref().map_or("?".into(), |n| self.amount(n));
                        format!("it deals that much damage plus {n}")
                    }
                };
                let by = spec.source_filter.as_ref();
                let by = by.map(|s| format!(" ⟨dealt by {}⟩", self.affected(s)));
                let to = match spec.target_filter {
                    DamageModTarget::Any => "",
                    DamageModTarget::Opponent => " to an opponent",
                    DamageModTarget::OpponentOrOpponentPerm => {
                        " to an opponent or a permanent an opponent controls"
                    }
                    DamageModTarget::ChosenPlayer => " to the chosen player",
                };
                format!("{how}{to}{}", by.unwrap_or_default())
                    + &rest(spec, "mode add source_filter target_filter")
            }
            ReplacementWith::LifeGainScale { spec } => {
                let mut out = if spec.double {
                    "gain twice that much"
                } else {
                    "gain that much"
                }
                .to_string();
                if let Some(n) = &spec.add {
                    out += &format!(" plus {}", self.amount(n));
                }
                out
            }
            other => raw(other),
        };
        let said = matches!(r.with, ReplacementWith::Execute { .. });
        format!("{when}{only}{who}, {instead}.")
            + &rest(
                r,
                if said {
                    "replaces with self_replacement who condition optional"
                } else {
                    "replaces with self_replacement who condition"
                },
            )
    }

    /// "With two additional flying counters on it if …".
    fn price_to_fight(&self, p: &magic_ir::PriceToFight) -> String {
        use magic_ir::WhoIsAttacked as Whom;
        let what = match (p.to_attack, p.to_block) {
            (true, true) => "attack or block",
            (true, false) => "attack",
            _ => "block",
        };
        let whom = match p.whom {
            None => "",
            Some(Whom::You) => " you",
            Some(Whom::YouOrYourPlaneswalkers) => " you or planeswalkers you control",
            Some(Whom::YouOrYourPermanents) => " you or permanents you control",
            Some(Whom::YourPlaneswalkers) => " planeswalkers you control",
        };
        if p.never {
            return format!("{} can't {what}{whom}", self.affected(&p.who));
        }
        let mut pays = Vec::new();
        if let Some(mana) = &p.mana {
            pays.push(mana.to_string());
        }
        if let Some(n) = &p.generic {
            pays.push(format!("{{{}}}", self.amount(n)));
        }
        if p.life > 0 {
            pays.push(format!("{} life", p.life));
        }
        let who = self.affected(&p.who);
        format!(
            "{who} can't {what}{whom} unless their controller pays {} for each",
            pays.join(" and ")
        )
    }

    pub(super) fn with_counters(&self, w: &magic_ir::EntersWith) -> String {
        let kind = self.counter_name(w.counter);
        let (one, many) = (format!("{kind} counter"), format!("{kind} counters"));
        let when = w.when.as_ref();
        let when = when.map_or(String::new(), |when| {
            format!(" if {}", self.condition(when))
        });
        format!(
            "with {} on it{when}",
            self.some(Some(&w.amount), &one, &many)
        )
    }

    fn changes(&self, z: &ZoneChangeMod) -> String {
        let mut out: Vec<String> = Vec::new();
        let with = z.exile_with_counter.map(|c| {
            let kind = self.counter_name(c);
            format!("with a {kind} counter on it")
        });
        let then = (!z.then.is_empty()).then(|| {
            let then = self.steps(&z.then);
            format!(
                "then {}",
                then.trim_start_matches(['.', ' ']).trim_end_matches('.')
            )
        });
        let then = with.into_iter().chain(then);
        if let Some(to) = z.to.filter(|_| !z.shuffle_into_library) {
            out.push(match to {
                Zone::Exile => "exile it instead".into(),
                Zone::Hand => "return it to its owner's hand instead".into(),
                Zone::Library => match z.library {
                    Some(magic_ir::LibraryPosition::Bottom) => {
                        "put it on the bottom of its owner's library instead".into()
                    }
                    _ => "put it on top of its owner's library instead".into(),
                },
                to => format!("put it into {} instead", zone(to)),
            });
        }
        if z.shuffle_into_library {
            out.push("shuffle it into its owner's library instead".into());
        }
        if let Some(tapped) = z.tapped {
            out.push(
                if tapped {
                    "it enters tapped"
                } else {
                    "it enters untapped"
                }
                .into(),
            );
        }
        for (c, n) in z.counters.iter().chain(&z.additional_counters) {
            let kind = self.counter_name(*c);
            let (one, many) = (format!("{kind} counter"), format!("{kind} counters"));
            out.push(format!(
                "it enters with {} on it",
                self.some(Some(n), &one, &many)
            ));
        }
        for w in &z.with {
            out.push(format!("it enters {}", self.with_counters(w)));
        }
        if let Some(c) = &z.copy {
            let may = if c.optional {
                "you may have it enter"
            } else {
                "it enters"
            };
            let mut says = format!("{may} as a copy of {}", a(&self.kind(&c.filter, false)));
            if c.from_graveyards {
                says += " ⟨card in a graveyard⟩";
            }
            if c.tapped_if_copied {
                says += " tapped";
            }
            if let Some(m) = &c.modifications {
                says += &self.except(m);
            }
            out.push(says);
        }
        for c in &z.etb_choices {
            out.push(match c {
                EtbChoiceSpec::SubType { scope } => format!("choose a {} type", name_of(scope)),
                EtbChoiceSpec::Color { exclude: None } => "choose a color".into(),
                EtbChoiceSpec::Color { exclude: Some(c) } => {
                    format!("choose a color other than {{{c:?}}}")
                }
                EtbChoiceSpec::Player {
                    opponent_only: true,
                } => "choose an opponent".into(),
                EtbChoiceSpec::Player { .. } => "choose a player".into(),
                EtbChoiceSpec::CardName {
                    of,
                    look_at_opponent_hand,
                } => {
                    let name = name_to_choose(*of);
                    match look_at_opponent_hand {
                        true => format!("look at that player's hand, then choose {name}"),
                        false => format!("choose {name}"),
                    }
                }
                EtbChoiceSpec::AnchorWord { words } => format!("choose {}", words.join(" or ")),
                EtbChoiceSpec::Counter { options } => {
                    let all = options.iter().map(|c| self.counter_name(*c));
                    let all: Vec<_> = all.collect();
                    format!("it enters with a {} counter on it", all.join(" or a "))
                }
                other => format!("choose {}", raw(other)),
            });
        }
        if let Some(n) = z.pay_life_or_enter_tapped {
            out.push(format!(
                "you may pay {n} life. if you don't, it enters tapped"
            ));
        }
        if let Some(f) = &z.reveal_from_hand_or_enter_tapped {
            let what = a(&self.kind(f, false));
            out.push(format!(
                "you may reveal {what} from your hand. if you don't, it enters tapped"
            ));
        }
        if let Some(price) = &z.only_for {
            let may = if price.optional { "you may " } else { "" };
            let does = if price.discard {
                "discard"
            } else {
                "sacrifice"
            };
            let what = match price.count {
                1 => a(&self.kind(&price.filter, false)),
                n => format!("{n} {}", self.kind(&price.filter, true)),
            };
            out.push(format!(
                "{may}{does} {what}. if you don't, it's put into its owner's graveyard instead"
            ));
        }
        if let Some(f) = &z.reveal_unless_controls {
            out.push(format!(
                "⟨not needed if you control {}⟩",
                a(&self.kind(f, false))
            ));
        }
        out.extend(then);
        out.join(", ")
            + &rest(
                z,
                "then exile_with_counter linked to library shuffle_into_library tapped counters additional_counters \
            with copy etb_choices pay_life_or_enter_tapped \
            reveal_from_hand_or_enter_tapped reveal_unless_controls only_for",
            )
    }
}
