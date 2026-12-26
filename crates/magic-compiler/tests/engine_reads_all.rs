//! What the compiler can write down, the engine has to read. This looks through the source of both
//! for parts of the card language (an enum's variants, and every field) that no code in the engine
//! ever looks at. A card that uses one can't work, whatever its tests say.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use syn::visit::{self, Visit};

/// "EffectOp::Grant" to its fields, "TokenSpec" to its fields.
type Shapes = BTreeMap<String, BTreeSet<String>>;

#[derive(Default)]
struct Language {
    /// As in the source, to its name in the serialized form.
    variants: BTreeMap<String, String>,
    fields: Shapes,
}

/// `#[serde(rename = "..")]`, or what `rename_all = "camelCase"` makes of it.
fn serialized(e: &syn::ItemEnum, v: &syn::Variant) -> String {
    let said = |attrs: &[syn::Attribute], key: &str| {
        attrs
            .iter()
            .filter(|a| a.path().is_ident("serde"))
            .find_map(|a| {
                let all = a.meta.require_list().ok()?.tokens.to_string();
                let rest = all.split_once(&format!("{key} = \""))?.1;
                Some(rest.split_once('"')?.0.to_string())
            })
    };
    let name = v.ident.to_string();
    let written =
        said(&v.attrs, "rename").unwrap_or_else(|| match said(&e.attrs, "rename_all").as_deref() {
            Some("camelCase") => name[..1].to_lowercase() + &name[1..],
            Some("snake_case") => {
                let mut out = String::new();
                for (i, c) in name.chars().enumerate() {
                    if c.is_uppercase() && i > 0 {
                        out.push('_');
                    }
                    out.push(c.to_ascii_lowercase());
                }
                out
            }
            None => name.clone(),
            Some(other) => panic!("{}: rename_all = {other}", e.ident),
        });
    format!("{}::{written}", e.ident)
}

#[derive(Default)]
struct Read {
    /// Named in a pattern or a comparison.
    variants: BTreeSet<String>,
    /// Bound in a pattern that names what it takes apart.
    fields: BTreeSet<(String, String)>,
    /// `.name` on something. Of which type, the source doesn't say.
    names: BTreeSet<String>,
    this: Option<String>,
    /// `use CountedThisWayKind as K`
    aliases: BTreeMap<String, String>,
    /// `fn exec_move(_tapped: bool)`: whoever hands it a `tapped` hands it to nobody.
    dropped: BTreeSet<(String, String)>,
    /// What the arm we're in calls, in the function that sends each effect to its code.
    calls: BTreeSet<String>,
    /// The function this is in.
    within: Vec<String>,
}

fn is_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("test")
            || (a.path().is_ident("cfg")
                && a.meta
                    .require_list()
                    .is_ok_and(|l| l.tokens.to_string().contains("test")))
    })
}

fn named(fields: &syn::Fields) -> BTreeSet<String> {
    fields
        .iter()
        .filter_map(|f| f.ident.as_ref().map(ToString::to_string))
        .collect()
}

impl Language {
    fn add(&mut self, file: &syn::File) {
        for item in &file.items {
            match item {
                syn::Item::Enum(e) if !is_test(&e.attrs) => {
                    for v in &e.variants {
                        let name = format!("{}::{}", e.ident, v.ident);
                        self.fields.insert(name.clone(), named(&v.fields));
                        self.variants.insert(name, serialized(e, v));
                    }
                }
                syn::Item::Struct(s) if !is_test(&s.attrs) => {
                    self.fields.insert(s.ident.to_string(), named(&s.fields));
                }
                _ => {}
            }
        }
    }
}

impl Read {
    /// "EffectOp::Grant" or "TokenSpec".
    fn name_of(&self, path: &syn::Path) -> Vec<String> {
        let mut parts: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
        if parts[0] == "Self"
            && let Some(this) = &self.this
        {
            parts[0].clone_from(this);
        }
        if let Some(name) = self.aliases.get(&parts[0]) {
            parts[0].clone_from(name);
        }
        let last = parts.pop().unwrap();
        match parts.pop() {
            Some(of) => vec![format!("{of}::{last}"), last],
            None => vec![last],
        }
    }
    fn saw(&mut self, path: &syn::Path) {
        for name in self.name_of(path) {
            self.variants.insert(name);
        }
    }
}

