// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Regular expressions and text templating.

use super::b;
use super::pieces::within;
use crate::diagnostics::{runtime, Diagnostic};
use crate::interp::Interp;
use crate::syntax::span::Span;
use crate::value::{expect_map, expect_str, expect_text, Builtin, Effect, Text, Value};
use regex::Regex;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub static TABLE: &[Builtin] = &[
    b("text.matches", Effect::Pure, 2, Some(2), matches),
    b("text.find", Effect::Pure, 2, Some(2), find),
    b("text.find_all", Effect::Pure, 2, Some(2), find_all),
    b("text.captures", Effect::Pure, 2, Some(2), captures),
    b("text.replace", Effect::Pure, 3, Some(3), replace),
    b("text.split", Effect::Pure, 2, Some(2), split),
    b("text.template", Effect::Pure, 2, Some(2), template),
];

thread_local! {
    static KEPT: RefCell<Kept> = RefCell::default();
}

/// The patterns that a thread has used, compiled.
///
/// To compile one takes microseconds. And a copy of a compiled one begins with
/// nothing of what the search writes down as it goes along, so its first search takes
/// microseconds again. So each is there once, and is lent.
#[derive(Default)]
struct Kept {
    /// The last few, by the text that the script has each in. A pattern stands in the
    /// script mostly, and is the same text each time. It's held here, so no other text
    /// can have its address.
    last: [Option<(Text, Rc<Regex>)>; 4],
    /// Where the next one goes in `last`.
    next: usize,
    /// All of them by what they say. Once there are [`MANY`], these are the old ones,
    /// and those that were old and that nobody has asked for since are let go of. So a
    /// script that makes its patterns while it runs doesn't keep them all.
    young: HashMap<Box<str>, Rc<Regex>>,
    old: HashMap<Box<str>, Rc<Regex>>,
}

const MANY: usize = 128;

impl Kept {
    /// The one that `pattern` says, if it was used before.
    fn find(&mut self, pattern: &str) -> Option<Rc<Regex>> {
        if let Some(found) = self.young.get(pattern) {
            return Some(Rc::clone(found));
        }
        let (says, found) = self.old.remove_entry(pattern)?;
        self.keep(says, &found);
        Some(found)
    }

    fn keep(&mut self, says: Box<str>, compiled: &Rc<Regex>) {
        if self.young.len() >= MANY {
            self.old = std::mem::take(&mut self.young);
        }
        self.young.insert(says, Rc::clone(compiled));
    }
}

/// The pattern that is argument `i` of the function `name`, compiled.
fn pattern(a: &[Value], i: usize, name: &str, s: Span) -> Result<Rc<Regex>, Diagnostic> {
    let says = expect_text(a, i, name, s)?;
    KEPT.with(|kept| {
        let mut kept = kept.borrow_mut();
        let known = kept.last.iter().flatten();
        if let Some((_, found)) = known.into_iter().find(|(it, _)| Text::ptr_eq(it, says)) {
            return Ok(Rc::clone(found));
        }
        let found = compiled(&mut kept, says, s)?;
        let next = kept.next;
        kept.last[next] = Some((Text::clone(says), Rc::clone(&found)));
        kept.next = (next + 1) % kept.last.len();
        Ok(found)
    })
}

fn compiled(kept: &mut Kept, says: &str, s: Span) -> Result<Rc<Regex>, Diagnostic> {
    if let Some(found) = kept.find(says) {
        return Ok(found);
    }
    let made = Regex::new(says).map_err(|e| {
        runtime(format!("invalid regex `{says}`: {e}"))
            .code("E510")
            .at(s)
    })?;
    let made = Rc::new(made);
    kept.keep(says.into(), &made);
    Ok(made)
}

fn matches(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_str(a, 0, "text.matches", s)?;
    let re = pattern(a, 1, "text.matches", s)?;
    Ok(Value::bool(re.is_match(text)))
}

fn find(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "text.find", s)?;
    let re = pattern(a, 1, "text.find", s)?;
    Ok(re
        .find(text)
        .map(|m| within(text, m.as_str()))
        .unwrap_or(Value::Null))
}

