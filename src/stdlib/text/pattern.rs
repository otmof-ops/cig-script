// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A regular expression, in the form that its text needs.
//!
//! `\w` stands for some 140,000 letters and digits of all the world, and a pattern with one
//! in it takes half a millisecond to compile and more, half of what cig takes to start. Most
//! texts have only ASCII in them, and in such a text `\w` finds the same if it stands for 63.
//! That form takes ten microseconds, and its searches are quicker, too.
//!
//! So a pattern is compiled for the texts it meets: for ASCII ones in the plain form, and in
//! the whole form for any other. What a pattern finds doesn't depend on that. The few that
//! could tell the forms apart ([`is_plain`]) have only the whole one.

use regex::{bytes, Regex};
use std::borrow::Cow;
use std::cell::OnceCell;
use std::ops::Range;

pub(super) struct Pattern {
    says: Box<str>,
    /// For a text of ASCII alone. `None` where only the whole form will do.
    plain: OnceCell<Option<bytes::Regex>>,
    whole: OnceCell<Regex>,
}

/// A pattern as a text needs it.
#[derive(Clone, Copy)]
pub(super) enum Form<'p> {
    Plain(&'p bytes::Regex),
    Whole(&'p Regex),
}

impl Pattern {
    pub(super) fn new(says: &str) -> Pattern {
        Pattern {
            says: says.into(),
            plain: OnceCell::new(),
            whole: OnceCell::new(),
        }
    }

    pub(super) fn says(&self) -> &str {
        &self.says
    }

    /// The form for a text, which is `ascii` or not: compiled when the first such text comes.
    pub(super) fn form(&self, ascii: bool) -> Result<Form<'_>, regex::Error> {
        if ascii {
            let plain = self.plain.get_or_init(|| {
                let form = is_plain(&self.says).then(|| {
                    let mut form = bytes::RegexBuilder::new(&self.says);
                    form.unicode(false).build()
                });
                // What doesn't compile so may in whole, and says what is wrong if not.
                form.and_then(Result::ok)
            });
            if let Some(plain) = plain {
                return Ok(Form::Plain(plain));
            }
        }
        if let Some(whole) = self.whole.get() {
            return Ok(Form::Whole(whole));
        }
        let whole = Regex::new(&self.says)?;
        Ok(Form::Whole(self.whole.get_or_init(|| whole)))
    }
}

/// Whether the pattern finds the same in a text of ASCII if it knows of nothing else.
///
/// It does unless it names a character by its number or a kind of them by its name, or turns
/// the rest of the world on or off itself. With `(?i)`, `\u{17f}` is an `s`: a long one.
fn is_plain(says: &str) -> bool {
    let bytes = says.as_bytes();
    let names = |two: &[u8]| matches!(two, [b'\\', b'x' | b'u' | b'U' | b'p' | b'P']);
    let flags = says.split("(?").skip(1).map(|behind| {
        let end = behind.find(|c: char| !c.is_ascii_alphabetic() && c != '-');
        &behind[..end.unwrap_or(behind.len())]
    });
    says.is_ascii()
        && !bytes.windows(2).any(names)
        && !flags.into_iter().any(|flags| flags.contains('u'))
}

