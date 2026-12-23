# §2.5.2 Rust 설치·빌드·기동

새 Linux PC와 기존 노드의 Rust pin 변경·도구 결손을 이 절차로 처리한다. HW Flag와 독립된 하네스 실행환경이다.
main 및 등록된 sub가 각자 실행하며, topology별 서브 역할·기존 승인·캠페인·native 권한을 보존한다.
버전·컴포넌트·지원 target의 정본은 `scripts/rust_toolchain.pin`이다.

## Claude·Codex·agy 권한 설치

처음 설치할 때와 업데이트를 받은 뒤 각 노드 사용자가 프로젝트 루트의 일반 사용자 터미널에서 실행한다.
먼저 이 노드의 manifest와 Rust 빌드를 준비한다. 메인에서는 원장 승인 후
`bash skills/terraforming_node/scripts/space_ledger.sh --render-main-staging`을 실행한다.
서브에서는 메인이 렌더한 공식 오버레이를 받은 뒤 manifest 자기 조립 및 감독 대조까지 마친다.
메인 스킬 본문이나 메인 manifest를 복사하지 않는다.

서브의 기존 `/etc/claude-code/hooks/guard-settings.sh`는 교체하지 않는다. 배포본에 이 파일의 원본이 없다.
새 서브에서는 운영자가 승인한 훅을 검토한 뒤 `$HOME/guard-settings.sh`에 준비한다.
기존 훅이나 링크가 있으면 직접 점검하고 아래 신규 설치를 건너뛴다. 상위 디렉터리는 없을 때만 만든다.
다음 블록은 **새 서브에서만** 실행한다. 실패하면 중단한다.

```bash
(
  set -eu
  d=/etc/claude-code
  src="$HOME/guard-settings.sh"
  test -f "$src" && test ! -L "$src" || exit 1
  test ! -L "$d/hooks/guard-settings.sh"
  test ! -e "$d/hooks/guard-settings.sh"
  sudo -v
  for p in "$d" "$d/hooks"; do
    test ! -L "$p"
    if [[ -e $p ]]; then
      [[ -d $p && $(stat -c '%u:%g:%a' "$p") == 0:0:755 ]]
    else
      sudo -n /usr/bin/install -d -o root -g root -m 0755 "$p"
    fi
  done
  sudo -n /usr/bin/install -o root -g root -m 0755 "$src" "$d/hooks/guard-settings.sh"
)
```

### single 메인의 agy 삭제 규칙 갱신

기존 등록을 유지한다. 메인 사용자가 `space_gate`, `scoped_rm`, `space_ledger`를 같은 버전으로 빌드하고
위 렌더 명령과 `bash skills/terraforming_node/scripts/space_ledger.sh --check-main-staging`을 실행한다.
아래 공통 명령으로 설치하기 전에 agy 설정의 차이와 훅 경로를 확인한다.
이 변경만 적용할 때는 `bash skills/terraforming_node/scripts/scoped_rm.sh -- <절대경로 하나>`의
허용 규칙과 추가 인자 차단 규칙만 생긴다. 프로젝트 루트에서만 호출한다. 훅은 링크를 거부하고
런처는 기존 원장으로 삭제 여부를 판정한다. 미등록은 held, 보호 경로는 forbidden이다.
다른 차이가 있으면 중단한다. 복구할 때는 이전 버전으로 다시 렌더하고 같은 절차로 비교 후 적용한다.
적용 후 미리보기에서 변경이 없는지 확인한다.

### 양쪽 공통 명령

```bash
probe=skills/terraforming_node/rust/target/release/harness_permission_probe
"$probe" --install-permissions
```

위 명령은 읽기 전용이다. 표시된 `permission_staging/main` 또는 `permission_staging/<topology>`와
활성 경로를 확인한다. `create`는 신규 설치, `update`는 이전 설치본의 갱신이다.
바뀔 파일은 직접 열어 검토하고 기존 파일과는 로컬에서 `diff -u`로 비교한다. 설정 내용은 공유 로그에 복사하지 않는다.
메인은 Claude 설정, Codex config와 main.rules, agy 설정과 hooks를 점검한다.
서브에서는 sub.rules를 쓰며 시스템 managed 설정과 space_gate도 확인한다.

```bash
"$probe" --install-permissions --apply
```

사용자가 `APPLY`를 입력한다. 일반 파일은 사용자로 설치한다. 서브의 시스템 설정이 바뀔 때만
sudo 인증을 한 번 요청한다. 이때 기존 관리 훅과 다른 로컬 설정은 보존한다.
모두 일치해도 첫 적용으로 Git 관리 디렉터리의 installed-permissions에 기준을 기록한다.
서브는 배달 커밋을, 메인은 비추적 생성물의 비교용 바이트를 기록한다. 인증 정보는 저장하지 않는다.
재실행하면 일치하는 파일은 건너뛴다. 변경 후 세 하네스가 모두 match인지 확인한다.

