// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! Whether a `finally` is written out: once for each way that leaves its `try`, where
//! nothing was raised, and once for the errors.
//!
//! A `finally` that stands in the code once goes on behind whoever came into it, and
//! only a record that is made then can say who that was. Written out it goes on where it
//! stands, and there is nothing to record (decision 0038). What that costs is code, so a
//! `try` whose `finally` would take too much of it keeps the one.

use std::collections::HashMap;

use crate::syntax::ast::{AssignTarget, Block, Expr, ExprKind, MapKey, Stmt, StrPiece};

/// So much may the copies of one `finally` add, in statements and expressions. The ones
/// people write have five to twenty.
const MOST: usize = 256;

/// What there is to know of some statements.
#[derive(Clone, Copy, Default)]
struct Counted {
    /// Statements and expressions, with the copies that are written of what is in them.
    size: usize,
    /// Ways out of the function: each `snuff`.
    snuffs: usize,
    /// Ways out of a loop around them, or on to its next turn.
    jumps: usize,
    /// The run may come to their end.
    falls: bool,
    /// They open a burn or declare a pack. What a `try` around that leaves open has to
    /// be closed, so there is a record whatever is done here.
    burns: bool,
    /// A function is written in them. Copied, it would be two functions.
    makes: bool,
}

impl Counted {
    /// These, and then the others.
    fn then(&mut self, next: Counted) {
        self.size = self.size.saturating_add(next.size);
        self.snuffs = self.snuffs.saturating_add(next.snuffs);
        self.jumps = self.jumps.saturating_add(next.jumps);
        self.falls = next.falls;
        self.burns |= next.burns;
        self.makes |= next.makes;
    }

    /// The same so many times.
    fn times(self, n: usize) -> Counted {
        Counted {
            size: self.size.saturating_mul(n),
            snuffs: self.snuffs.saturating_mul(n),
            jumps: self.jumps.saturating_mul(n),
            ..self
        }
    }
}

/// The `finally`s of a program that somebody asked about, by where each lies: how often it
/// stands there for who comes into it with no error. `None` for one that isn't written out.
///
/// Who asks about a `try` has the ones in it answered as well. So each statement is looked at
/// once, however deep tries nest.
#[derive(Default)]
pub(super) struct Written {
    copies: HashMap<*const Block, Option<usize>>,
}

impl Written {
    /// Whether the `finally` of a `try` with this body and this `ashtray` is written out.
    pub(super) fn is(&mut self, body: &Block, handler: Option<&Block>, finally: &Block) -> bool {
        if !self.copies.contains_key(&std::ptr::from_ref(finally)) {
            self.a_try(body, handler, Some(finally));
        }
        let copies = self.copies.get(&std::ptr::from_ref(finally));
        copies.is_some_and(|copies| copies.is_some())
    }

    /// A `try` with these blocks, and the copies that are written.
    fn a_try(&mut self, body: &Block, handler: Option<&Block>, finally: Option<&Block>) -> Counted {
        let mut its = self.of(&body.stmts);
        let (mut n, mut falls) = (ways(its), its.falls);
        if let Some(handler) = handler {
            let handler = self.of(&handler.stmts);
            n = n.saturating_add(ways(handler));
            falls |= handler.falls;
            its.then(handler);
        }
        if let Some(finally) = finally {
            let its_own = self.of(&finally.stmts);
            let fits = its_own.size.saturating_mul(n) <= MOST;
            let burns = its.burns || its_own.burns;
            let copies = (fits && !burns && !its_own.makes).then_some(n);
            self.copies.insert(finally, copies);
            its.then(its_own.times(copies.unwrap_or(0).saturating_add(1)));
            falls &= its_own.falls;
        }
        its.falls = falls;
        its
    }

    fn of(&mut self, stmts: &[Stmt]) -> Counted {
        let mut all = Counted {
            falls: true,
            ..Counted::default()
        };
        for stmt in stmts {
            all.then(self.statement(stmt));
            if !all.falls {
                // What stands behind that is not lowered.
                break;
            }
        }
        all
    }

