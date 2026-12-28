//! Plays the scenarios of XMage's tests (`tools/xmage/read_tests.py`): the same table, the same
//! moves in the same steps, and then what they expect has to be true here. See docs/xmage.md.
//!
//!   cargo run --release -p magic-cli --example scenarios -- cards.bin scenarios.jsonl [part of an id]
//!
//! What a script leaves open is tried out, most likely first: it's the same if one way leads there.
//! With part of an id it tells what happened in the way that came closest.

mod play;
mod script;
mod table;

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use magic_ir::CardDatabase;
use script::Scenario;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let db = Arc::new(CardDatabase::decode_bytes(&std::fs::read(&args[0]).unwrap()).unwrap());
    let all: Vec<Scenario> = std::fs::read_to_string(&args[1])
        .unwrap()
        .lines()
        .map(|l| {
            serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {}", &l[..200.min(l.len())]))
        })
        .collect();
    if let Some(part) = args.get(2) {
        for s in all.iter().filter(|s| s.id.contains(part.as_str())) {
            let (kind, detail, told) = play::check(&db, s);
            println!("== {}\n{kind} {detail}", s.id);
            told.iter().for_each(|l| println!("   {l}"));
        }
        return;
    }
    std::panic::set_hook(Box::new(|_| {}));
    let next = AtomicUsize::new(0);
    let found = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(4, usize::from) {
            scope.spawn(|| {
                while let Some(s) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let r = catch_unwind(AssertUnwindSafe(|| play::check(&db, s)));
                    let (kind, detail, _) = r.unwrap_or(("CRASH", String::new(), Vec::new()));
                    found.lock().unwrap().push((&s.id, kind, detail));
                }
            });
        }
    });
    let mut found = found.into_inner().unwrap();
    found.sort();
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for (id, kind, detail) in &found {
        *count.entry(kind).or_default() += 1;
        println!("{kind}\t{id}\t{detail}");
    }
    eprintln!("{} scenarios. {count:#?}", found.len());
}
