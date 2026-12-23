# WSL2 노드 블랙박스의 적용 범위

> terraforming_node 스킬 reference, SKILL.md §2.6 보조. 근거 plan `docs/plan/plan_26121407_WSL_노드블랙박스_설계영역.md`(2026-12-14 사용자 결정).
> 실측 호스트: WSL2(커널 6.18 microsoft-standard) · Docker Desktop · RTX 5090(WDDM 드라이버). 다른 WSL 호스트는 같은 표를 다시 확인한다.

## 원칙 — 범위는 WSL 안까지다

- WSL 노드 블랙박스는 **WSL 안에서 얻을 수 있는 자료만** 쓴다: WSL 커널의 `/proc`·`/sys`·`dmesg`, WSL 배포판 안의 docker CLI,
  WSL이 자기 안으로 제공하는 GPU 인터페이스(`/usr/lib/wsl/lib/nvidia-smi`, dxgkrnl).
- **월권 금지**: `powershell.exe` 등 Windows 실행 파일로 Windows 쪽 자료(이벤트 로그·성능 카운터·드라이브 등)를 읽지 않고, WSL 밖에
  감시기를 설치하지 않는다. 관리 범위를 확대 해석해 WSL 바깥에 손을 뻗는 것은 악성코드와 같은 행위다(사용자 결정 2026-12-14).
- Windows 쪽에만 있는 사실(호스트 크래시 원인 코드, WDDM 공유 메모리 넘침 등)은 "WSL에서 관측 불가 — 사람이 Windows에서 확인"으로
  기록한다. 추정으로 메우지 않는다.

## 관측·통제 가능성 매트릭스

| 블랙박스 기능 | Ubuntu | WSL2 | WSL에서의 근거·대체 |
|---|---|---|---|
| 1 s 수집기(RAM·load) | O | O | WSL VM 전체 값(Docker Desktop 포함) |
| GPU 장치 온도·전력·메모리 | O | O | 유닛 PATH에 `/usr/lib/wsl/lib`(설치기가 넣는다 · `common::unit_path_env`) |
| GPU 프로세스별 메모리 | O | **X** | WDDM이 `[N/A]` 보고 |
| 서빙 PID 귀속(컨테이너) | O | **X** | Docker Desktop은 별도 PID 이름공간 |
| CPU/SoC 온도 zone | 플랫폼 의존 | **X** | `/sys/class/thermal`에 zone 없음 · hwmon 없음 |
| ETA RAM 워치독 · memwatch · earlyoom · drop_caches | O | O | drop_caches는 VM 페이지캐시 한정 |
| 열·전력 워치독 | O | △ | SoC 축 없음 · GPU 전력 축은 GPU 모델별 교정 전까지 비무장 |
| VRAM 워치독 | 규칙 (b) 프로세스 예산 | **규칙 (d) 장치 상한** | `vram_watchdog.rs` 모듈 문서 · manifest `host_safety.vram_device_headroom_mib` |
| kmsg 기록 | O | O | `/dev/kmsg` |
| 메모리 압력 PSI | O | O | `/proc/pressure/memory` (수집 열 후보) |
| GPU 준가상화 커널 메시지 | 해당 없음 | O | `dmesg` dxgkrnl (수집 후보) |
| 하드웨어 워치독 | 플랫폼 의존 | **X** | `watchdog0` 없음 |
| L2 netconsole | 멀티만 | N/A | single |
| L3 사후 포착(efi_pstore) | O(EFI) | **X** | EFI·kexec 평면 없음 · `verify` D절 `n/a` · `capture_platform: no-efi-plane` |
| 호스트 크래시 원인 | O(pstore) | **범위 밖** | WSL 안에서는 "VM이 멈췄다/재시작됐다"까지(샘플 공백 · `/proc/stat btime`) |

## 규칙 (d)의 한계 (문서로 고정)

- Windows 쪽 앱이 VRAM을 늘려 상한을 넘어도 서빙이 죽는다. WSL 안에서 죽일 수 있는 대상은 서빙뿐이고, 상한 근처는 WDDM에서
  위험 구간이기 때문이다. 기록에는 `cause_attribution=unknown(device-level)`이 남는다.
- `vram_device_headroom_mib`는 사실상 "이 WSL 호스트에서 허용할 GMU 상한"을 정한다(Windows 상주 VRAM이 장치 사용량에 포함된다).
- 검증 상태(2026-12-14 · RTX 5090 · GMU 0.70 상주): 라이브 무장·기록·상한 아래 무사살은 확인했고, **트립(사살)은 라이브 미관측**이다
  (픽스처 종단 시험만). 현재 Docker 서빙 진입점은 가드 예산과 출처를 요구하고 워치독을 자동으로 무장한다.
- 무장 판정(2026-12-14 GMU 사다리 정정): 프로세스 목록 한 번의 응답으로 모드를 고르면 안 된다. WSL2는 살아 있는 서빙에도
  **빈 목록**을 낼 때가 있고(셀 0.88 ②), 그러면 규칙 (b)로 무장해 서빙을 0 MiB로 읽는다(보호 없음). 그래서 WSL 안의 사실
  `/dev/dxg`(WDDM 노드)가 있으면 목록과 무관하게 규칙 (d)로 무장한다. 시작 줄에 `accounting_basis=wddm-node(/dev/dxg)`가 남는다.
- 기본 표적 `@vllm`은 `buildx_buildkit_*`를 제외한다. Docker 서빙은 기동 직후 얻은 64자리 컨테이너 ID만 감시한다.
- VM의 실제 여유 RAM과 `mem_floor_mib`를 확인하고 buildx 전용 빌더에 `--driver-opt memory=<상한>`을 설정한다.
  상한은 다른 프로세스 상주분과 VM 하한을 제외한 범위에서 정한다. earlyoom과 ETA 워치독을 함께 확인한다.
