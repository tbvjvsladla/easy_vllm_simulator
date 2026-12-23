#!/bin/bash
# 도커 이미지에 설치된 파이썬 패키지를 휠로 꺼내 venv를 만든다. 도커 이미지가 먼저 있어야 한다.
# 부르는 법(serve 폴더 = output/single 에서): bash venv/qwen3-4b-e2e-v035/build.sh
set -euo pipefail

IMAGE="${IMAGE:-easy-vllm:0.35.0-cu134-aarch64-wheel}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORK="${WORK:-$HERE/work}"

docker image inspect "$IMAGE" >/dev/null || { echo "도커 이미지가 없습니다: $IMAGE" >&2; exit 1; }
if [ -e "$WORK/venv" ]; then echo "이미 만든 venv가 있습니다: $WORK/venv" >&2; exit 1; fi
mkdir -p "$WORK/wheelhouse" "$WORK/syslib"

echo "[1/3] 이미지에서 휠과 시스템 라이브러리를 꺼냅니다"
docker run --rm -i --name "venv-extract-$$" --user "$(id -u):$(id -g)" \
  -v "$WORK:/out" --entrypoint bash "$IMAGE" -s <<'IN_IMAGE'
set -euo pipefail
arch="$(uname -m)-linux-gnu"

python3 -B - <<'PY'
import json, os, re, sysconfig, zipfile
from importlib import metadata

SKIP = {"RECORD", "INSTALLER", "REQUESTED", "direct_url.json"}
# 배포판(apt) 패키지는 파일 목록이 없어 폴더 이름을 적어 준다.
NO_LIST = {"pyyaml": ["yaml", "_yaml"], "pygments": ["pygments"]}
seen = set()

def walk(path):
    if os.path.isfile(path):
        yield path
    for base, _, names in os.walk(path):
        for n in names:
            yield os.path.join(base, n)

for dist in metadata.distributions():
    name = dist.metadata["Name"]
    key = re.sub(r"[-_.]+", "_", name).lower()
    if key in seen:
        continue
    seen.add(key)
    if '"editable": true' in (dist.read_text("direct_url.json") or ""):
        print("skip editable:", name)
        continue
    info_dir = str(dist._path)
    site = os.path.dirname(info_dir)
    prefix = "/usr/local" if site.startswith("/usr/local/") else "/usr"
    info = f"{key}-{dist.version}.dist-info"
    data = f"{key}-{dist.version}.data"
    scripts = {e.name for e in dist.entry_points if e.group in ("console_scripts", "gui_scripts")}

    if dist.files is not None:
        files = [os.path.normpath(str(dist.locate_file(f))) for f in dist.files]
    elif key in NO_LIST:
        files = [p for top in NO_LIST[key] for p in walk(os.path.join(site, top))]
        files += walk(info_dir)
    else:
        print("skip without file list:", name)
        continue

    entries = {}
    for path in files:
        if not os.path.isfile(path) or path.endswith(".pyc"):
            continue
        base = os.path.basename(path)
        if path.startswith(info_dir + os.sep):
            rel = os.path.relpath(path, info_dir)
            if rel in SKIP or info_dir.endswith(".egg-info"):
                continue
            entries[f"{info}/{rel}"] = path
        elif path.startswith(site + os.sep):
            if ".egg-info" not in path:
                entries[os.path.relpath(path, site)] = path
        elif path.startswith(prefix + "/bin/"):
            if base not in scripts:
                entries[f"{data}/scripts/{base}"] = path
        elif path.startswith(prefix + "/"):
            entries[f"{data}/data/{os.path.relpath(path, prefix)}"] = path

    extra = {}
    wheel = dist.read_text("WHEEL")
    if info_dir.endswith(".egg-info"):
        pkg = os.path.join(info_dir, "PKG-INFO") if os.path.isdir(info_dir) else info_dir
        extra[f"{info}/METADATA"] = open(pkg, encoding="utf-8").read()
        text = dist.read_text("entry_points.txt")
        if text:
            extra[f"{info}/entry_points.txt"] = text
    if not wheel:
        wheel = "Wheel-Version: 1.0\nRoot-Is-Purelib: true\nTag: py3-none-any\n"
        extra[f"{info}/WHEEL"] = wheel
    tags = [line.split(":", 1)[1].strip().split("-") for line in wheel.splitlines() if line.startswith("Tag:")]
    tag = "-".join(".".join(sorted({t[i] for t in tags})) for i in range(3))

    out = f"/out/wheelhouse/{key}-{dist.version}-{tag}.whl"
    with zipfile.ZipFile(out, "w", zipfile.ZIP_STORED, strict_timestamps=False) as zf:
        for arc, path in entries.items():
            with open(path, "rb") as fh:
                head = fh.readline(200)
            if arc.startswith(f"{data}/scripts/") and head.startswith(b"#!") and b"python" in head:
                with open(path, "rb") as fh:
                    body = fh.read().split(b"\n", 1)[1]
                zi = zipfile.ZipInfo.from_file(path, arc, strict_timestamps=False)
                zf.writestr(zi, b"#!python\n" + body)
            else:
                zf.write(path, arc)
        for arc, text in extra.items():
            zf.writestr(arc, text)
        names = [*entries, *extra, f"{info}/RECORD"]
        zf.writestr(f"{info}/RECORD", "".join(f'"{n}",,\n' for n in names))
PY

lib=/out/syslib
mkdir -p "$lib/cuda" "$lib/lib" "$lib/hpcx"
cuda="$(readlink -f /usr/local/cuda)"
tar -C "$cuda" --exclude='./NsightSystems*' --exclude=./compute-sanitizer --exclude=./doc --exclude=./extras -cf - . \
  | tar -C "$lib/cuda" -xf -
cp -a --no-preserve=ownership /usr/local/lib/lib*.so* "$lib/lib/"
cp -a --no-preserve=ownership /usr/lib/$arch/libcudnn*.so* /usr/lib/$arch/libnccl*.so* /usr/lib/$arch/nvshmem "$lib/lib/"
for part in ompi5 ucx ucc; do cp -a --no-preserve=ownership "/opt/hpcx/$part" "$lib/hpcx/"; done
echo "${CUDA_DRIVER_VERSION}" > "$lib/cuda_driver_version"
IN_IMAGE

echo "[2/3] venv를 만들고 휠을 설치합니다 (인터넷을 쓰지 않습니다)"
python3 -m venv "$WORK/venv"
"$WORK/venv/bin/pip" install --no-index --no-deps --disable-pip-version-check "$WORK"/wheelhouse/*.whl

echo "[3/3] 끝: $WORK/venv"