### 한 번 인증하고 선택한 시스템 작업을 함께 수행하기

**Flag 발급 후 L1까지 선택한 경우**에는 일반 적용 명령 대신 다음 Bash 블록을 프로젝트 루트에 붙여넣는다.
설정 미리보기와 L1 미리보기를 각각 확인한다. L1을 선택하지 않으면 위 공통 명령만 실행한다.
새 서브 훅 준비 직후에는 같은 터미널에서 인증이 유효한 동안 `sudo -v`가 이를 재사용한다.
일반 권한만 설치할 때도 이미 인증했다면 `"$probe" --install-permissions --apply --authenticated`를 쓸 수 있다.

```bash
(
  set -eu
  probe=skills/terraforming_node/rust/target/release/harness_permission_probe
  preview=$("$probe" --install-permissions)
  printf '%s\n' "$preview"
  case "$preview" in
    "permission_staging/main "*)
      bb=skills/terraforming_node/scripts/node_blackbox
      manifests=()
      for t in single multi; do
        if [[ -f output/$t/manifest.yaml ]]; then manifests+=("output/$t/manifest.yaml"); fi
      done
      [[ ${#manifests[@]} == 1 ]] || { echo '메인 manifest 단일 확인 필요'; exit 1; }
      manifest=${manifests[0]} ;;
    "permission_staging/single "*|"permission_staging/multi "*)
      bb=runtime/node_blackbox
      selected_stage=${preview%% *}
      manifest=output/${selected_stage##*/}/manifest.yaml ;;
    *) echo '역할 확인 실패'; exit 1 ;;
  esac
  [[ -f $manifest && ! -L $manifest && -x $bb/install_node_blackbox.sh && -x $bb/verify_node_blackbox.sh ]]
  printf '설정 검토 및 Flag 확인 후 계속하려면 YES 입력 (%s) ' "$manifest"
  read -r ok
  [[ $ok == YES ]] || exit 1
  sudo -v
  "$probe" --install-permissions --apply --authenticated
  sudo -n bash "$bb/install_node_blackbox.sh" --level=L1 --manifest "$manifest"
  printf '서비스·감시기·로그 수집·캐시 헬퍼 변경을 적용하려면 L1 입력 '
  read -r ok
  [[ $ok == L1 ]] || exit 1
  sudo -n bash "$bb/install_node_blackbox.sh" --apply --level=L1 --manifest "$manifest"
  bash "$bb/verify_node_blackbox.sh" --check
)
```

인증 만료나 부분 실패 시 이후 작업을 중단한다. 완료된 경로를 확인하고 원인을 해결한 뒤
다시 미리보기부터 진행한다. 시스템 작업이 남았으면 같은 터미널에서 다시 인증한다.
`CONFLICT`나 링크 오류가 나오면 원본을 별도 보존하고 소유자와 경로를 확인한다.
사용자 수정은 검토·병합 후 승인된 원장과 렌더에 반영하거나 관리 대상에서 분리한다.
메인 Codex의 Git 수정은 먼저 검토해 정리한다. 미확인 파일을 강제 교체하지 않는다.
활성 정책 변경 후 새 세션에서 discovery와 실제 permissions 카나리를 각각 수행하고
서브 왕복 및 보고서 검증을 별도로 마친다. 설치 성공만으로 업무 권한을 판정하지 않는다.

## 현재 노드 준비

프로젝트 루트에서 실행한다. `--runtime-home DIR`은 필요한 경우에만 지정한다.

```bash
bash skills/terraforming_node/scripts/rust_bootstrap.sh status
bash skills/terraforming_node/scripts/rust_bootstrap.sh install
bash skills/terraforming_node/scripts/rust_bootstrap.sh check
bash skills/terraforming_node/scripts/rust_bootstrap.sh exec -- cargo --version
```

`status`는 설치된 도구를 읽어 missing/partial/stale/foreign/ready와 원인을 반환한다.
도구 부재는 exit 3이며 검사 단계의 정상 안내다. 설치·복구는 명시 `install`만 수행한다.
`install`은 공식 rustup을 HTTPS로 내려받아 버전 pin, minimal 프로필, rustfmt·Clippy를 준비한다.
이미 유효한 설치면 다시 내려받지 않는다. 버전 변경·중단된 설치는 같은 노드의 rustup으로 복구한다.

기본 설치 위치는 프로젝트 `runtime/rust/`다. helper는 이 아래의 CARGO_HOME·RUSTUP_HOME과 pin을
자식 프로세스에 전달하고 `RUSTUP_AUTO_INSTALL=0`으로 암묵 toolchain 설치를 막는다.
`HOME`·셸 프로필·전역 Rust 기본값·기존 인증은 수정하지 않는다. 새 shell에서 PATH를 수동 설정하거나
`source`하지 않아도 helper의 절대경로와 `exec -- <명령>`을 사용하면 같은 환경이 선택된다.
`exec`가 실행하는 사용자 명령 자체의 네트워크 사용은 그 명령의 계약을 따른다.

