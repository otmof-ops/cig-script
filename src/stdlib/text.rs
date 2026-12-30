// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Regular expressions and text templating.

mod pattern;

use super::b;
use super::pieces::within;
use crate::diagnostics::{runtime, Diagnostic};
use crate::interp::Interp;
use crate::syntax::span::Span;
use crate::value::{expect_map, expect_str, expect_text, Builtin, Effect, Text, Value};
use pattern::{Form, Pattern};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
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
/// To compile one takes ten microseconds, and up to a thousand if it's for the letters
/// of all the world ([`Pattern`]). And a copy of a compiled one begins with
/// nothing of what the search writes down as it goes along, so its first search takes
/// microseconds again. So each is there once, and is lent.
#[derive(Default)]
struct Kept {
    /// The last few, by the text that the script has each in. A pattern stands in the
    /// script mostly, and is the same text each time. It's held here, so no other text
    /// can have its address.
    last: [Option<(Text, Rc<Pattern>)>; 4],
    /// Where the next one goes in `last`.
    next: usize,
    /// All of them by what they say. Once there are [`MANY`], these are the old ones,
    /// and those that were old and that nobody has asked for since are let go of. So a
    /// script that makes its patterns while it runs doesn't keep them all.
    young: HashMap<Box<str>, Rc<Pattern>>,
    old: HashMap<Box<str>, Rc<Pattern>>,
}

const MANY: usize = 128;

impl Kept {
    /// The one that `pattern` says, if it was used before.
    fn find(&mut self, pattern: &str) -> Option<Rc<Pattern>> {
        if let Some(found) = self.young.get(pattern) {
            return Some(Rc::clone(found));
        }
        let (says, found) = self.old.remove_entry(pattern)?;
        self.keep(says, &found);
        Some(found)
    }

    /// The one that `says` that, which is kept from now on if it wasn't.
    fn lent(&mut self, says: &str) -> Rc<Pattern> {
        self.find(says).unwrap_or_else(|| {
            let made = Rc::new(Pattern::new(says));
            self.keep(says.into(), &made);
            made
        })
    }

    fn keep(&mut self, says: Box<str>, compiled: &Rc<Pattern>) {
        if self.young.len() >= MANY {
            self.old = std::mem::take(&mut self.young);
        }
        self.young.insert(says, Rc::clone(compiled));
    }
}

/// The pattern that is argument `i` of the function `name`.
fn pattern(a: &[Value], i: usize, name: &str, s: Span) -> Result<Rc<Pattern>, Diagnostic> {
    let says = expect_text(a, i, name, s)?;
    Ok(KEPT.with(|kept| {
        let mut kept = kept.borrow_mut();
        let known = kept.last.iter().flatten();
        if let Some((_, found)) = known.into_iter().find(|(it, _)| Text::ptr_eq(it, says)) {
            return Rc::clone(found);
        }
        let found = kept.lent(says);
        let next = kept.next;
        kept.last[next] = Some((Text::clone(says), Rc::clone(&found)));
        kept.next = (next + 1) % kept.last.len();
        found
    }))
}

/// `pattern` as `text` needs it.
fn form<'p>(pattern: &'p Pattern, text: &Text, s: Span) -> Result<Form<'p>, Diagnostic> {
    pattern.form(Text::is_one_byte(text)).map_err(|e| {
        runtime(format!("invalid regex `{}`: {e}", pattern.says()))
            .code("E510")
            .at(s)
    })
}

/// The part of `text` that lies there.
fn part(text: &Text, at: Range<usize>) -> Value {
    within(text, text.get(at).unwrap_or_default())
}

fn matches(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "text.matches", s)?;
    let re = pattern(a, 1, "text.matches", s)?;
    Ok(Value::bool(form(&re, text, s)?.is_in(text)))
}

fn find(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "text.find", s)?;
    let re = pattern(a, 1, "text.find", s)?;
    let found = form(&re, text, s)?.first(text);
    Ok(found.map_or(Value::Null, |at| part(text, at)))
}

fn find_all(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "text.find_all", s)?;
    let re = pattern(a, 1, "text.find_all", s)?;
    let mut found = Vec::new();
    form(&re, text, s)?.each(text, |at| found.push(part(text, at)));
    Ok(Value::list(found))
}

/// Capture groups of the first match: `[whole, group1, group2, ...]`, with
/// named groups also available in a trailing map when the pattern has any.
fn captures(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "text.captures", s)?;
    let re = pattern(a, 1, "text.captures", s)?;
    let Some(groups) = form(&re, text, s)?.groups(text) else {
        return Ok(Value::Null);
    };
    let group = |at: Option<Range<usize>>| at.map_or(Value::Null, |at| part(text, at));
    Ok(Value::list(groups.into_iter().map(group).collect()))
}

fn replace(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "text.replace", s)?;
    let re = pattern(a, 1, "text.replace", s)?;
    let repl = expect_str(a, 2, "text.replace", s)?;
    Ok(match form(&re, text, s)?.replaced(text, repl) {
        // Nothing was found: the text itself.
        None => a[0].clone(),
        Some(made) => Value::Str(Text::read(&made)),
    })
}

fn split(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "text.split", s)?;
    let re = pattern(a, 1, "text.split", s)?;
    let (mut parts, mut from) = (Vec::new(), 0);
    form(&re, text, s)?.each(text, |at| {
        parts.push(part(text, from..at.start));
        from = at.end;
    });
    parts.push(part(text, from..text.len()));
    Ok(Value::list(parts))
}

/// `{{name}}` substitution from a map; unknown names are an error so typos
/// never ship silently.
fn template(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "text.template", s)?;
    let vars = expect_map(a, 1, "text.template", s)?;
    let places = r"\{\{\s*([A-Za-z_][A-Za-z0-9_.]*)\s*\}\}";
    let re = KEPT.with(|kept| kept.borrow_mut().lent(places));
    let mut missing = None;
    let out = form(&re, text, s)?.filled(text, |key| match vars.borrow().get(key) {
        Some(v) => v.display(),
        None => {
            missing.get_or_insert_with(|| key.to_string());
            String::new()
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

    fn asks(kept: &mut Kept, says: &str) -> Rc<Pattern> {
        kept.lent(says)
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
            pattern(&a, 1, "text.find", Span::default()).expect("a text")
        };
        let says = Value::str("[0-9]+");
        let first = ask(&says);
        assert!(Rc::ptr_eq(&first, &ask(&says)));
        assert!(Rc::ptr_eq(&first, &ask(&Value::str("[0-9]+"))));
        // More of them than there are places for the last ones, and round again.
        // They are all as long as the first.
        for i in 0..9 {
            let says = format!("[0-{i}]+");
            assert_eq!(ask(&Value::str(&says)).says(), says);
        }
        assert!(Rc::ptr_eq(&first, &ask(&says)));
        let form = first.form(true).expect("a pattern");
        assert_eq!(form.first("order 17"), Some(6..8));
    }
}
