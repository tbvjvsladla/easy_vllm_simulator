#!/bin/bash
# `manifest_contract` (the retired `manifest_contract.py` command line: `[-h] [--topology T] [--repo R] [--require-flag] [--json]
# [--self-test]`) through the node-local Rust executable: every shape — the Flag-gate reader, `--self-test`, `-h` and argparse's
# usage errors — is answered natively; no shape starts Python. Installation and build are explicit operations; a missing
# executable is an explicit exit 127 with guidance, never the exit 4 / 3 of the Flag contract.
set -euo pipefail
# Builtins only. The caller's PATH is handed unchanged to the native `git` probe, which handles a missing git.
SELF="${BASH_SOURCE[0]}"
case "$SELF" in */*) SDIR_RAW="${SELF%/*}"; [ -n "$SDIR_RAW" ] || SDIR_RAW=/ ;; *) SDIR_RAW=. ;; esac
SDIR="$(cd "$SDIR_RAW" && pwd -P)"
BIN="${MANIFEST_CONTRACT_BIN:-$SDIR/../../adversarial-benchmark/rust/target/release/manifest_contract}"
if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  printf '[manifest_contract] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BIN" >&2
  printf '[manifest_contract] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$SDIR/../../adversarial-benchmark/scripts/build_rust.sh" >&2
  if [ ! -e "$BIN" ]; then
    exit 127
  fi
  exit 126
fi
# Before this launcher changes anything it records the CALLER's value of each plumbing variable (and only those): the native program
# hands them back to its `git` child. A missing carrier means the caller had the variable unset.
export MANIFEST_CONTRACT_CALLER_ENV=1
for suffix in COMPAT_OWNER PUBLIC_ARGV0 PYTHON VALIDATE_ONLY; do
  plumbing="MANIFEST_CONTRACT_$suffix"
  carrier="MANIFEST_CONTRACT_CALLER_$suffix"
  if [ -n "${!plumbing+x}" ]; then
    export "$carrier=${!plumbing}"
  else
    unset "$carrier"
  fi
done
# `MANIFEST_CONTRACT_VALIDATE_ONLY=1` is an availability check for callers that must stop before their first side effect: it
# returns 0 here, after the file and executable-bit checks, without any native or Python business. It proves the runtime is
# present, not that it is healthy; every other value (and every argument shape) routes exactly as before.
if [ "${MANIFEST_CONTRACT_VALIDATE_ONLY:-}" = 1 ]; then
  exit 0
fi
unset MANIFEST_CONTRACT_VALIDATE_ONLY
# The program path the traceback frames name (the reviewed original's location beside this launcher — its location, not user
# intent; the file itself need not exist). No interpreter variable is honoured any more: every shape is native.
export MANIFEST_CONTRACT_COMPAT_OWNER="${MANIFEST_CONTRACT_COMPAT_OWNER:-$SDIR/manifest_contract.sh}"
unset MANIFEST_CONTRACT_PYTHON MANIFEST_CONTRACT_COMPAT_PYTHON MANIFEST_CONTRACT_PUBLIC_ARGV0
exec "$BIN" "$@"