`check`는 버전 목록뿐 아니라 임시 C 소스를 `cc`로 컴파일하고 `ar`로 정적 아카이브를 만든 뒤,
외부 Cargo 의존성 없는 Rust 프로젝트를 그 아카이브와 offline 연결해 native 함수를 호출한다.
fmt와 Clippy도 실행하며, 자신의 임시 probe만 정리한다. 이 검사를 통과하지 않은 노드를 Rust 준비 완료로
기록하지 않는다. 별도 ready flag를 만들지 않는다. 실패 시 실제 원인·명령·종료를 testlog에 기록한다.

## 업무 실행파일 빌드·기동

도구체인 검증 뒤에는 **그 노드에 배달된 Rust 업무 패키지**를 빌드한다. main과
`adversarial-benchmark`를 받는 a2a-agent sub는 다음을 수행한다.

```bash
bash skills/adversarial-benchmark/scripts/build_rust.sh
# build_rust.sh는 owner 자체검사 일부(57개 중 30개 실행파일 기동)와 native_health_probes.sh(manifest_contract 비공개 브리지 manifest_tp 2건)를 수행한다. 전수 기동이 아니다.
bash skills/terraforming_node/scripts/build_rust_packages.sh
# 배달된 공유 Q/T library와 recipe P/upstream U 정상 release 실행파일을 빌드하고 순수 native CLI를 기동한다.
```

owner의 build 진입점은 위 helper의 동일 관리 환경으로(상속된 `EASY_VLLM_SOURCE_ROOT` 는 비운다. 프로토타입 빌드는 cargo 를 명시 실행한다) `cargo build --release --locked`를 실행하고
위 자체검사와 native 건강 probe 를 수행한다. 어느 probe 가 실제로 돌았는지는 출력(`[native_probe] RAN/SKIPPED/NOT claimed`)에 남는다. Cargo.lock의 공개 의존성을 첫 빌드 때 내려받을 수 있어야 한다.
캐시가 준비된 환경에서는 `build_rust.sh --offline`을 쓸 수 있으며, 캐시 결손은 실패로 반환한다.
다른 관리 runtime 위치가 필요한 검증은 `--runtime-home DIR`로 명시한다.
Q/T/P/U helper도 `--offline`·`--runtime-home DIR`을 받는다. 실제 manifest의 Cargo metadata에서
required-features 없는 bin 목록을 파생하고 ELF·실행비트를 검사한다. 공유 Q는 B/P/U를 받는 평면에, 역할 정책 T(`rust/role-contract`)는 B/U를 받는
평면에 소스로 동행한다. B만 배달돼도 Q/T가 필요하다. wiki-desk는 도구 평면의 역할에 맞춰 소스와 Q 의존을 받는다. tool_plane에 있는 owner의 manifest나
path dependency가 없으면 빌드·배달은 실패한다. B helper의 자체검사 단계는 유지한다.
모든 생성물은 각 package의 ignored `target/`에 두고, 실행 런처는 컴파일 결과를 직접 기동한다.
일반 기동이 설치/다운로드/컴파일을 수행하거나 Python으로 대체하지 않는다.

기존 `target/`이 있는 노드에 소스를 시각 보존 복사·오버레이한 경우에는 Cargo가 오래된 산출물을
최신으로 볼 수 있다. 새 모듈이 소스에 있는데 빌드가 모듈 부재로 실패하는 등 실제 소스와 빌드 결과가
어긋나면 첫 오류와 파일 시각을 보존하고, 영향 package의 release 산출물만 정리한 뒤 명시 빌드를 한다.
예를 들어 B의 `sweep-stop` 캐시를 정리하는 명령은 다음과 같다.

```bash
bash skills/terraforming_node/scripts/rust_bootstrap.sh exec -- \
  cargo clean -p sweep-stop --release \
  --manifest-path skills/adversarial-benchmark/rust/Cargo.toml \
  --target-dir skills/adversarial-benchmark/rust/target
bash skills/adversarial-benchmark/scripts/build_rust.sh --offline
```

새 checkout이나 시각 문제가 없는 빌드에는 이 정리가 필요하지 않다. 다른 owner는 해당 package·manifest·
target 경로를 사용한다. 소스·lockfile·노드의 의존성 cache나 전역 Rust 설정을 지우지 않는다. 재빌드 뒤에도
실패하면 그 원인을 반환하며, 일반 기동에서 자동 정리·재시도·Python 대체를 하지 않는다.

B의 노드 식별자 호출에 필요한 `node_identity_resolve`도 같은 `build_rust.sh`가 정상 실행파일로 함께
빌드한다. 새 PC와 sub에는 helper의 소스를 B 및 Q/T와 함께 전달하고 각 노드에서 컴파일한다.
helper 부재 오류는 이 명시 빌드 경로로 복구한다. 기존 `node_identity.sh`는 installer의 source 및
다른 소비자를 위한 호환 경로로 유지한다.

