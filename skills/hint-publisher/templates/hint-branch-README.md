<!-- hint-branch-format: v7 -->
# hint 태그 안내

**태그 하나는 실제 장비에서 AI 모델을 띄워 본(서빙한) 기록 하나입니다.** 성공한 기록도, 실패한 기록도 있습니다.
정답은 아니니 자기 장비에 맞게 확인하고 고쳐 쓰세요.

이 `hint` 브랜치에는 이 안내만 있고, 실제 파일은 태그에 있습니다. 태그 안의 `README.md`는 이 글과 다른, 그 기록만의 안내입니다.
태그를 쓰는 데 코드 브랜치(`single-node`, `multi-node`)는 필요 없습니다.

## 태그 고르기

```bash
git ls-remote --tags https://github.com/tbvjvsladla/easy_vllm_simulator.git 'refs/tags/hint/*'
```

코드 브랜치의 `HINTS.md` 목록에서는 태그별 결과도 볼 수 있습니다.
코드 브랜치에서 도구를 빌드해 두었다면 비슷한 태그를 찾아 주는 명령도 있습니다.

```bash
bash skills/hint-publisher/scripts/hint.sh match --vllm <버전> --model <모델>
```

## 태그 받기

```bash
git clone --depth 1 --branch '<태그>' https://github.com/tbvjvsladla/easy_vllm_simulator.git <폴더>
```

`detached HEAD`라는 말이 나와도 정상입니다. git이 없으면 GitHub의 태그 목록에서 `Source code (zip)`을 받으세요(폴더가 한 겹 더 있습니다).

| 받은 것 | 내용 |
|---|---|
| `README.md` | **먼저 읽습니다.** 모델, 장비, 결과, 바꿀 값, 실행 명령 |
| `JOURNEY.md` | 띄우면서 겪은 일(검증하지 않은 작업 기록) |
| `serve/` | 띄울 때 쓴 파일 |
| `PAYLOAD.json` | 목록 도구가 읽는 값 |

`serve/`가 없고 `artifacts/`가 있으면 [옛 형식 태그](#옛-형식-태그)입니다.

## 쓰는 순서

### 1. 읽기

태그의 `README.md`에서 내 모델·장비와 얼마나 같은지 보고, `JOURNEY.md`와 "이미 아는 차이"를 읽습니다.

### 2. 고치기

태그의 `README.md`에 있는 표를 보고 `__HINT_…__` 자리표시를 내 값으로 바꿉니다. 같은 이름에는 같은 값을 넣습니다.
남은 것이 없는지 확인합니다.

```bash
grep -rn '__HINT_' serve
```

표에 없어도 내 장비와 맞는지 보세요.

- **모델 위치**: Docker를 쓰는 태그는 `serve/.env`의 `NAS_MODEL_PATH` 폴더가 컨테이너 안에서 `/app/models`가 됩니다.
  `serve/configs/`의 `.yaml`에 있는 `model:` 경로에 모델이 있도록 폴더를 맞추거나 `model:`을 고칩니다.
- **포트와 이미지 이름**: `SERVING_PORT`, `IMAGE_TAG`. 같은 이름의 이미지가 이미 있으면 새 이름을 씁니다.
- **메모리**: `.yaml`의 `gpu-memory-utilization`, `kv-cache-memory-bytes`.
- **GPU와 CPU 종류**: `aarch64`용 이미지와 설치 파일은 `x86_64` 장비에서 쓸 수 없고, 반대도 같습니다.

### 3. 빌드, 4. 서빙

명령은 태그마다 다르니 **태그의 `README.md`에 적힌 것을 그대로** 씁니다. Docker를 쓰는 태그는 `config`로 설정이 읽히는지 먼저 봅니다.

- 로그를 보려면 Docker 서빙 명령의 `up -d`를 `logs -f`로 바꿉니다. 응답은 태그 `README.md`의 `curl` 명령으로 확인합니다.
- 두 대로 띄울 때는 두 장비에 같은 `serve/` 폴더를 두고, `master`와 `slave` 명령을 각 장비에서 실행합니다.
- Docker가 `serve/cache/`에 만드는 파일은 root 소유라, 지울 때 권한이 필요할 수 있습니다.

### 5. 막히면 묻기

AI 에이전트에게 받은 폴더와 오류 로그를 보여 주고 물어보세요. 태그의 `README.md`에 질문 예시가 있습니다.

## `서빙 실패` 태그

띄우지 **못한** 기록입니다. 태그의 `README.md` 위쪽에 이유가 있습니다. 같은 실수를 피하거나 고쳐 볼 출발점으로 쓰세요.

`서빙 성공`도 한 번 떠서 응답한 기록일 뿐(목록의 `lite(기동 가능)`), 성능을 잰 것은 아닙니다.

## 태그 이름 읽기

```text
hint/<vllm>/<모델>/<장비 형상>/q<양자화>-len<최대 길이>-kv<KV 캐시 형식>[-꼬리][-t<YYMMDDHHMM>]
```

- `<장비 형상>`: `장비-<장비당 GPU 수>g<장비 수>n-<main|sub|cluster>-<native|sim-대상>[-bare]`
  - `cluster`는 여러 대를 묶은 것, `native`는 실제 장비 그대로, `sim-대상`은 다른 장비의 메모리 크기를 흉내 낸 것입니다.
  - `-bare`는 Docker 없이 띄운 것입니다.
- `-꼬리`: 옛 태그에 붙은 설정 구분용 낱말입니다.
- `-t<YYMMDDHHMM>`: 같은 이름이 있어서 붙인 발행 시각(한국 시간)입니다.

이름만으로는 성공인지 실패인지 알 수 없습니다.

## 옛 형식 태그

`README.md`를 읽은 뒤 `00-hint.md`(없는 태그도 있음) → `02-narrative.md`(겪은 일) → `01-artifacts.md`(파일을 놓는 곳) →
`03-benchmark.md`(있으면, 성능 측정) 순서로 봅니다.

- `artifacts/`는 그대로 실행되는 배치가 아닙니다. `01-artifacts.md`를 보고 옮겨야 합니다.
- 옛 태그에 적힌 주의 문구와 검증 표시는 만들 당시의 것입니다.
- 이름에 `1g1n` 같은 칸이 없는 것도 있습니다. `gb10x2`의 `2`는 GPU 수인지 장비 수인지 이름만으로 알 수 없습니다.
- 성능 수치는 측정 조건이 같은 것끼리만 비교하세요.
