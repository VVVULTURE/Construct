//! Scripts as features of a design: which may run, and what they make.
//!
//! A design can come from anybody. A script in it runs only once its very text was allowed: by
//! the user in the app, by having been written or opened there by them, or with `--scripts` on
//! the command line.

use crate::Script;
use construct_model::Document;
use construct_model::engine::{Engine, ScriptCall, Scripts};
use std::collections::BTreeSet;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static TEXTS: RwLock<BTreeSet<String>> = RwLock::new(BTreeSet::new());
static ALL: AtomicBool = AtomicBool::new(false);

/// For [`Engine::scripts`].
pub const SCRIPTS: Scripts = Scripts { allowed, run };

/// Lets exactly this script run in features from now on.
pub fn allow(text: &str) {
    TEXTS.write().unwrap_or_else(|e| e.into_inner()).insert(text.into());
}

/// Lets every script run, for a program whose caller has said so.
pub fn allow_all() {
    ALL.store(true, Relaxed);
}

pub fn allowed(text: &str) -> bool {
    ALL.load(Relaxed) || TEXTS.read().unwrap_or_else(|e| e.into_inner()).contains(text)
}

/// The design a script makes from nothing with these values.
fn run(call: &ScriptCall, make: Box<dyn FnOnce() -> Engine + Send>) -> Result<Document, String> {
    let s = Script::parse(call.text, call.name)?;
    let mut doc = Document::new(call.name);
    doc.units = call.units;
    let values: Vec<String> = s.inputs.iter().map(|i| call.values.iter().find(|v| v.0 == i.name).map_or(&i.default, |v| &v.1).clone()).collect();
    let done = s.run(&values, &doc, make, call.stop).map_err(|e| e.to_string())?;
    for c in &done.commands {
        c.apply(&mut doc).map_err(|e| e.to_string())?;
    }
    Ok(doc)
}