토폴로지 해소도 같은 B 빌드에서 `topology_parity`·`topology_parity_api`를 일반 실행파일로 함께 만든다.
`resolve_topology.sh`·`resolve_topology_api.sh`의 기본 호출은 이 노드에서 빌드한 Rust helper를 사용한다.
helper가 없으면 명시 빌드 필요 오류로 반환하며, 일반 기동이 설치·컴파일·Python 대체를 시작하지 않는다.

T의 `topology_parity` 판정은 Rust 라이브러리가 처리한다. 캠페인 판정은 해당 체크아웃의
`campaign_init.sh`가 있을 때 수행한다. 퇴역한 Python 캠페인 파일만 있는 체크아웃은 상태 2로 거부한다.

`resolve_topology.sh`·`resolve_topology_api.sh`에 `RESOLVE_TOPOLOGY_PYTHON`을 비어 있지 않게 지정하면 Python을 대신 실행하지 않고
이름 붙은 설정 오류(퇴역한 경로)로 멈춘다. 새 PC에서 이 값을 채우지 않는다.

반복 수와 프리셋의 캠페인 조회도 같은 B 빌드의 `repeat_axis`·`repeat_axis_api`·`bench_preset`·
`bench_preset_api` 실행파일을 사용한다. 네 shell 진입점(`repeat_axis.sh`·`repeat_axis_api.sh`·`bench_preset.sh`·`bench_preset_api.sh`)은
저장소 루트만 전달하고, 캠페인 조회는 공유 T(`role_contract::campaign`)가 같은 Rust 프로세스 안에서 답한다.
체크아웃에 `terraforming_node/scripts/campaign_init.sh`가 정규 파일로 있으면 조회기가 설치된 것으로 본다.
옛 설정 `REPEAT_AXIS_CAMPAIGN_ADAPTER`·`REPEAT_AXIS_PYTHON`·`REPEAT_AXIS_COMPAT_ADAPTER`와 그 adapter는 쓰지 않는다(값이 있어도 읽지 않는다 · plan_26111615).
Rust 기본 경로의 오류가 발생하면 Python으로 재시도하지 않는다. 임시 검증 probe는 배포하지 않는다.

`campaign_init.sh` 런처(옛 `campaign_init` 명령줄)는 같은 B 빌드의 `campaign_init` 실행파일로 모든 인자 형태를 처리한다.
읽기 두 형태(`--active`, `--derive KIND [--cell|--sweep|--context|--campaign-id VALUE]...`)·모든 writer·수명 동사·`--selftest`·`-h`·사용 오류.
어떤 형태도 Python을 시작하지 않는다. 호출부(`broad_search.sh`·`fetch_sub_docs.sh`)는 이 런처를 부른다. 런처는 실행파일이 없거나
실행 불가면 종료 상태 2와 빌드 안내를 반환하고, 체크아웃 루트를 파생할 프로그램 위치 `CAMPAIGN_READ_COMPAT_OWNER`(기본 이 런처)를
전달하며, 인터프리터 변수 `CAMPAIGN_READ_PYTHON`·`CAMPAIGN_READ_COMPAT_PYTHON`은 지운다. 네이티브 처리 중의 거절·미처리 예외·
인코딩 실패·쓰기 실패는 Python으로 재시도하지 않는다. `CAMPAIGN_READ_ROUTE_OBSERVER=<파일>`은 실행마다 경로·결과·PID를 JSON 한 줄로
업무 출력 밖에 남긴다.

`manifest_contract.sh` 런처(옛 `manifest_contract` 명령줄 `[-h] [--topology T] [--repo R] [--require-flag] [--json] [--self-test]`)는
같은 B 빌드의 `manifest_contract` 실행파일로 모든 형태(Flag 게이트 판정·`--self-test`·`-h`·사용 오류)를 처리하며 Python을 시작하지 않는다.
호출부(`run_bench.sh`·`lite_bench.sh`의 Flag 게이트 두 지점)는 게이트 판정 전에 `MANIFEST_CONTRACT_VALIDATE_ONLY=1`로
가용성을 한 번 확인하고, 런타임이 없으면 런처의 안내를 보이며 종료 상태 2를 전파한다(게이트 호출은 출력과 상태를 버리고 비0을
모두 info-only 4로 읽으므로 부재가 "Flag 미발급"으로 가려지지 않게 한다). 런처는 traceback 프레임이 이름 붙일 프로그램 위치
`MANIFEST_CONTRACT_COMPAT_OWNER`(기본 이 런처)만 전달하고 인터프리터 변수(`MANIFEST_CONTRACT_PYTHON`·`MANIFEST_CONTRACT_COMPAT_PYTHON`)는
지운다. `MANIFEST_CONTRACT_ROUTE_OBSERVER=<파일>`이 실행마다 한 줄을 남긴다. 네이티브 처리가 시작된 뒤에는 재시도하지 않는다.
거절·미처리 예외 traceback·인코딩/쓰기 실패는 네이티브가 답한다.
프로세스 안 판정 사용자(`render_sub_env`·`publish_install_request`·`render_dockerfile`·claim predicates)는 Rust로 옮겨 공유 T
`role_contract::manifest_gate`를 직접 링크하므로 이 실행파일을 부르지 않는다. 실행파일의 비공개 브리지(`MANIFEST_CONTRACT_BRIDGE`, 타입 그래프 JSON)는
런처를 그대로 지나 실행파일에 닿으며, 지금 부르는 곳은 B 의 건강 probe `native_health_probes.sh`(manifest_tp 2건)다.
노드에서 빌드한 ELF 를 복사해 배포하지 않는다.