impl Form<'_> {
    pub(super) fn is_in(self, text: &str) -> bool {
        match self {
            Form::Plain(re) => re.is_match(text.as_bytes()),
            Form::Whole(re) => re.is_match(text),
        }
    }

    /// The first place in `text` that it finds.
    pub(super) fn first(self, text: &str) -> Option<Range<usize>> {
        match self {
            Form::Plain(re) => re.find(text.as_bytes()).map(|found| found.range()),
            Form::Whole(re) => re.find(text).map(|found| found.range()),
        }
    }

    /// Each place that it finds, one after another.
    pub(super) fn each(self, text: &str, mut f: impl FnMut(Range<usize>)) {
        match self {
            Form::Plain(re) => re.find_iter(text.as_bytes()).for_each(|at| f(at.range())),
            Form::Whole(re) => re.find_iter(text).for_each(|at| f(at.range())),
        }
    }

    /// The first place, and where each group of the pattern lies in it.
    pub(super) fn groups(self, text: &str) -> Option<Vec<Option<Range<usize>>>> {
        match self {
            Form::Plain(re) => {
                let found = re.captures(text.as_bytes())?;
                Some(found.iter().map(|group| Some(group?.range())).collect())
            }
            Form::Whole(re) => {
                let found = re.captures(text)?;
                Some(found.iter().map(|group| Some(group?.range())).collect())
            }
        }
    }

    /// `text` with `by` in each place, in which `$1` and `${name}` are groups. `None` where
    /// it finds none.
    pub(super) fn replaced(self, text: &str, by: &str) -> Option<String> {
        match self {
            Form::Plain(re) => match re.replace_all(text.as_bytes(), by.as_bytes()) {
                Cow::Borrowed(_) => None,
                Cow::Owned(made) => Some(whole_characters(made)),
            },
            Form::Whole(re) => match re.replace_all(text, by) {
                Cow::Borrowed(_) => None,
                Cow::Owned(made) => Some(made),
            },
        }
    }

    /// `text` with what `by` makes of the first group in each place.
    pub(super) fn filled(self, text: &str, mut by: impl FnMut(&str) -> String) -> String {
        match self {
            Form::Plain(re) => {
                let made = re.replace_all(text.as_bytes(), |found: &bytes::Captures| {
                    let group = found.get(1).and_then(|group| text.get(group.range()));
                    by(group.unwrap_or_default()).into_bytes()
                });
                whole_characters(made.into_owned())
            }
            Form::Whole(re) => {
                let made = re.replace_all(text, |found: &regex::Captures| {
                    by(found.get(1).map_or("", |group| group.as_str()))
                });
                made.into_owned()
            }
        }
    }
}