fn ignored(p: &syn::Pat) -> bool {
    match p {
        syn::Pat::Wild(_) => true,
        syn::Pat::Ident(i) => i.ident.to_string().starts_with('_'),
        _ => false,
    }
}

/// An arm that does nothing: `=> false`, `=> None`, `=> Ok(Done)`, `=> { note_read(); false }`.
fn does_nothing(e: &syn::Expr) -> bool {
    use syn::Expr;
    match e {
        Expr::Lit(l) => match &l.lit {
            syn::Lit::Bool(b) => !b.value,
            syn::Lit::Int(i) => i.base10_digits() == "0",
            _ => false,
        },
        Expr::Match(m) => does_nothing(&m.expr),
        Expr::Try(t) => does_nothing(&t.expr),
        Expr::Tuple(t) => t.elems.is_empty(),
        Expr::Path(p) => p.path.is_ident("None"),
        Expr::Return(r) => r.expr.as_deref().is_none_or(does_nothing),
        Expr::Continue(_) | Expr::Break(_) => true,
        Expr::Macro(m) => m
            .mac
            .path
            .segments
            .last()
            .is_some_and(|s| s.ident == "unreachable"),
        Expr::Call(c) => {
            let name = match &*c.func {
                Expr::Path(p) => p.path.segments.last().unwrap().ident.to_string(),
                _ => String::new(),
            };
            match name.as_str() {
                "Ok" | "Some" => c.args.iter().all(|a| {
                    does_nothing(a)
                        || matches!(a, Expr::Path(p) if p.path.segments.last().unwrap().ident == "Done")
                }),
                // Asks the players to do it by hand.
                "Err" | "handle_phase2_op" => true,
                "new" | "empty" | "default" => c.args.is_empty(),
                _ => false,
            }
        }
        Expr::Block(b) => {
            let n = b.block.stmts.len();
            b.block.stmts.iter().enumerate().all(|(i, s)| match s {
                syn::Stmt::Expr(e, None) if i + 1 == n => does_nothing(e),
                syn::Stmt::Expr(Expr::MethodCall(m), Some(_)) => m.method == "record_read",
                syn::Stmt::Expr(e @ (Expr::Return(_) | Expr::Continue(_)), _) => does_nothing(e),
                _ => false,
            })
        }
        _ => false,
    }
}

/// Code that only passes things on (which parts of the board does this depend on?) doesn't act.
fn only_passes_on(name: &str) -> bool {
    [
        "dirty",
        "remap",
        "accumulate",
        "reads",
        "depends",
        "op_name",
    ]
    .iter()
    .any(|w| name.contains(w))
}

#[derive(Default)]
struct Calls(BTreeSet<String>);
impl<'a> Visit<'a> for Calls {
    fn visit_expr_call(&mut self, c: &'a syn::ExprCall) {
        if let syn::Expr::Path(p) = &*c.func {
            self.0
                .insert(p.path.segments.last().unwrap().ident.to_string());
        }
        visit::visit_expr_call(self, c);
    }
}