    fn statement(&mut self, stmt: &Stmt) -> Counted {
        let mut its = Counted {
            size: 1,
            falls: true,
            ..Counted::default()
        };
        match stmt {
            Stmt::Declare { value, .. } => expression(value, &mut its),
            Stmt::Cough { value, .. } => {
                expression(value, &mut its);
                its.falls = false;
            }
            Stmt::Assign { target, value, .. } => {
                match target {
                    AssignTarget::Var(..) => {}
                    AssignTarget::Index { object, index } => {
                        expression(object, &mut its);
                        expression(index, &mut its);
                    }
                    AssignTarget::Member { object, .. } => expression(object, &mut its),
                }
                expression(value, &mut its);
            }
            Stmt::Pull(_) => its.makes = true,
            Stmt::Chain(c) => c.steps.iter().for_each(|e| expression(e, &mut its)),
            Stmt::Pack(_) | Stmt::Burn { .. } => its.burns = true,
            Stmt::Snuff { value, .. } => {
                value.iter().for_each(|e| expression(e, &mut its));
                (its.snuffs, its.falls) = (1, false);
            }
            Stmt::Break(_) | Stmt::Continue(_) => (its.jumps, its.falls) = (1, false),
            Stmt::Exhale { values, .. } => values.iter().for_each(|e| expression(e, &mut its)),
            Stmt::If {
                branches,
                otherwise,
                ..
            } => {
                let mut falls = otherwise.is_none();
                for (cond, body) in branches {
                    expression(cond, &mut its);
                    its.then(self.of(&body.stmts));
                    falls |= its.falls;
                }
                if let Some(body) = otherwise {
                    its.then(self.of(&body.stmts));
                    falls |= its.falls;
                }
                its.falls = falls;
            }
            Stmt::While { cond, body, .. } => {
                expression(cond, &mut its);
                its.then(self.turns(body));
            }
            Stmt::For { iter, body, .. } => {
                expression(iter, &mut its);
                its.then(self.turns(body));
            }
            Stmt::Try {
                body,
                handler,
                finally,
                ..
            } => its.then(self.a_try(body, handler.as_ref(), finally.as_ref())),
            Stmt::Expr(e) => expression(e, &mut its),
        }
        its
    }

    /// A loop's body. Its own `break` leaves nothing around the loop.
    fn turns(&mut self, body: &Block) -> Counted {
        Counted {
            jumps: 0,
            falls: true,
            ..self.of(&body.stmts)
        }
    }
}

/// How many ways lead out of them.
fn ways(of: Counted) -> usize {
    let out = of.snuffs.saturating_add(of.jumps);
    out.saturating_add(usize::from(of.falls))
}