턴 예산 선언 검증기의 공개 CLI 는 `terraforming_node/scripts/turn_budget.sh` 런처 → 메인 전용 크레이트 `adversarial-benchmark/rust-main`(서브 배달 ✗ · `build_rust_packages.sh` 빌드)의 `turn_budget` 실행파일이다(순수 업무는 공유 T `role-contract::turn_budget`). 예전의 Python importer(`relay`·`bootstrap_canary`)는 Rust 로 옮겨 같은 T 라이브러리를 직접 링크하므로 이 실행파일을 거치지 않는다. 실행파일이 없거나 실행 불가면 런처가 상태 2 와 빌드 안내로 **먼저** 실패하며 Python 대체 경로는 없다. 소유자 경로 미설정·모델링되지 않은 텍스트 프로필은 업무 전에 보이는 제어 실패(상태 2)이고 `TURN_BUDGET_ROUTE_OBSERVER=<파일>` 이 실행마다 경로·PID 를 JSON 한 줄로 남긴다. 기본 스키마는 `TURN_BUDGET_OWNER_PATH`(기본 이 런처의 위치)의 어휘적 위 네 단계이며 호출마다 다시 읽는다. 실행파일의 비공개 브리지(`TURN_BUDGET_BRIDGE`)는 남아 있으나 그것을 부르던 Python 어댑터는 원본과 함께 지워졌다.

`scan_node.sh` 런처는 같은 B 빌드의 `scan_node` 실행파일로 스캐너 전체를 처리한다: P1(순수 판정·manifest 조립·파일 판독, 공유 T `role-contract::scan_node`·`scan_node_manifest`·`scan_node_files`), P2 probe(`role-contract::scan_node_probe` · 실제 호스트 명령), 명령줄(옛 argparse 인터페이스 · `--emit-manifest` 게이트·인터커넥트 스캔·피어 검사), `--self-test`(`role-contract::scan_node_selftest`), 자기 검사 `--p1-self-check`(내장된 저장 raw · `build_rust.sh` 가 빌드 뒤 실행 · `verify_distribution` 의 `terraform_scan_p1_native_selfcheck`). `verify_distribution` 의 `terraform_scan_selftest_legacy` 도 같은 런처의 `--self-test` 다. 런처는 실행파일이 없거나 실행 불가·ELF 가 아니면 상태 2 와 빌드 안내로 **먼저** 실패하며 Python 경로·compat 원본 소유자는 없다. 실행파일 복사·일반 시작 중 암묵 빌드는 없다. 두 경계는 명시 인자다: 파일은 실제 OS, 시계는 시스템 로컬 시간대의 `%Y%m%d%H`(`localtime_r`). 업무가 던진 예외는 traceback 표지와 마지막 `Class: message` 줄만 낸다(프레임 미재현). 비공개 브리지(`SCAN_NODE_BRIDGE`)·`SCAN_NODE_ROUTE_OBSERVER` 는 실행파일에 남아 있으나 그것을 부르던 Python 어댑터는 지워졌고, 지금 프로세스 안 사용자(claim predicates)는 T 라이브러리를 직접 링크한다. 정책 문구 바인딩은 T·B Rust 소스(`scan_node_manifest.rs`·`scan_node_cli.rs`)를 읽는다.

호출부의 가용성 확인: `CAMPAIGN_READ_VALIDATE_ONLY=1`은 런처의 조건부 환경 변수로, 같은 ELF·실행 비트 검사 뒤에
네이티브·Python 업무 없이 0을 반환한다(값 1일 때만 · 다른 값과 모든 인자 형태는 종전 경로). 호출부 둘(`broad_search.sh`의
`cell` 분기, `fetch_sub_docs.sh`)은 첫 캠페인 읽기·부작용(서빙·측정·서브 접속) 전에 이것을 한 번, stderr 를 버리지
않고 호출하며 실패 상태를 그대로 전파한다. 런타임이 있으면 이후 업무 오류·대체 처리는 종전과 같다. 이는 가용성 확인이며
건강 증명이 아니고, 실행파일 경로를 호출부에 복제하지 않는다.