impl<'a> Visit<'a> for Read {
    fn visit_item_mod(&mut self, m: &'a syn::ItemMod) {
        if !is_test(&m.attrs) {
            visit::visit_item_mod(self, m);
        }
    }
    fn visit_item_fn(&mut self, f: &'a syn::ItemFn) {
        if !is_test(&f.attrs) && !only_passes_on(&f.sig.ident.to_string()) {
            self.within.push(f.sig.ident.to_string());
            visit::visit_item_fn(self, f);
            self.within.pop();
        }
    }
    fn visit_impl_item_fn(&mut self, f: &'a syn::ImplItemFn) {
        if !is_test(&f.attrs) && !only_passes_on(&f.sig.ident.to_string()) {
            self.within.push(f.sig.ident.to_string());
            visit::visit_impl_item_fn(self, f);
            self.within.pop();
        }
    }
    fn visit_use_rename(&mut self, u: &'a syn::UseRename) {
        self.aliases
            .insert(u.rename.to_string(), u.ident.to_string());
    }
    fn visit_arm(&mut self, a: &'a syn::Arm) {
        if a.guard.is_none() && does_nothing(&a.body) {
            return;
        }
        let outer = std::mem::take(&mut self.calls);
        if self
            .within
            .last()
            .is_some_and(|w| w == "dispatch_effect_op")
        {
            let mut calls = Calls::default();
            calls.visit_expr(&a.body);
            self.calls = calls.0;
        }
        visit::visit_arm(self, a);
        self.calls = outer;
    }
    fn visit_item_impl(&mut self, i: &'a syn::ItemImpl) {
        if let syn::Type::Path(p) = &*i.self_ty {
            self.this = p.path.segments.last().map(|s| s.ident.to_string());
        }
        visit::visit_item_impl(self, i);
        self.this = None;
    }
    fn visit_pat_struct(&mut self, p: &'a syn::PatStruct) {
        self.saw(&p.path);
        for of in self.name_of(&p.path) {
            for f in &p.fields {
                if !ignored(&f.pat)
                    && let syn::Member::Named(n) = &f.member
                    && !self
                        .calls
                        .iter()
                        .any(|c| self.dropped.contains(&(c.clone(), n.to_string())))
                {
                    self.fields.insert((of.clone(), n.to_string()));
                }
            }
        }
        visit::visit_pat_struct(self, p);
    }
    fn visit_pat_tuple_struct(&mut self, p: &'a syn::PatTupleStruct) {
        self.saw(&p.path);
        visit::visit_pat_tuple_struct(self, p);
    }
    fn visit_pat(&mut self, p: &'a syn::Pat) {
        if let syn::Pat::Path(p) = p {
            self.saw(&p.path);
        }
        visit::visit_pat(self, p);
    }
    fn visit_expr_binary(&mut self, e: &'a syn::ExprBinary) {
        for side in [&*e.left, &*e.right] {
            let mut side = side;
            while let syn::Expr::Reference(r) = side {
                side = &r.expr;
            }
            match side {
                syn::Expr::Path(p) => self.saw(&p.path),
                syn::Expr::Call(c) => {
                    // == Some(Timing::Mana)
                    for a in &c.args {
                        if let syn::Expr::Path(p) = a {
                            self.saw(&p.path);
                        }
                    }
                }
                _ => {}
            }
        }
        visit::visit_expr_binary(self, e);
    }
    fn visit_expr_field(&mut self, e: &'a syn::ExprField) {
        if let syn::Member::Named(n) = &e.member {
            self.names.insert(n.to_string());
        }
        visit::visit_expr_field(self, e);
    }
    fn visit_macro(&mut self, m: &'a syn::Macro) {
        use syn::parse::{ParseStream, Parser};
        if m.path.is_ident("matches") {
            let parts = |input: ParseStream| {
                let e: syn::Expr = input.parse()?;
                input.parse::<syn::Token![,]>()?;
                let p = syn::Pat::parse_multi_with_leading_vert(input)?;
                let guard = if input.parse::<Option<syn::Token![if]>>()?.is_some() {
                    Some(input.parse::<syn::Expr>()?)
                } else {
                    None
                };
                input.parse::<Option<syn::Token![,]>>()?;
                Ok((e, p, guard))
            };
            let (e, p, guard) = parts
                .parse2(m.tokens.clone())
                .expect("a matches! this test can read");
            let (e, p) = (Box::leak(Box::new(e)), Box::leak(Box::new(p)));
            self.visit_expr(e);
            self.visit_pat(p);
            if let Some(g) = guard {
                self.visit_expr(Box::leak(Box::new(g)));
            }
        } else if let Ok(list) =
            syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated
                .parse2(m.tokens.clone())
        {
            // vec![..], format!(..)
            for e in list {
                self.visit_expr(Box::leak(Box::new(e)));
            }
        }
    }
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for f in std::fs::read_dir(dir).unwrap() {
        let f = f.unwrap().path();
        if f.is_dir() {
            sources(&f, out);
        } else if f.extension().is_some_and(|e| e == "rs") {
            out.push(f);
        }
    }
}

fn parsed(krate: &str) -> Vec<syn::File> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join(krate)
        .join("src");
    let mut files = Vec::new();
    sources(&root, &mut files);
    files.sort();
    files
        .iter()
        .map(|f| syn::parse_file(&std::fs::read_to_string(f).unwrap()).unwrap())
        .collect()
}

/// Which of the engine's own events happen at all, and which of them each trigger waits for.
#[derive(Default)]
struct Events {
    sent: BTreeSet<String>,
    /// "EventKind::sagaChapterResolved" to what it's matched against.
    waits_for: BTreeMap<String, BTreeSet<String>>,
    aliases: BTreeMap<String, String>,
    matching: bool,
}

