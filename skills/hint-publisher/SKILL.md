---
name: hint-publisher
description: 서빙 기록(성공·실패)을 `hint/<vllm>/<model>/<arch>/q<quant>-len<n>-kv<dtype>` 태그로 만들어 올리고, 태그 목록을 갱신하고, 비슷한 태그를 찾는다. "hint 발행해줘", "힌트 내보내기", "이 서빙 기록 남기자", "푸시해"(hint 초안을 만든 뒤), "카탈로그 갱신", "비슷한 hint 찾아줘" 같은 지시에 쓴다.
---

# hint-publisher

서빙에 쓴 파일과 겪은 일을 태그 하나에 담아, 받은 사람이 자기 장비에 맞게 고쳐 띄우게 한다.
진입점은 `bash skills/hint-publisher/scripts/hint.sh` 하나다(아래에서 `hint.sh`). 실행 파일이 없으면 `bash skills/hint-publisher/scripts/build_rust.sh`로 빌드한다. 인자는 `hint.sh <명령> --help`.

## "발행해줘"

1. 초안을 만든다. 설정 이름은 `output/<single|multi>/configs/<이름>.yaml`의 이름이다. 사용자가 이름을 말하지 않았으면 가장 최근에 서빙한 설정을 쓴다(`output/*/benchlog/`와 `docs/logs/`에서 가장 새 서빙 기록의 설정).

   ```bash
   hint.sh make --config <이름> [--topology single|multi] [--plane docker|venv] [--failed]
   ```

   - venv로 서빙했으면 `--plane venv`를 준다. venv의 준비와 기동에 쓴 명령은 두 스크립트 `output/<single|multi>/venv/<설정>/build.sh`, `serve.sh`에 있어야 한다. 없으면 **실제로 쓴 명령을** 그 두 파일에 먼저 적는다(`output/<single|multi>`에서 `bash venv/<설정>/…`로 부르는 것으로 쓴다). venv에 넣을 휠을 도커 이미지에서 꺼내므로 그 이미지를 만드는 Dockerfile은 스크립트 폴더가 아니라 `output/<single|multi>/`에 둔다.
   - 요약의 "근거 기록"이 초안의 바탕이 된 서빙 기록이다.
   - 가장 최근 기록이 실패이거나 성공 기록이 없으면 멈춘다. 실패한 서빙을 남길 때 `--failed`를 준다.
   - 마지막 줄 `DRAFT <폴더>`가 초안 위치다. `payload/`가 태그에 들어갈 것이다.
   - `.claude/pii_terms.txt`가 없으면 점검이 막는다. 공개하면 안 되는 말을 사용자에게 물어 한 줄에 하나씩 적는다. 없으면 빈 파일을 둔다.
2. `payload/README.md`와 `payload/JOURNEY.md`의 `<<작성: …>>` 자리를 모두 채운다. 짧게 쓴다.
   - 여정: 막힌 곳, 버린 방법, 값의 이유. 근거가 불확실하면 그렇다고 적는다. 기억이 아니라 "근거 기록"과 `docs/logs`, `docs/simlog`, devlog, testlog에서 본 것을 적는다. 실패 이유도 같다.
   - 모델 받는 곳: 기록에서 확인한 곳과 명령만 적는다. 폴더 이름에서 짐작하지 않는다. 모르면 모른다고 적는다.
   - 이미 아는 차이: 받는 사람 장비에서 달라질 것을 한 줄씩. 실패면 `README.md` 첫머리의 `서빙 실패. 이유:` 줄에 왜 실패했는지 한 줄로 적는다. 이 줄이 태그 설명에 들어간다.
3. `hint.sh check <폴더>`를 다시 부른다. 종료 코드 0은 통과, 1은 막힘, 2는 쓸 수 없는 입력이다.
4. 사용자에게 이름, 결과, 파일 목록, 막힘·확인 못 함, 새 이름 단어, "없음"으로 적은 것을 보여 주고 올릴지 묻는다. 이름과 파일 목록은 `make` 출력에 있다.

막는 것은 다섯 가지다: `leak`(개인 값·키), `duplicate-name`, `missing-file`, `broken-settings`, `base-image`. 실패 태그는 뒤의 셋을 적어만 둔다. 점검은 형식 검색이라 모든 비밀을 찾지는 못하므로 파일 목록과 내용을 함께 본다.
"확인 못 함"은 레지스트리나 원격에 닿지 못했다는 뜻이다. 원격 이름을 확인하지 못하면 올라가지 않는다.

## "푸시해"

사용자가 말한 뒤에만 올린다. 스스로 올리지 않는다.

```bash
hint.sh push <폴더> --approved "<사용자가 한 말 그대로>"
```

- 태그 하나만 새로 만든다. 올린 태그는 고치지 않는다. 내용이 다르면 `make`로 새 이름을 받는다.
- 중간에 끊기면 같은 명령을 다시 부른다. 원격에 같은 내용이 있으면 목록만 갱신한다.
- 캠페인에서 `hint_targets[].approval`로 미리 승인한 셀은 `--approved` 대신 `--campaign <id> --cell <셀>`을 쓴다. 확인 못 한 것이 있으면 멈추므로 사용자에게 묻는다.
- https 원격은 환경 변수나 `envs/.env`의 `GITHUB_TOKEN`을 쓴다(`https://github.com/` 원격에만). 토큰을 출력하거나 명령에 적지 않는다.
- 작업 저장소에 원격이 없는 워커는 `envs/.env`의 `HINT_CLONE_DIR`(또는 `--hint-clone <폴더>`)에 있는 클론에서 올린다. 목록 갱신은 메인이 한다.
- 두 대 묶음의 워커 노드는 발행하지 않는다.

## 목록과 찾기

```bash
hint.sh catalog derive [--remote <원격>] [--generated-kst <시각>]
hint.sh match --vllm <V> --model <M> [--arch <A>] [--include-other] [--json]
```

`catalog derive`는 `hints/.central_authority`가 있는 메인에서만 원격 태그로 `hints/index.json`과 `HINTS.md`를 다시 만든다. 받지 않은 태그가 있으면 출력하는 `git fetch` 명령을 실행하고 다시 부른다. `push`는 메인이면 목록까지 갱신한다.

## hint 브랜치 안내문

원격 `hint` 브랜치에는 `templates/hint-branch-README.md`가 `README.md` 하나로 있다. 태그 커밋의 부모다. 틀을 바꾼 뒤 **사용자 승인을 받아** 다음처럼 올린다. 강제 푸시는 하지 않는다.

메인에서만 한다. 브랜치 푸시는 ssh 키로만 하므로 받기와 올리기 모두 ssh 주소를 쓴다.

```bash
remote=git@github.com:<소유자>/<저장소>.git
git fetch "$remote" refs/heads/hint
blob=$(git hash-object -w skills/hint-publisher/templates/hint-branch-README.md)
tree=$(printf '100644 blob %s\tREADME.md\n' "$blob" | git mktree)
export GIT_AUTHOR_NAME=easy-vllm-simulator GIT_AUTHOR_EMAIL=hints@easy-vllm.invalid
export GIT_COMMITTER_NAME=$GIT_AUTHOR_NAME GIT_COMMITTER_EMAIL=$GIT_AUTHOR_EMAIL
git push "$remote" "$(git commit-tree "$tree" -p FETCH_HEAD -m 'hint guide')":refs/heads/hint
```
