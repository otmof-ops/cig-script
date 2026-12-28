#!/bin/sh
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
#
# static-pie.sh ARGUMENT...: links a static program that may lie at any address (decision 0026).
#
# cig's Linux releases are static, and a program that is loaded at another address each time is
# harder to attack. rustc links such a one for x86-64. For the two ARM targets it knows of none
# (a target's `static-position-independent-executables`, Rust 1.99.1), and links a program that
# always lies at the same place. Its code may lie anywhere all the same, and the toolchain brings
# the files such a program starts with, which move its addresses to where it was loaded. So this
# stands between rustc and the C compiler that links: it takes those files for the others, and
# asks the linker for the program that rustc did not ask for.
#
# CIG_STATIC_PIE_CC names that C compiler (`cc`).
set -eu
n=$#
while [ "$n" -gt 0 ]; do
  a=$1
  shift
  n=$((n - 1))
  case $a in
    */crt1.o) a=${a%crt1.o}rcrt1.o ;;
    */crtbegin.o) a=${a%crtbegin.o}crtbeginS.o ;;
    */crtend.o) a=${a%crtend.o}crtendS.o ;;
    # Beside `-static`, which stays: no other library, and nobody asked to load it. The
    # constants lie in pages that can't be run, which GNU's linker does by itself for x86-64.
    -no-pie) a=-Wl,-pie,--no-dynamic-linker,-z,text,-z,separate-code ;;
  esac
  set -- "$@" "$a"
done
exec "${CIG_STATIC_PIE_CC:-cc}" "$@"