impl Events {
    fn of(&self, path: &syn::Path) -> Option<String> {
        let mut parts = path.segments.iter().rev().map(|s| s.ident.to_string());
        let (last, of) = (parts.next()?, parts.next()?);
        let of = self.aliases.get(&of).cloned().unwrap_or(of);
        (of == "AtomicEventKind").then_some(last)
    }
}

impl<'a> Visit<'a> for Events {
    fn visit_item_mod(&mut self, m: &'a syn::ItemMod) {
        if !is_test(&m.attrs) {
            visit::visit_item_mod(self, m);
        }
    }
    fn visit_use_rename(&mut self, u: &'a syn::UseRename) {
        self.aliases
            .insert(u.rename.to_string(), u.ident.to_string());
    }
    fn visit_expr_struct(&mut self, e: &'a syn::ExprStruct) {
        self.sent.extend(self.of(&e.path));
        visit::visit_expr_struct(self, e);
    }
    fn visit_item_fn(&mut self, f: &'a syn::ItemFn) {
        self.matching = f.sig.ident == "extract_matching_subevents";
        visit::visit_item_fn(self, f);
        self.matching = false;
    }
    fn visit_expr_path(&mut self, e: &'a syn::ExprPath) {
        self.sent.extend(self.of(&e.path));
    }
    fn visit_arm(&mut self, a: &'a syn::Arm) {
        if self.matching {
            let mut kinds = Read::default();
            kinds.visit_pat(&a.pat);
            let mut wants = Read {
                aliases: self.aliases.clone(),
                ..Default::default()
            };
            wants.visit_expr(&a.body);
            let wants: BTreeSet<String> = wants
                .variants
                .iter()
                .filter_map(|v| v.strip_prefix("AtomicEventKind::").map(str::to_string))
                .collect();
            for k in kinds.variants {
                if k.starts_with("EventKind::") && !wants.is_empty() {
                    self.waits_for.entry(k).or_default().extend(wants.clone());
                }
            }
        }
        visit::visit_arm(self, a);
    }
}

/// `.name` is read, but of something else with a field called that (from rust-analyzer's index,
/// December 2026).
const NAMESAKES: &[&str] = &[
    "ExileUntilSpec.actor",
    "MoveCounterSpec.one_or_more",
    "MoveCounterSpec.up_to",
    "RedirectTargetsSpec.mode",
    "ZoneChangeMod.amount",
];

/// Not read, and right all the same. Say why.
const FINE: &[(&str, &str)] = &[
    ("Span.", "where it says so in the text"),
    (
        "ActivatedAbility.intrinsic",
        "how a basic land gets its ability",
    ),
    ("CardDef.", "about the card file"),
    ("UnsupportedAbility.", "for the player to read"),
    ("UnsupportedReason::", "for the player to read"),
    ("IrCodecError::", "not on a card"),
    ("SearchSpec.description", "for the player to read"),
    ("TokenSpec.type_line", "types and subtypes say it"),
    (
        "KeywordDef.cycling_desc",
        "in the sentence cycling is compiled from",
    ),
    (
        "KeywordDef.cycling_filter",
        "in the sentence cycling is compiled from",
    ),
    ("Color::", "a mask says it"),
    ("LoyaltySign::plus", "what isn't minus"),
    ("Timing::instant", "what isn't a sorcery's or for mana"),
    ("EventKind::stateTriggered", "is_state_trigger says it"),
    (
        "EffectOp::animate.keep_existing_types",
        "types only go when set_types says so",
    ),
    (
        "EffectOp::animate.still_a_land",
        "types only go when set_types says so",
    ),
    ("DigSpec.rest_order", "nobody sees the order at the bottom"),
    ("DigSpec.rest_random", "nobody sees the order at the bottom"),
    (
        "EffectOp::move.random_order",
        "nobody sees the order at the bottom",
    ),
    ("DigRestOrder::", "nobody sees the order at the bottom"),
    (
        "RuleMod::opponentsCantCastDuringYourTurn.spells_only",
        "spells are what it stops",
    ),
    ("PlayFromExileDuration::asLongAsExiled", "it never ends"),
    // Without a way of their own these count what the last effect did.
    (
        "CountedThisWayKind::sacrificedThisWay",
        "what the last effect did",
    ),
    (
        "CountedThisWayKind::drawnThisWay",
        "what the last effect did",
    ),
    (
        "CountedThisWayKind::milledThisWay",
        "what the last effect did",
    ),
    (
        "CountedThisWayKind::tappedThisWay",
        "what the last effect did",
    ),
    (
        "CountedThisWayKind::returnedToHandThisWay",
        "what the last effect did",
    ),
    (
        "CountedThisWayKind::damageDealtThisWay",
        "what the last effect did",
    ),
];

