#!/bin/bash
# bench_signals.sh — 벤치 루프의 내용 신호(plan_26120919 lane C): bench 정체 판정(stall) · lite ② 사인 판독(server-death:
#   열벽 사살 vs 서버 응답 실패) · 다중 엔드포인트 lite 집계(lite-aggregate). 판정 본체는 Rust `bench_signals`.
# Explicit node-local build is required before execution.
set -euo pipefail
SDIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$SDIR/../../../.." && pwd)"
BINARY="${BENCH_SIGNALS_BIN:-$SDIR/../rust/target/release/bench_signals}"
if [ ! -f "$BINARY" ] || [ ! -x "$BINARY" ]; then
  printf '[bench_signals] ERROR Rust 실행파일이 없다/실행 불가: %s\n' "$BINARY" >&2
  printf '[bench_signals] 먼저 Terraform Rust install/check 후 실행: bash %q\n' "$SDIR/build_rust.sh" >&2
  if [ ! -e "$BINARY" ]; then
    exit 127
  fi
  exit 126
fi
export BENCH_SIGNALS_REPO_ROOT="${BENCH_SIGNALS_REPO_ROOT:-$REPO}"   # stall --best-out/--campaign-cell 의 저장소 기준
exec "$BINARY" "$@"