/// Parts of an ASCII text and whole texts in between are a text.
fn whole_characters(made: Vec<u8>) -> String {
    String::from_utf8(made).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Random(u64);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 = self.0 * 16_807 % 2_147_483_647;
            self.0 as usize % n
        }

        fn one_of<'a>(&mut self, of: &[&'a str]) -> &'a str {
            of[self.below(of.len())]
        }

        /// A pattern of up to four parts.
        fn pattern(&mut self, deep: usize) -> String {
            let mut made = String::new();
            for _ in 0..1 + self.below(4) {
                let part = match self.below(if deep == 0 { 8 } else { 11 }) {
                    0..=2 => self.one_of(&["a", "k", "s", "S", "7", "_", " ", "=", ",", "ab"]),
                    3 | 4 => self.one_of(&[r"\w", r"\d", r"\s", r"\W", r"\D", r"\S", ".", r"\."]),
                    5 | 6 => self.one_of(&[
                        "[a-z]",
                        "[^a-k]",
                        "[A-Z0-9_]",
                        r"[\w-]",
                        r"[^\s,]",
                        "[[:alpha:]]",
                        "[[:^digit:]]",
                        r"[\d&&[^7]]",
                        "[^\\n]",
                    ]),
                    7 => {
                        made += self.one_of(&["^", "$", r"\b", r"\B", r"\A", r"\z", r"\b{start}"]);
                        continue;
                    }
                    8 => &format!("({})", self.pattern(deep - 1)),
                    9 => &format!("(?:{}|{})", self.pattern(deep - 1), self.pattern(deep - 1)),
                    _ => &format!(
                        "(?{}:{})",
                        self.one_of(&["i", "s", "m", "U", "i-s"]),
                        self.pattern(deep - 1)
                    ),
                };
                made += part;
                made += self.one_of(&["", "", "", "*", "+", "?", "{2}", "{1,3}", "*?", "+?", "??"]);
            }
            made
        }

        fn text(&mut self) -> String {
            let some = [
                "a", "k", "K", "s", "S", "z", "7", "0", "_", " ", "\t", "\n", "=", ",", "-", "\r",
                "\u{0}", "\u{b}", "\u{1c}", "\u{7f}",
            ];
            (0..self.below(14)).map(|_| self.one_of(&some)).collect()
        }
    }

    #[test]
    fn both_forms_find_the_same_in_ascii() {
        let mut random = Random(3);
        let mut found = 0;
        for round in 0..3_000 {
            let flags = ["", "", "", "(?i)", "(?m)", "(?s)"][random.below(6)];
            let says = flags.to_string() + &random.pattern(2);
            let pattern = Pattern::new(&says);
            let Ok(whole) = Regex::new(&says) else {
                assert!(pattern.form(true).is_err(), "{says}");
                continue;
            };
            let (whole, plain) = (Form::Whole(&whole), pattern.form(true).expect("a pattern"));
            assert!(matches!(plain, Form::Plain(_)), "{says}");
            for _ in 0..12 {
                let text = random.text();
                let all = |form: Form<'_>| {
                    let mut each = Vec::new();
                    form.each(&text, |at| each.push(at));
                    let by = ["-", "$1", "<${1}é$0>", "$$"][round % 4];
                    (
                        form.is_in(&text),
                        form.first(&text),
                        form.groups(&text),
                        form.replaced(&text, by),
                        each,
                    )
                };
                let (a, b) = (all(plain), all(whole));
                assert_eq!(a, b, "{says} in {text:?}");
                found += usize::from(a.0);
            }
        }
        assert!(found > 10_000, "only {found} texts had what was looked for");
    }

    #[test]
    fn what_says_more_than_ascii_has_the_whole_form_alone() {
        let is_whole = |says: &str| matches!(Pattern::new(says).form(true), Ok(Form::Whole(_)));
        for says in [
            r"(?i)\u{17f}",
            r"(?i)\x{212A}",
            r"(?i)\U0000017F",
            r"\x41",
            r"\p{Lu}",
            r"\PN",
            "é",
            "(?u)k",
            "(?iu:k)",
            "a(?i-u:k)",
        ] {
            assert!(is_whole(says), "{says}");
        }
        // The long s is an `s` to who doesn't mind capitals, and the Kelvin sign a `k`.
        for (says, text) in [
            (r"(?i)\u{17f}", "s"),
            (r"(?i)\x{212A}", "k"),
            (r"(?i-u:k)", "K"),
        ] {
            let pattern = Pattern::new(says);
            assert!(pattern.form(true).expect("a pattern").is_in(text), "{says}");
        }
        for says in [
            r"\w+",
            "(?i)k",
            "(?P<user>a)",
            "(?<u>a)",
            "(?x) a",
            r"a\b",
            "(?i-s:a)",
            "",
        ] {
            assert!(!is_whole(says), "{says}");
        }
        // Not a text any more, if it could match: an error as before, and not the plain form.
        assert!(Pattern::new(r"(?-u)[^a]").form(true).is_err());
        assert!(Pattern::new(r"(?-u:\xff)").form(true).is_err());
    }

    #[test]
    fn a_pattern_is_compiled_for_the_texts_that_come() {
        let pattern = Pattern::new(r"(\w+)");
        assert_eq!(
            pattern.form(true).expect("a pattern").first("ab c"),
            Some(0..2)
        );
        assert!(pattern.whole.get().is_none());
        assert_eq!(
            pattern.form(false).expect("a pattern").first("été c"),
            Some(0..5)
        );
        assert!(pattern.whole.get().is_some());
        let one = Pattern::new("(");
        assert_eq!(
            one.form(true).err().map(|e| e.to_string()),
            Regex::new(one.says()).err().map(|e| e.to_string())
        );
        // Of all letters there are a thousand would be too much, and of 63 it's nothing.
        let large = Pattern::new(r"\w{1000}");
        assert!(large.form(true).is_ok() && large.form(false).is_err());
    }
}