const LIST: &str = "src/unread.txt";

/// `UNREAD=write cargo test -p magic-compiler --test engine_reads_all` writes the list again.
#[test]
fn the_list_of_what_the_engine_never_reads_is_true() {
    let ir = parsed("magic-ir");
    let engine = parsed("magic-engine");
    let mut language = Language::default();
    ir.iter().for_each(|f| language.add(f));
    let mut read = Read::default();
    for f in &engine {
        for item in &f.items {
            if let syn::Item::Fn(f) = item {
                for a in &f.sig.inputs {
                    if let syn::FnArg::Typed(a) = a
                        && let syn::Pat::Ident(i) = &*a.pat
                        && let Some(name) = i.ident.to_string().strip_prefix('_')
                    {
                        read.dropped
                            .insert((f.sig.ident.to_string(), name.to_string()));
                    }
                }
            }
        }
    }
    for f in ir.iter().chain(&engine) {
        read.aliases.clear();
        read.visit_file(f);
    }

    let mut unread: BTreeSet<String> = NAMESAKES.iter().map(ToString::to_string).collect();
    for (v, written) in &language.variants {
        if !read.variants.contains(v) {
            unread.insert(written.clone());
        }
    }
    for (of, fields) in &language.fields {
        for f in fields {
            if read.fields.contains(&(of.clone(), f.clone())) {
                continue;
            }
            match language.variants.get(of) {
                Some(written) if read.variants.contains(of) => {
                    unread.insert(format!("{written}.{f}"));
                }
                None if !read.names.contains(f) => {
                    unread.insert(format!("{of}.{f}"));
                }
                _ => {}
            }
        }
    }
    // The engine knows these, and asks the player to do them by hand.
    let by_hand = engine.iter().flat_map(|f| &f.items).find_map(|i| match i {
        syn::Item::Const(c) if c.ident == "PHASE2_EFFECT_OP_NAMES" => Some(&*c.expr),
        _ => None,
    });
    let Some(syn::Expr::Reference(names)) = by_hand else {
        panic!("the list of effects that aren't written yet moved");
    };
    let syn::Expr::Array(names) = &*names.expr else {
        panic!("the list of effects that aren't written yet changed");
    };
    for name in &names.elems {
        let syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Str(name),
            ..
        }) = name
        else {
            panic!("a name");
        };
        let variant = format!("EffectOp::{}", name.value());
        unread.insert(language.variants[&variant].clone());
    }
    let mut events = Events::default();
    for f in &engine {
        events.aliases.clear();
        events.visit_file(f);
    }
    assert!(events.waits_for.len() > 40, "the triggers moved");
    for (kind, wants) in &events.waits_for {
        if wants.is_disjoint(&events.sent) {
            unread.insert(language.variants[kind].clone());
        }
    }
    let read_now: Vec<_> = FINE
        .iter()
        .filter(|(part, _)| !unread.iter().any(|u| u.starts_with(part)))
        .collect();
    assert!(
        read_now.is_empty(),
        "the engine reads these now, take them out of FINE: {read_now:?}"
    );
    unread.retain(|u| !FINE.iter().any(|(part, _)| u.starts_with(part)));
    let now: String = unread.iter().map(|u| format!("{u}\n")).collect();
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(LIST);
    if std::env::var_os("UNREAD").is_some() {
        std::fs::write(&file, &now).unwrap();
    }
    let said = std::fs::read_to_string(&file).unwrap_or_default();
    let said: BTreeSet<&str> = said.lines().collect();
    let new: Vec<_> = unread
        .iter()
        .filter(|u| !said.contains(u.as_str()))
        .collect();
    let done: Vec<_> = said.iter().filter(|u| !unread.contains(**u)).collect();
    assert!(
        new.is_empty() && done.is_empty(),
        "{LIST} is out of date.\nThe engine doesn't read: {new:?}\nIt reads now: {done:?}\n\
         Handle the first in the engine, or write the list again with UNREAD=write."
    );
}

