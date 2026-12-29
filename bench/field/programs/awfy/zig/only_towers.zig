// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//
// Towers alone: the harness with one program in it.
pub const Only = @import("towers.zig").Towers;
pub const name = "Towers";
pub const main = @import("harness.zig").main;