역할 정책 T는 Q에만 의존하며, B와 U가 같은 정책 라이브러리를 사용한다. U 빌드는
`node_role_contract`와 `upstream_role_api`를 포함한 일반 실행파일을 Cargo metadata에서 파생한다.
메인의 직접 런처는 다음과 같다.

```bash
bash skills/terraforming_node/scripts/node_role_contract.sh --help
```

U를 배달받은 서브는 전체 terraforming 스킬을 받지 않아도 자기 노드에서 빌드한 실행파일을 기동한다.

```bash
skills/upstream-version-watch/rust/runtime/target/release/node_role_contract --help
```

이 직접 기동은 설치·빌드·Python 역할 판정으로 대체하지 않는다. Python bootstrap/import 경로는 없다(원본 역할 CLI 는 bf23f11e 에서 지워졌다).
최초 install/check/build 는 역할 실행파일을 요구하지 않으며(`build_rust_packages.sh` 는 U 를 빌드한 뒤에야 `node_role_contract --help` 를 기동한다),
역할 판정은 U 빌드 뒤에만 쓴다. 빌드 전 클론에서 런처는 상태 2 로 멈춘다(아래 「명령 순서와 ELF 의존」).

HTTP/TLS를 쓰는 Rust 업무 의존성도 같은 Cargo.lock과 노드별 관리 cache에 포함한다.
첫 공개 의존성 fetch와 업무 중 upstream 조회는 별개 실행으로 기록한다. main의 cache나 인증을
새 PC·sub에 복사하지 않으며, 명시 첫 빌드에서 필요한 의존성을 준비한 뒤 offline 빌드를 확인한다.
TLS는 그 노드의 신뢰 저장소와 해당 프로세스에 선언된 CA/proxy 환경을 사용한다. 임시 검증 CA는
검사 자식 환경에만 전달하고 전역 trust나 TLS 검증을 바꾸지 않는다. 단위 self-test의 주입 응답은
실제 HTTPS 기동 증거가 아니므로 업무의 실제 HTTP 경로를 별도로 확인한 범위를 testlog에 남긴다.

배포 소스의 HTTPS 회귀 검사는 실행 시 임시 CA를 만드는 `openssl` 실행파일과 loopback 소켓을 사용한다.
새 PC·sub에서 이 검사를 수행하기 전에 `openssl version`을 확인한다. 결손이면 기존 호스트 전제조건
request 절차로 필요한 도구를 준비하고 실제 검사를 회수한다. Rust 업무 실행파일의 운영 TLS는 Rust로
동작하며 OpenSSL 개발 라이브러리나 Python 실행을 런타임 대체로 요구하지 않는다.

tool_plane이 런타임 스킬 0종인 ray-worker sub는 이 업무 패키지 빌드가 적용되지 않는다.
도구체인 install/check는 그 노드에도 적용한다. 실제 전달 대상에 owner 패키지가 있어야 하는데
없거나 lockfile/빌드/기동 검사가 실패하면 해당 하네스 배포 완료로 기록하지 않는다.
Rust/C probe 통과는 어플리케이션 이행 완료가 아니다.

## 명령 순서와 ELF 의존 (새 클론)

Rust 설치(`rust_bootstrap.sh install|check`)는 어떤 검증기·Flag·ELF 에도 의존하지 않는다. 순환이 없다. 호스트에는 `/bin/bash` 와 이 helper 가 직접 부르는 외부 명령이 있어야 한다: coreutils(`uname`·`head`·`tr`·`cat`·`env`·`realpath`·`mktemp`·`mkdir`·`rm`·`chmod`) · `grep` · `sed` · `awk`, 그리고 install 의 `curl`·`sha256sum`, check/설치 링크의 `cc`·`ar`(`ldd` 는 있을 때만 musl 판별에 쓴다). 최소 호스트라는 주장이 아니라 **실제 선행조건 목록**이며, 쓰기 직전의 가드가 부족한 도구를 이름으로 알리고 rc 4 로 멈춘다(호스트 전수 스캔은 하지 않는다). 스크립트 위치는 `dirname` 없이 bash 내장(`BASH_SOURCE`·`cd`·`pwd`)으로 해소하며 `/` 직하 절대경로도 처리한다. 이 규약은 `rust_bootstrap.sh`·`build_rust.sh`·`build_rust_packages.sh`·`native_health_probes.sh` 와 네 launcher(`scan_node.sh`·`turn_budget.sh`·`campaign_init.sh`·`manifest_contract.sh`)에만 적용된다(기존 다른 스크립트는 그대로 `dirname` 을 쓴다). 표의 "ELF 필요" 명령은 해당 노드에서 정상 빌드를 마친 뒤에만 쓴다. 없으면 상태 2 의 빌드 안내로 눈에 띄게 실패하며 Python 대체는 없다. 진입 명령도 ELF 가 필요하므로 새 클론의 순서는 **설치 → 빌드 → 진입**이다(§0.5 토폴로지 인터뷰는 명령이 아니라 판단이므로 그 앞에 와도 된다). 빌드 전 클론에서 세 진입 런처는 업무 없이 상태 2 로 멈춘다: `scan_node.sh` 는 `[scan_node] ERROR Rust 실행파일이 없다/실행 불가: <adversarial-benchmark/rust/target/release/scan_node>` 와 `build_rust.sh` 안내, `node_role_contract.sh` 는 `[node_role_contract] ERROR normal Rust ELF missing/non-executable: <upstream-version-watch/rust/runtime/target/release/node_role_contract>`(빌드 안내 없음), `topology_parity.sh` 는 `[topology_parity] ERROR Rust 실행파일이 없다/실행 불가: <adversarial-benchmark/rust/target/release/topology_parity>`(빌드 안내 없음).