/// Fields that count targets or steps, as `renumbered` in the engine's stack.rs finds them: by name.
/// The second of two chosen modes gets its numbers moved, so every one of them has to be known here.
const NUMBERED: &[&str] = &[
    "Amount::TotalManaValueOfTargetSpec.index",
    "Condition::ControlledTargetAtResolution.target_index",
    "ObjectPredicate::ControllerOfTarget.index",
    "ObjectPredicate::SameNameAsTarget.index",
    "PlayerRef::ControllerOrControllerOfPlaneswalker.target_index",
    "PlayerRef::Target.index",
    "Ref::Target.index",
    "Selector::Target.index",
    "StepGate::Combined.if_preceding_accepted",
    "StepGate::Combined.if_preceding_declined",
    "StepGate::IfPrecedingAccepted.step_index",
    "StepGate::IfPrecedingDeclined.step_index",
];

/// Numbers of something else, which stay.
const OTHER_NUMBERS: &[&str] = &[
    "DelayedInlineTriggerSpec.sub_trigger_index",
    "EventDetail::Misc.this_door_face_index",
    "KeywordDef.backup_ability_start_index",
    "VoteSpec.tie_winner_index",
];

#[test]
fn every_numbered_field_is_known() {
    let mut there = BTreeSet::new();
    let names = [
        "index",
        "target_index",
        "step_index",
        "if_preceding_accepted",
        "if_preceding_declined",
    ];
    for file in parsed("magic-ir") {
        struct Find<'a>(&'a [&'a str], &'a mut BTreeSet<String>, String);
        impl<'ast> Visit<'ast> for Find<'_> {
            fn visit_item_struct(&mut self, s: &'ast syn::ItemStruct) {
                self.2 = s.ident.to_string();
                visit::visit_item_struct(self, s);
            }
            fn visit_item_enum(&mut self, e: &'ast syn::ItemEnum) {
                for v in &e.variants {
                    self.2 = format!("{}::{}", e.ident, v.ident);
                    visit::visit_variant(self, v);
                }
            }
            fn visit_field(&mut self, f: &'ast syn::Field) {
                let Some(name) = f.ident.as_ref().map(ToString::to_string) else {
                    return;
                };
                let numbered = name.ends_with("_index") || name.contains("preceding");
                if self.0.contains(&name.as_str()) || numbered {
                    self.1.insert(format!("{}.{name}", self.2));
                }
            }
        }
        Find(&names, &mut there, String::new()).visit_file(&file);
    }
    let known = NUMBERED.iter().chain(OTHER_NUMBERS);
    let known: BTreeSet<String> = known.map(ToString::to_string).collect();
    assert_eq!(
        there, known,
        "does `renumbered` (magic-engine/src/stack.rs) move these as it should?"
    );
}

/// `cards.bin` holds the card language field after field, without names. A file from before a change
/// can't be read, so each change needs a new `IR_V2_VERSION`, or the error is a riddle.
const LANGUAGE: (u32, u64) = (4, 17_542_745_864_915_728_260);

#[test]
fn a_changed_card_language_has_a_new_version() {
    use quote::ToTokens;
    let mut all = Vec::new();
    for file in parsed("magic-ir") {
        for item in file.items {
            // Only what is written down, and not the words about it.
            let (attrs, name) = match &item {
                syn::Item::Struct(s) => (&s.attrs, s.ident.to_string()),
                syn::Item::Enum(e) => (&e.attrs, e.ident.to_string()),
                _ => continue,
            };
            if is_test(attrs) || !attrs.iter().any(|a| a.path().is_ident("derive")) {
                continue;
            }
            let words = item.to_token_stream().to_string();
            let parts = words.split("# [doc =").enumerate();
            let bare: String = parts
                .map(|(i, p)| match i {
                    0 => p,
                    _ => p.split_once("\" ]").map_or(p, |(_, rest)| rest),
                })
                .collect();
            if bare.contains("Serialize") {
                all.push(format!("{name} {bare}"));
            }
        }
    }
    all.sort();
    let hash = all
        .join("\n")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
    assert_eq!(
        (magic_ir::IR_V2_VERSION, hash),
        LANGUAGE,
        "the card language changed: raise IR_V2_VERSION (magic-ir/src/types.rs), then put both here"
    );
}
