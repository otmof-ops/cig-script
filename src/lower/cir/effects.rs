// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! What the prelude's names are, and which stdlib calls are effects.

use super::ir::OpKind;

/// The op an effectful stdlib call is. Every builtin whose effect needs a
/// burn has one (a test walks the catalogue), so a new effect cannot lower
/// to a plain call unseen.
pub fn kind_of(callee: &str) -> Option<OpKind> {
    Some(match callee {
        "fs.write_text" | "json.save" | "csv.write" => OpKind::Write,
        "fs.append_text" => OpKind::Append,
        "fs.mkdir" => OpKind::Mkdir,
        "fs.rm" => OpKind::Rm,
        "fs.cp" => OpKind::Cp,
        "fs.mv" => OpKind::Mv,
        "proc.run" | "proc.text" | "proc.lines" | "proc.json" | "proc.csv" | "proc.kv"
        | "proc.pipe" | "proc.shell" => OpKind::Hop,
        "proc.apply_layer" => OpKind::LayerApply,
        "proc.discard_layer" => OpKind::LayerDiscard,
        "env.set" => OpKind::EnvSet,
        "env.unset" => OpKind::EnvUnset,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_effect_in_the_stdlib_has_an_op() {
        let mut missing = Vec::new();
        for (_, rows) in crate::stdlib::catalogue() {
            for (name, effect, _, _) in rows {
                if effect.needs_burn() && kind_of(name).is_none() {
                    missing.push(name);
                }
            }
        }
        assert!(
            missing.is_empty(),
            "effects with no burn.op kind: {missing:?}"
        );
    }
}