| 단계 | 명령 | Rust ELF |
|---|---|---|
| 설치 | `rust_bootstrap.sh install → check` | 불필요 |
| 빌드 | `build_rust.sh`(B) → `build_rust_packages.sh`(terraforming_node/rust · 메인 전용 terraforming_node/rust-main · Q/T 라이브러리 · P · U · 메인 전용 upstream rust/runtime-main · 정책 crate) | 산출. 메인 전용 두 crate 는 `Cargo.toml` 의 `[package.metadata.easy-vllm] plane = "main"` 선언으로 서브 렌더에서 빠진다 |
| 진입 | `scan_node.sh --topology single\|multi [--emit-manifest]` · `node_role_contract.sh` · `topology_parity.sh` | **B**(`scan_node`·`topology_parity`, `build_rust.sh`) · **U**(`node_role_contract`, `build_rust_packages.sh`). 빌드 전 클론에서는 셋 다 업무 없이 상태 2 로 멈춘다(아래) |
| 진입(조건부 preflight) | `staleness_gate.sh` | **terraforming_node/rust-main**(`staleness_gate` ELF · `build_rust_packages.sh`) |
| 서브 manifest·렌더 | `scan_node.sh --assemble-sub-manifest|--confirm-sub-manifest`(서브 자기조립·확인 적기) · `render_sub_env.sh --verify-sub-assembly`(메인 감독 대조) · `render_sub_env.sh --self-test` · `render_dockerfile.sh` · `publish_install_request.sh` | **B**(`scan_node`) · **terraforming_node/rust-main**(`render_sub_env`·`publish_install_request`) · **U**(`render_dockerfile`), 계약 판정은 각 ELF 안의 T `role_contract::manifest_gate` |
| 카나리·위임 | `bootstrap_canary.sh --phase discovery\|permissions` · `relay.sh` | **terraforming_node/rust-main**(`bootstrap_canary`·`relay` ELF · 턴 예산은 그 안의 T `role_contract::turn_budget`) |
| 벤치 Flag 게이트 | `run_bench.sh` · `lite_bench.sh` (`manifest_contract.sh`) | **manifest_contract**(B · 그 노드) |
| 정책·배포 검사 | `claim_predicates.sh` · `verify_distribution.sh` 의 render/turn_budget/relay/canary/scan 자체검사 | **policy-predicates**(`claim_predicates`) · **policy-distribution**(`verify_distribution`) · 그리고 자체검사 목록이 부르는 각 런처의 ELF(B `manifest_contract`·`scan_node` · adversarial-benchmark/rust-main `turn_budget` · terraforming_node/rust `render_sub_env`·`relay`·`bootstrap_canary` 등) |
| pre-commit 훅 | `.githooks/pre-commit` → `runtime_selftest.sh --tripwires-only` (crate `rust/policy-selftest` 의 `runtime_selftest` ELF · 2026-11-16 Rust 이식, Python 을 띄우지 않는다) · `py_boundary_guard.sh check --staged-additions`(crate `rust/py-boundary-guard`) | **policy-selftest** · **py-boundary-guard**(둘 다 `build_rust_packages.sh` 정상 빌드), 훅 배선(onboarding 0.5.9)은 그 노드의 정상 빌드 뒤에 한다. 미빌드 노드에서 훅을 켠 채 커밋이 거부되는 것은 정상 차단이며 `--no-verify` 로 우회하지 않는다 |
| 서브 권한 카나리 | `harness_permission_probe.sh` | **terraforming_node/rust**(그 노드 · `harness_permission_probe` ELF), 2026-11-16 Rust 이식: manifest·compose YAML 은 ELF 가 직접 읽는다(예전의 배달 Python 리더 `manifest_contract_compat_owner.py` 실행·무결성 핀은 실행할 Python 이 없어져 걷혔다). ELF 가 없거나 실행 불가면 런처가 status 2 + 빌드 안내로 멈춘다. `unobserved` 로 가리지 않는다 |