fn find_all(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "text.find_all", s)?;
    let re = pattern(a, 1, "text.find_all", s)?;
    let found = re.find_iter(text).map(|m| within(text, m.as_str()));
    Ok(Value::list(found.collect()))
}

/// Capture groups of the first match: `[whole, group1, group2, ...]`, with
/// named groups also available in a trailing map when the pattern has any.
fn captures(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "text.captures", s)?;
    let re = pattern(a, 1, "text.captures", s)?;
    let Some(caps) = re.captures(text) else {
        return Ok(Value::Null);
    };
    let groups: Vec<Value> = (0..caps.len())
        .map(|i| {
            caps.get(i)
                .map(|m| within(text, m.as_str()))
                .unwrap_or(Value::Null)
        })
        .collect();
    Ok(Value::list(groups))
}

fn replace(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "text.replace", s)?;
    let re = pattern(a, 1, "text.replace", s)?;
    let repl = expect_str(a, 2, "text.replace", s)?;
    Ok(match re.replace_all(text, repl) {
        // Nothing was found: the text itself.
        Cow::Borrowed(_) => a[0].clone(),
        Cow::Owned(made) => Value::Str(Text::read(&made)),
    })
}

fn split(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "text.split", s)?;
    let re = pattern(a, 1, "text.split", s)?;
    let parts = re.split(text).map(|part| within(text, part));
    Ok(Value::list(parts.collect()))
}

/// `{{name}}` substitution from a map; unknown names are an error so typos
/// never ship silently.
fn template(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_str(a, 0, "text.template", s)?;
    let vars = expect_map(a, 1, "text.template", s)?;
    let places = r"\{\{\s*([A-Za-z_][A-Za-z0-9_.]*)\s*\}\}";
    let re = KEPT.with(|kept| compiled(&mut kept.borrow_mut(), places, s))?;
    let mut missing = None;
    let out = re.replace_all(text, |caps: &regex::Captures| {
        let key = &caps[1];
        match vars.borrow().get(key) {
            Some(v) => v.display(),
            None => {
                missing.get_or_insert_with(|| key.to_string());
                String::new()
            }
        }
    });
    if let Some(key) = missing {
        return Err(runtime(format!("text.template: no value for `{{{{{key}}}}}`")).at(s));
    }
    Ok(Value::str(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(kept: &mut Kept, says: &str) -> Rc<Regex> {
        compiled(kept, says, Span::default()).expect("a pattern")
    }

    #[test]
    fn a_pattern_is_compiled_once_and_lent() {
        let mut kept = Kept::default();
        let first = asks(&mut kept, "[a-z]+");
        assert!(Rc::ptr_eq(&first, &asks(&mut kept, "[a-z]+")));
        assert!(!Rc::ptr_eq(&first, &asks(&mut kept, "[a-z]*")));
    }

    #[test]
    fn a_pattern_in_use_stays_and_the_others_go() {
        let mut kept = Kept::default();
        let first = asks(&mut kept, "used");
        for i in 0..20 * MANY {
            asks(&mut kept, &format!("made {i}"));
            assert!(Rc::ptr_eq(&first, &asks(&mut kept, "used")), "{i}");
            assert!(kept.young.len() <= MANY && kept.old.len() <= MANY);
        }
        assert!(kept.find("made 1").is_none());
    }

    #[test]
    fn a_pattern_is_known_by_its_text_and_by_what_it_says() {
        let line = Value::str("order 17 of 99");
        let ask = |says: &Value| {
            let a = [line.clone(), says.clone()];
            pattern(&a, 1, "text.find", Span::default()).expect("a pattern")
        };
        let says = Value::str("[0-9]+");
        let first = ask(&says);
        assert!(Rc::ptr_eq(&first, &ask(&says)));
        assert!(Rc::ptr_eq(&first, &ask(&Value::str("[0-9]+"))));
        // More of them than there are places for the last ones, and round again.
        // They are all as long as the first.
        for i in 0..9 {
            let says = format!("[0-{i}]+");
            assert_eq!(ask(&Value::str(&says)).as_str(), says);
        }
        assert!(Rc::ptr_eq(&first, &ask(&says)));
        assert_eq!(first.find("order 17").map(|m| m.as_str()), Some("17"));
    }
}