fn expression(e: &Expr, its: &mut Counted) {
    its.size = its.size.saturating_add(1);
    match &e.kind {
        ExprKind::Null
        | ExprKind::Bool(_)
        | ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Ident(_) => {}
        ExprKind::Str(pieces) => {
            for piece in pieces {
                if let StrPiece::Expr(e) = piece {
                    expression(e, its);
                }
            }
        }
        ExprKind::List(items) => items.iter().for_each(|e| expression(e, its)),
        ExprKind::Map(entries) => {
            for (key, value) in entries {
                if let MapKey::Dynamic(e) = key {
                    expression(e, its);
                }
                expression(value, its);
            }
        }
        ExprKind::Unary { expr, .. } => expression(expr, its),
        ExprKind::Binary { lhs, rhs, .. } | ExprKind::Pipe { lhs, rhs } => {
            expression(lhs, its);
            expression(rhs, its);
        }
        ExprKind::Call { callee, args } => {
            expression(callee, its);
            args.iter().for_each(|e| expression(e, its));
        }
        ExprKind::Method { receiver, args, .. } => {
            expression(receiver, its);
            args.iter().for_each(|e| expression(e, its));
        }
        ExprKind::Member { object, .. } => expression(object, its),
        ExprKind::Index { object, index } => {
            expression(object, its);
            expression(index, its);
        }
        // Its own statements are another function's.
        ExprKind::Lambda { .. } => its.makes = true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How often the `finally` of the script's first `try` stands there for who comes to it
    /// with no error.
    fn copies_of(src: &str) -> Option<usize> {
        fn first(stmts: &[Stmt]) -> Option<&Stmt> {
            stmts.iter().find_map(|stmt| match stmt {
                Stmt::Try { .. } => Some(stmt),
                Stmt::Pull(f) => first(&f.body.stmts),
                Stmt::For { body, .. } | Stmt::While { body, .. } => first(&body.stmts),
                _ => None,
            })
        }
        let program = crate::syntax::parse(src).unwrap_or_else(|e| panic!("{src}\n{}", e.message));
        let Some(Stmt::Try {
            body,
            handler,
            finally: Some(finally),
            ..
        }) = first(&program.body)
        else {
            panic!("no `finally`: {src}");
        };
        let mut written = Written::default();
        let is = written.is(body, handler.as_ref(), finally);
        let copies = written.copies[&std::ptr::from_ref(finally)];
        assert_eq!(is, copies.is_some());
        copies
    }

    #[test]
    fn there_is_a_copy_for_each_way_out() {
        let of = |body: &str, handler: &str| {
            let all = format!("{body}\n}}{handler} finally {{\nx = 0\n}}");
            copies_of(&format!(
                "pull f(x) {{\nfor i in 0..3 {{\ntry {{\n{all}\n}}\n}}\n"
            ))
        };
        assert_eq!(of("x = 1", ""), Some(1));
        assert_eq!(of("snuff x", ""), Some(1), "nobody comes to its end");
        assert_eq!(of("if x > 1 {\nsnuff x\n}", ""), Some(2));
        let each = "if x == 1 {\nbreak\n} else if x == 2 {\ncontinue\n} else if x == 3 {\nsnuff 1\n} else {\ncough 1\n}";
        assert_eq!(of(each, ""), Some(3), "a `cough` is no way of its own");
        assert_eq!(of(&format!("{each}\nx = 1"), ""), Some(3));
        assert_eq!(of("x = 1", " ashtray e {\nx = e\n}"), Some(2));
        assert_eq!(of("cough 1", " ashtray e {\ncontinue\n}"), Some(1));
        assert_eq!(of("cough 1", ""), Some(0));
        // A loop's own ways stay in it, but for a `snuff`.
        let own = "for k in 0..3 {\nif k == 1 {\ncontinue\n}\nif k == 2 {\nbreak\n}\nsnuff k\n}";
        assert_eq!(of(own, ""), Some(2));
        // What an inner `finally` has is there as often as that.
        let inner = "try {\nif x == 1 {\nbreak\n}\n} finally {\nif x == 2 {\nsnuff 5\n}\n}";
        assert_eq!(
            of(inner, ""),
            Some(1 + 3 + 1),
            "one `break`, three `snuff`s, the end"
        );
    }

    #[test]
    fn it_keeps_its_one_block_where_a_copy_would_not_do() {
        let of = |body: &str, finally: &str| {
            copies_of(&format!("try {{\n{body}\n}} finally {{\n{finally}\n}}\n"))
        };
        assert_eq!(of("exhale 1", "exhale 2"), Some(1));
        for makes in [
            "exhale [1].map(pack(x) => x)",
            "pull g() {\nsnuff 1\n}\nexhale g()",
            "if true {\nstick g = pack() {\nsnuff 1\n}\n}",
        ] {
            assert_eq!(of("exhale 1", makes), None, "{makes}");
            // One in the `try` is there once either way.
            assert_eq!(of(makes, "exhale 2"), Some(1), "{makes}");
        }
        let burns = "burn {\nfs.rm(\"a\")\n}";
        assert_eq!((of(burns, "exhale 2"), of("exhale 1", burns)), (None, None));
        // Two an `exhale`: the statement and what it shows.
        let shows = |n: usize| "exhale 1\n".repeat(n);
        assert_eq!(of("exhale 1", &shows(MOST / 2)), Some(1));
        assert_eq!(of("exhale 1", &shows(MOST / 2 + 1)), None);
    }

    /// Looked at twice, each of these would take a hundred times twice as long.
    #[test]
    fn tries_in_tries_are_looked_at_once_each() {
        // A script is lowered on a larger stack than a test has.
        let large = std::thread::Builder::new().stack_size(64 << 20);
        let looked_at = large.spawn(|| {
            // Each `finally` in the body of the next one, and each in the next one's `finally`.
            let deep = 100;
            let body =
                "try {\n".repeat(deep) + "exhale 1" + &"\n} finally {\nexhale 2\n}".repeat(deep);
            assert_eq!(copies_of(&(body + "\n")), Some(1));
            let last =
                "try {\nexhale 1\n} finally {\n".repeat(deep) + "exhale 2" + &"\n}".repeat(deep);
            // From some depth on the copies would double each time.
            assert_eq!(copies_of(&(last + "\n")), None);
        });
        looked_at.expect("a thread").join().expect("each once");
    }
}