wiki-desk가 도구 평면에 있는 서브는 배달된 wiki-desk 소스와 Q 의존으로 `build_rust_packages.sh --offline`을 실행한다. 서고 질의는 현지에서 빌드된 wiki-desk ELF를 시작한다. 서브의 권한 카나리 ELF(`harness_permission_probe`)가 없으면 런처는 분명한 오류(status 2)로 멈춘다.

## 서브와 다른 PC 배포

새 PC는 해당 노드에서 명시 install → check → B build_rust.sh → Q/T/P/U build_rust_packages.sh
순서로 준비한다. 등록 sub의 첫 준비는 공식 overlay/A2A 경로로 배달된 소스에 이 두 build를 직접 수행하고
결과를 반환한다. 그 뒤 오버레이가 Rust crate 소스를 바꾸면 메인 `sync_to_sub.sh --apply`가 배달 거래를 마감한 직후
서브에서 그 서브가 받는 빌드(스테이징에 배달되는 `build_rust.sh`, tool_plane이 비지 않으면 `build_rust_packages.sh`)를
`--offline`으로 실행한다. 바뀐 crate는 배달 직전 checksum 대조에서 파생하며, 빌드 실패는 배달을 되돌리지 않고 exit 14로
알린다(dry-run이 실행할 빌드를 미리 보인다). 이미 검증된 byte동일 B 결과는 과업의 영향 판정에 따라 재사용한다. 각 helper의
첫 공개 의존성 fetch는 별도 실제 실행으로 기록하고, 캐시 준비 뒤에는 `--offline`을 쓴다.
컴파일 ELF·cache·toolchain·인증·사용자 shell 설정을 소스 배달에 복사하지 않는다.

새 checkout에도 helper·pin·이 참조가 있어야 한다. `terraforming_node` 전체를 서브에 복제하지 않는다.
기존 renderer의 support delivery가 helper·pin·이 참조와 generated CLAUDE 안내를 전달한다.
컴파일 결과·메인 runtime home·개인 `.cargo`/`.rustup`·인증은 배달하지 않는다.
두 topology의 서브 모두 자기 노드에서 위 install → check를 수행하고,
자기 tool_plane에 배달된 Rust 업무 패키지의 build → native 검사를 이어 수행한다.

메인 워커는 기존 인가·dry-run → apply 오버레이로 자산을 배달하고 기존 A2A 경로로 서브에 설치/검증을
지시한다. 실제 명령·pin·host·빌드/실행 결과는 서브 testlog로 발행하고 문서기반으로 회수한다.
메인 설치 성공이나 렌더 fixture 성공을 실제 서브 설치 성공으로 대신하지 않는다.
기존 HW Flag가 FRESH여도 신규 Rust 실행환경은 이 절차를 거친 뒤 하네스 배포 완료를 판단한다.

## 지원 환경과 실패

지원은 Linux GNU의 aarch64와 x86_64다. Rust 실행뿐 아니라 C 컴파일러·링커(`cc`)와 정적 아카이브 도구(`ar`)가 필요하다.
해시 같은 native C/어셈블리 의존성도 각 노드에서 빌드하므로 컴파일러의 존재만으로 준비 완료로 보지 않는다.
컴파일러/링커/아카이브/curl 등의 전제가 없으면 원인과 설치할 도구(build-essential·binutils 등)를 반환하며 sudo나 패키지 관리자를 자동 실행하지 않는다.
운영자 권한 작업이 필요하면 기존 request 절차로 전제·명령·성공판정·회수물을 전달한다.
다른 OS/아키텍처·musl은 이 helper의 지원 범위 밖이며 실제 판정을 보존한다.

exit 2는 사용법/pin, 3은 설치 필요, 4는 플랫폼/호스트 전제, 5는 다운로드, 6은 설치, 7은 probe 실패다.
실패한 설치 위치는 지우지 않고 다음 명시 install에서 복구한다.
egress가 없는 노드는 운영자가 준비한 `--rustup-init-file <실행파일>`과 pin 배포 파일/허용 미러가 필요하다.
이 옵션은 installer 다운로드만 생략하며 toolchain까지 완전한 offline 번들을 제공하는 기능이 아니다.
기존 `RUSTUP_DIST_SERVER`/`RUSTUP_UPDATE_ROOT`와 proxy 환경을 상속하며 자격증명을 출력하지 않는다.

공식 계약: [rustup 설치 위치](https://rust-lang.github.io/rustup/installation/index.html),
[설치 옵션](https://rust-lang.github.io/rustup/installation/other.html),
[프로필/컴포넌트](https://rust-lang.github.io/rustup/concepts/profiles.html),
[암묵 설치 환경변수](https://rust-lang.github.io/rustup/environment-variables.html).
