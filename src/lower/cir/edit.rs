// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! What a pass is handed in place of the module (cig-script#339): all of it
//! to read, and to write only through a call that notes what was lent. The
//! checks after a pass look at what is noted and take the rest as the
//! module they verified last, so what a pass could change without a note
//! has to be nothing. That is held here by the compiler, not asked for in
//! a comment: the fields below are this file's own, a pass reads through
//! `Deref` and so through a shared borrow, and nothing in a `Module`
//! changes behind one.

use super::ir::{Block, Module, ValueInfo};
use super::verify::Trace;

/// A module as a pass holds it.
///
/// A pass reads first and asks for a body only once it has something to
/// write there: a function it asks for is checked again, whether it was
/// changed or not.
///
/// ```
/// use cigscript::lower::cir::pass::{Edit, Pass};
/// struct Empty;
/// impl Pass for Empty {
///     fn name(&self) -> &'static str {
///         "empty"
///     }
///     fn run(&self, m: &mut Edit<'_>) {
///         if !m.funcs[0].body.instrs.is_empty() {
///             m.body_mut(0).block.instrs.clear();
///         }
///     }
/// }
/// ```
///
/// The same pass writing to what it was lent to read is not compiled:
///
/// ```compile_fail,E0596
/// use cigscript::lower::cir::pass::{Edit, Pass};
/// struct Empty;
/// impl Pass for Empty {
///     fn name(&self) -> &'static str {
///         "empty"
///     }
///     fn run(&self, m: &mut Edit<'_>) {
///         if !m.funcs[0].body.instrs.is_empty() {
///             m.funcs[0].body.instrs.clear();
///         }
///     }
/// }
/// ```
pub struct Edit<'m> {
    module: &'m mut Module,
    /// The trace the pass is judged against: a function's part of it is
    /// taken here, before the function is lent for writing.
    before: &'m mut Trace,
    changes: Changes,
}

/// A function's body, lent for writing: its blocks, and the records of the
/// values they define. What other functions and the module's own rules
/// read of a function (its number, its kind, its captures, its parameters,
/// its flag) is not in it.
pub struct Body<'a> {
    pub block: &'a mut Block,
    pub vals: &'a mut Vec<ValueInfo>,
}

/// What a pass was lent for writing.
#[derive(Default)]
pub struct Changes {
    /// The functions whose bodies were lent, by their place in
    /// `Module::funcs`, in the order they were asked for. One asked for
    /// twice is here twice.
    bodies: Vec<u32>,
    /// The module was lent whole.
    whole: bool,
}

impl<'m> Edit<'m> {
    /// `module` with nothing noted yet. One is made for each run of a
    /// pass, so a note is never carried from one pass to the next.
    pub(super) fn new(module: &'m mut Module, before: &'m mut Trace) -> Edit<'m> {
        Edit {
            module,
            before,
            changes: Changes::default(),
        }
    }

    /// The body of the function at `at`, noted as changed.
    pub fn body_mut(&mut self, at: usize) -> Body<'_> {
        // Once the module was lent whole, its trace is whole too, and
        // what is at `at` now may not be what was traced.
        if !self.changes.whole {
            self.before.have(self.module, at);
        }
        let f = &mut self.module.funcs[at];
        self.changes.bodies.push(at as u32);
        Body {
            block: &mut f.body,
            vals: &mut f.vals,
        }
    }

    /// The whole module: the variables, the counters, the list of
    /// functions and what a function is beside its body. All of it is
    /// noted as changed, and every check runs over all of it again.
    pub fn module_mut(&mut self) -> &mut Module {
        if !self.changes.whole {
            self.before.have_all(self.module);
            self.changes.whole = true;
        }
        self.module
    }

    /// What was lent for writing since this was made.
    pub(super) fn into_changes(self) -> Changes {
        self.changes
    }
}

impl std::ops::Deref for Edit<'_> {
    type Target = Module;

    fn deref(&self) -> &Module {
        self.module
    }
}

impl Changes {
    /// Was nothing lent for writing? The module is then the one the pass
    /// was handed.
    pub(super) fn is_none(&self) -> bool {
        !self.whole && self.bodies.is_empty()
    }

    /// Was the module lent whole?
    pub(super) fn is_whole(&self) -> bool {
        self.whole
    }

    /// The functions whose bodies were lent.
    pub(super) fn bodies(&self) -> &[u32] {
        &self.bodies
    }
}
