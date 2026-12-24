//! Makes the draft folder: `payload/{README.md, JOURNEY.md, PAYLOAD.json, serve/}` and `draft.json`.

use std::path::{Path, PathBuf};

use crate::compose::{self, read_yaml};
use crate::name::{self, Name};
use crate::record::{self, last_error, Cell, Record};
use crate::scrub::{self, Slots};
use crate::{env_file, fail, read_json, serde_json::json, write, Result, Value};

/// Result word of a successful serving.
pub const SERVED: &str = "서빙 성공";
/// Result word of a failed serving.
pub const FAILED: &str = "서빙 실패";

/// The files under `output/<topology>/` a tag carries, relative to that folder.
///
/// # Errors
/// When the compose file cannot be parsed.
pub fn serve_files(cell: &Cell) -> Result<Vec<String>> {
    let config = &cell.config;
    let mut wanted = vec![
        ".env".to_owned(),
        format!("envs/.env.{config}"),
        format!("configs/{config}.yaml"),
        format!("configs/{config}.sh"),
        serve_config("arm_patch.sh"),
        format!("configs/{config}_patch.py"),
    ];
    if cell.topology == "multi" {
        wanted.extend(["envs/.env.cluster", "envs/.env.interconnect"].map(str::to_owned));
        wanted.push(serve_config("serve_runner.sh"));
    }
    let dockerfile = cell_dockerfile(cell)?;
    let sources =
        std::fs::read_to_string(cell.dir.join(&dockerfile)).map(|t| compose::copy_sources(&t));
    for source in sources.unwrap_or_default() {
        let source = source.trim_start_matches("./").trim_end_matches(['/', '*']);
        let path = cell.dir.join(source);
        // `COPY .` names the whole folder, which holds records and the manifest; only the listed files are carried.
        if matches!(source, "" | ".") {
            continue;
        }
        if path.is_dir() {
            for file in scrub::files_below(&path) {
                if let Ok(relative) = file.strip_prefix(&cell.dir) {
                    wanted.push(relative.to_string_lossy().into_owned());
                }
            }
        } else {
            wanted.push(source.to_owned());
        }
    }
    wanted.push(dockerfile);
    let venv = cell.plane == "venv";
    if venv {
        wanted.push("requirements.txt".to_owned());
        wanted.extend(venv_scripts(config));
    } else {
        wanted.push("docker-compose.yaml".to_owned());
    }
    wanted.sort();
    wanted.dedup();
    let safe = |file: &String| !file.starts_with('/') && !file.split('/').any(|part| part == "..");
    Ok(wanted
        .into_iter()
        .filter(|f| safe(f) && cell.dir.join(f).is_file())
        .collect())
}

/// A file in the `configs/` of a serving folder. Folder and name are joined here because it is a path of that folder,
/// not of this repository.
pub fn serve_config(name: &str) -> String {
    format!("configs/{name}")
}

/// The two scripts that hold the commands a venv serving was prepared and started with.
pub fn venv_scripts(config: &str) -> [String; 2] {
    ["build", "serve"].map(|step| format!("venv/{config}/{step}.sh"))
}

/// The compose file of a cell; a venv cell may have none.
fn cell_compose(cell: &Cell) -> Result<Value> {
    let path = cell.dir.join("docker-compose.yaml");
    if cell.plane == "venv" && !path.is_file() {
        return Ok(Value::Null);
    }
    read_yaml(&path)
}

/// The Dockerfile of the image a cell serves with, or takes its venv wheels from.
fn cell_dockerfile(cell: &Cell) -> Result<String> {
    Ok(compose::dockerfile(&cell_compose(cell)?, &cell.vars()))
}

/// What `make` is asked for.
pub struct Request<'a> {
    pub repo: &'a Path,
    pub config: &'a str,
    pub topology: Option<&'a str>,
    pub plane: Option<&'a str>,
    pub failed: bool,
    pub out: Option<&'a Path>,
    pub remote: &'a str,
}

/// A written draft.
pub struct Draft {
    pub dir: PathBuf,
    pub tag: String,
    pub result: &'static str,
    pub new_words: Vec<String>,
    pub missing: Vec<String>,
    /// The serving record the draft is based on.
    pub record: PathBuf,
}

fn pick(cell: &Cell, failed: bool) -> Result<(Record, Option<Record>)> {
    let mut records = cell.records();
    let wanted = records.iter().position(|r| r.ok != failed);
    let Some(wanted) = wanted else {
        return fail(if failed {
            "서빙 실패 기록이 없습니다. --failed 를 빼고 다시 실행하세요."
        } else {
            "서빙 성공 기록이 없습니다. 실패한 서빙을 남기려면 --failed 를 주세요."
        });
    };
    if !failed && wanted > 0 {
        return fail(
            "가장 최근 기록이 서빙 실패입니다. 지금 파일은 그 기록의 것이므로 --failed 를 주세요.",
        );
    }
    let chosen = records.remove(wanted);
    let other = records.into_iter().find(|r| r.ok != chosen.ok);
    Ok((chosen, other))
}

fn folder(request: &Request<'_>) -> Result<PathBuf> {
    if let Some(out) = request.out {
        if out.join("payload").exists() {
            return fail(format!("이미 초안이 있는 폴더입니다: {}", out.display()));
        }
        return std::path::absolute(out)
            .or_else(|e| fail(format!("--out 경로를 쓸 수 없습니다: {e}")));
    }
    let base = request.repo.join("temp/hint");
    let stem = format!("{}_{}", request.config, crate::kst_stamp(crate::now()));
    let mut dir = base.join(&stem);
    let mut n = 1;
    while dir.exists() {
        n += 1;
        dir = base.join(format!("{stem}_{n}"));
    }
    Ok(dir)
}

struct Source<'a> {
    cell: Cell,
    record: Record,
    other: Option<Record>,
    manifest: Value,
    serving: Value,
    resolved: Option<Value>,
    vars: Vec<(String, String)>,
    request: &'a Request<'a>,
}

impl Source<'_> {
    fn var(&self, key: &str) -> Option<&str> {
        self.vars
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.is_empty())
    }

    /// Values of `resolved.json` that a receiver needs; the file itself is large and is not carried.
    fn values(&self) -> Vec<(&'static str, String)> {
        let Some(resolved) = &self.resolved else {
            return Vec::new();
        };
        [
            ("vllm_version", "/vllm_version"),
            ("default_track", "/default_track"),
            ("torch.pin", "/torch/pin"),
            ("ngc_base.image", "/ngc_base/image"),
            ("wheel.wheel_url", "/wheel/wheel_url"),
            ("requirements.source", "/requirements/source"),
        ]
        .into_iter()
        .filter_map(|(label, at)| Some((label, resolved.pointer(at)?.as_str()?.to_owned())))
        .collect()
    }

    fn base_model(&self) -> Option<String> {
        let model = self.serving["model"].as_str()?;
        let card =
            std::fs::read_to_string(name::checkpoint(&self.cell, model).join("README.md")).ok()?;
        let front = card.strip_prefix("---\n")?.split("\n---").next()?;
        let value = &agent_runtime_support::yaml::from_str(front).ok()?["base_model"];
        value
            .as_str()
            .or_else(|| value[0].as_str())
            .map(str::to_owned)
    }

    fn base_image(&self) -> Option<String> {
        let dockerfile = cell_dockerfile(&self.cell).ok()?;
        let dockerfile = std::fs::read_to_string(self.cell.dir.join(dockerfile)).ok()?;
        compose::base_images(&dockerfile).into_iter().next()
    }

    /// The venv scripts the serving folder does not hold.
    fn unrecorded_scripts(&self) -> Vec<String> {
        if self.cell.plane != "venv" {
            return Vec::new();
        }
        venv_scripts(&self.cell.config)
            .into_iter()
            .filter(|script| !self.cell.dir.join(script).is_file())
            .collect()
    }

    /// Worker logs the main holds, relative to the serving folder. None of them is carried.
    fn worker_logs(&self) -> Vec<String> {
        let config = &self.cell.config;
        let measured = self.cell.dir.join(format!("benchlog/serve_fail_{config}"));
        let mut logs = vec![self
            .cell
            .dir
            .join(format!("benchlog/slave_up_{config}.log"))];
        logs.extend(record::entries(&measured).into_iter().filter(|path| {
            let name = record::file_name(path);
            name.starts_with("slave") && name.ends_with(".log")
        }));
        logs.iter()
            .filter(|path| path.is_file())
            .filter_map(|path| path.strip_prefix(&self.cell.dir).ok())
            .map(|path| path.display().to_string())
            .collect()
    }

    fn missing(&self, base_model: Option<&str>) -> Vec<String> {
        let mut missing = Vec::new();
        if self.resolved.is_none() {
            missing.push("resolved.json".to_owned());
        }
        if base_model.is_none() {
            missing.push("base_model".to_owned());
        }
        if self.cell.topology == "multi" && self.worker_logs().is_empty() {
            missing.push("워커 서빙 기록".to_owned());
        }
        missing.extend(self.unrecorded_scripts());
        missing
    }

    fn summary(&self, name: &Name, result: &str) -> String {
        let nodes = if self.cell.topology == "multi" { 2 } else { 1 };
        format!(
            "{} 를 vLLM {} 로 {} {}대({})에서 띄운 기록: {result}.",
            name.model, name.vllm, name.hw, nodes, self.cell.plane
        )
    }

    /// `docker build` of the image the venv takes its wheels from, with the compose build arguments.
    fn image_build(&self) -> Result<String> {
        let compose = cell_compose(&self.cell)?;
        let mut args = vec![format!("docker build -f {}", cell_dockerfile(&self.cell)?)];
        let declared = compose::services(&compose)
            .into_iter()
            .find_map(|(_, s)| s["build"]["args"].as_object().cloned());
        for (key, value) in declared.into_iter().flatten() {
            let value = compose::expand(value.as_str().unwrap_or(""), &self.vars);
            if !value.is_empty() {
                args.push(format!("--build-arg {key}='{value}'"));
            }
        }
        let image = self.var("IMAGE_TAG").map(str::to_owned);
        let image = image.unwrap_or_else(|| format!("easy-vllm:{}", self.cell.config));
        args.push(format!("-t {image} ."));
        Ok(args.join(" "))
    }

    /// What to look at on the receiving machine before the build commands.
    fn before_build(&self) -> Result<String> {
        let venv = self.cell.plane == "venv";
        let multi = self.cell.topology == "multi";
        let mut notes = Vec::new();
        if venv {
            let mut note = "이미지 이름은 `docker build`의 `-t` 뒤 이름이다. `docker images`에 같은 이름이 있으면 새 이름으로 바꾼다.".to_owned();
            if self.unrecorded_scripts().is_empty() {
                note += " `build.sh`에 그 이름이 있으면 함께 바꾼다.";
            }
            notes.push(note);
        } else {
            let files = [
                ".env".to_owned(),
                "envs/.env.cluster".to_owned(),
                format!("envs/.env.{}", self.cell.config),
            ];
            // The later `--env-file` wins.
            let holder = files.into_iter().rev().find(|file| {
                (multi || file != "envs/.env.cluster")
                    && env_file(&self.cell.dir.join(file))
                        .iter()
                        .any(|(key, value)| key == "IMAGE_TAG" && !value.is_empty())
            });
            if let Some(holder) = holder {
                notes.push(format!("이미지 이름은 `serve/{holder}`의 `IMAGE_TAG`다. `docker images`에 같은 이름이 있으면 새 이름으로 바꾼다."));
            }
        }
        if multi {
            notes.push("두 번째 노드에도 같은 이름의 이미지가 있어야 한다. 그 노드에서도 빌드하거나 첫 노드의 이미지를 옮긴다.".to_owned());
        }
        let needs_runtime = !venv
            && compose::services(&cell_compose(&self.cell)?)
                .iter()
                .any(|(_, service)| service["runtime"] == "nvidia");
        if needs_runtime {
            notes.push(
                "compose에 `runtime: nvidia`가 있어 도커에 `nvidia` 런타임이 등록돼 있어야 한다. `docker info | grep -i runtimes`에 `nvidia`가 없으면 `up`에서 막힌다. \
                 CDI(`nvidia.com/gpu=all`)가 설정된 장비라면 `serve/docker-compose.yaml`의 `runtime: nvidia` 줄을 아래로 바꾼다.\n\n\
                 ```yaml\ndeploy: {resources: {reservations: {devices: [{driver: cdi, device_ids: [\"nvidia.com/gpu=all\"], capabilities: [gpu]}]}}}\n```"
                    .to_owned(),
            );
        }
        Ok(notes
            .into_iter()
            .map(|note| format!("{note}\n\n"))
            .collect())
    }

    /// The build, serve and stop commands of the README.
    fn commands(&self) -> Result<(Vec<String>, Vec<String>, Vec<String>)> {
        let config = &self.cell.config;
        if self.cell.plane == "venv" {
            let unrecorded = self.unrecorded_scripts();
            let [build, serve] = venv_scripts(config).map(|script| {
                if unrecorded.contains(&script) {
                    "# 쓴 명령이 기록에 남아 있지 않습니다.".to_owned()
                } else {
                    format!("bash {script}")
                }
            });
            let enter = "cd serve".to_owned();
            let build = vec![enter.clone(), self.image_build()?, build];
            let mut serve = vec![enter, serve];
            if self.cell.topology == "multi" && unrecorded.is_empty() {
                serve.push("# 두 번째 장비에서는 같은 serve 폴더를 두고 같은 두 스크립트를 실행합니다. 스크립트가 역할을 나누면 그 스크립트를 봅니다.".to_owned());
            }
            // The scripts do not say how to stop what they start.
            return Ok((build, serve, Vec::new()));
        }
        let multi = self.cell.topology == "multi";
        let cluster = if multi {
            " --env-file envs/.env.cluster"
        } else {
            ""
        };
        let base = format!("docker compose --env-file .env{cluster} --env-file envs/.env.{config}");
        let profile = if multi { "master" } else { "serve" };
        let build = vec![
            "cd serve".to_owned(),
            format!("{base} --profile {profile} config"),
            format!("{base} --profile {profile} build"),
        ];
        let mut serve = vec![
            "cd serve".to_owned(),
            format!("{base} --profile {profile} up -d"),
        ];
        let mut stop = vec![
            "cd serve".to_owned(),
            format!("{base} --profile {profile} down"),
        ];
        if multi {
            serve.push("# 두 번째 노드에서 같은 serve 폴더를 두고:".to_owned());
            serve.push(format!("{base} --profile slave up -d"));
            stop.push("# 두 번째 노드에서:".to_owned());
            stop.push(format!("{base} --profile slave down"));
        }
        Ok((build, serve, stop))
    }

    /// Where `model:` of the serving yaml is, taken from the compose mounts.
    fn model_location(&self, model: &str) -> String {
        let yaml = format!("`serve/configs/{}.yaml`의 `model:`", self.cell.config);
        let compose = cell_compose(&self.cell).unwrap_or(Value::Null);
        let mounts = compose::services(&compose);
        let mounted = mounts
            .iter()
            .flat_map(|(_, s)| s["volumes"].as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .find_map(|volume| {
                let volume = compose::expand(volume, &self.vars);
                let (source, target) = volume.split_once(':')?;
                let target = target.split(':').next()?;
                let rest = Path::new(model).strip_prefix(target).ok()?;
                Some((
                    source.to_owned(),
                    target.to_owned(),
                    rest.display().to_string(),
                ))
            });
        match mounted {
            Some((source, target, rest)) if self.cell.plane != "venv" => format!(
                "모델 위치: `{source}` 폴더가 컨테이너의 `{target}`로 붙고, {yaml}은 그 아래 `{rest}`다."
            ),
            _ => format!("모델 위치: {yaml}은 `{model}`이다."),
        }
    }

    fn readme(
        &self,
        name: &Name,
        result: &str,
        slots: &Slots,
        files: &[(String, String)],
    ) -> Result<String> {
        let config = &self.cell.config;
        let nodes = if self.cell.topology == "multi" { 2 } else { 1 };
        let gpus = self.manifest["gpus_per_node"].as_u64().unwrap_or(1);
        let model = self.serving["model"].as_str().unwrap_or("?");
        let mut out = format!(
            "# {} · vLLM {} · {} · {result}\n\n",
            name.model, name.vllm, name.hw
        );
        if !self.record.ok {
            let reason = last_error(&self.record.path)
                .unwrap_or_else(|| "로그에서 오류 줄을 찾지 못함".to_owned());
            let reason = slots.apply(&reason).replace(">>", "> >");
            out += &format!(
                "{FAILED}. 이유: <<작성: 왜 실패했는지. 로그의 마지막 오류는 `{reason}`>>\n\n"
            );
        }
        out += &format!(
            "- 모델: `{model}`\n- vLLM: {}\n- 장비: {} {gpus}장 × 노드 {nodes}대\n- 실행 방식: {}\n- 결과: {result}\n",
            name.vllm, name.hw, self.cell.plane
        );
        for (label, value) in [
            (
                "서빙 포트",
                self.var("SERVING_PORT")
                    .map(str::to_owned)
                    .or_else(|| self.serving["port"].as_u64().map(|p| p.to_string())),
            ),
            ("이미지", self.var("IMAGE_TAG").map(str::to_owned)),
            ("바탕 이미지", self.base_image()),
        ] {
            if let Some(value) = value {
                out += &format!("- {label}: `{value}`\n");
            }
        }

        out += "\n## 읽기\n\n실제 장비에서 띄워 본 기록이다. 정답이 아니므로 자기 장비에 맞게 확인하고 고쳐 쓴다. \
                파일은 `serve/`에 서빙 때와 같은 배치로 들어 있고, 겪은 일은 `JOURNEY.md`에 있다.\n";

        out += "\n## 고치기\n\n";
        if slots.0.is_empty() {
            out += "자리표시가 없다. 포트와 이미지 이름이 자기 환경에 맞는지만 본다.\n";
        } else {
            out +=
                "`serve/` 안의 자리표시를 자기 값으로 바꾼다. 경로는 앞의 `/`를 남기고 바꾼다.\n\n\
                    | 자리표시 | 뜻 | 넣을 값의 예 | 들어 있는 파일 |\n|---|---|---|---|\n";
            let mut rows: Vec<&scrub::Slot> = slots.0.iter().collect();
            rows.sort_by(|a, b| a.placeholder.cmp(&b.placeholder));
            for slot in rows {
                let holders: Vec<String> = files
                    .iter()
                    .filter(|(_, text)| text.contains(&slot.placeholder))
                    .map(|(path, _)| format!("`serve/{path}`"))
                    .collect();
                if !holders.is_empty() {
                    out += &format!(
                        "| `{}` | {} | `{}` | {} |\n",
                        slot.placeholder,
                        slot.meaning,
                        slot.example,
                        holders.join(", ")
                    );
                }
            }
        }

        out += &format!("\n{}\n", self.model_location(model));

        let (build, serve, stop) = self.commands()?;
        let port = self.var("SERVING_PORT").unwrap_or("8000");
        out += "\n## 빌드\n\n";
        if self.cell.plane == "venv" {
            out += "도커 이미지가 먼저 필요합니다. venv에 넣을 휠을 그 이미지에서 꺼냅니다.\n\n";
        }
        out += &self.before_build()?;
        out += &format!("```bash\n{}\n```\n", build.join("\n"));
        out += "\n## 모델 받기\n\n이미 있으면 건너뛴다. 모델이 없으면 서빙이 바로 멈춘다.\n\n\
                모델 받는 곳: <<작성: 어디에서 어떤 모델을 받는지. 확인한 것만 적기>>\n";
        out += &format!("\n## 서빙\n\n```bash\n{}\n```\n\n확인:\n\n```bash\ncurl http://localhost:{port}/v1/models\n```\n", serve.join("\n"));
        out += &format!(
            "\n뜨면 추론 요청 예(`<id>`는 위 응답의 `id`):\n\n```bash\ncurl http://localhost:{port}/v1/completions -H 'Content-Type: application/json' \
             -d '{{\"model\": \"<id>\", \"prompt\": \"Hello\", \"max_tokens\": 16}}'\n```\n"
        );
        if !stop.is_empty() {
            out += &format!("\n내리기:\n\n```bash\n{}\n```\n", stop.join("\n"));
        }
        out += &format!(
            "\n## 막히면 묻기\n\n이 폴더와 오류 로그를 에이전트에게 보여 주고 물어본다. 예:\n\n\
             - \"이 폴더의 serve/를 내 장비에서 띄우려면 어떤 값을 바꿔야 해?\"\n\
             - \"configs/{config}.yaml 의 메모리 설정이 내 GPU에도 맞아?\"\n\
             - \"이 오류가 JOURNEY.md에 적힌 것과 같은 원인이야?\"\n"
        );

        out += "\n## 담은 파일\n\n";
        for (path, _) in files {
            out += &format!("- `serve/{path}`\n");
        }
        for script in self.unrecorded_scripts() {
            out += &format!("- `serve/{script}`: 없음\n");
        }
        if self.cell.topology == "multi" {
            let logs = self.worker_logs();
            let kept = if logs.is_empty() {
                "메인에서 찾지 못함".to_owned()
            } else {
                format!("메인에 있고 담지 않음(`{}`)", logs.join("`, `"))
            };
            out += &format!("- 워커 쪽 로그: {kept}. 워커에 넘긴 값은 `serve/envs/.env.cluster`, `.env.interconnect`\n");
        }
        let values = self.values();
        if values.is_empty() {
            out += "- resolved.json: 없음\n";
        } else {
            out += "\n### 값만 옮긴 것\n\n`resolved.json` 원본은 담지 않고 아래 값만 옮겼다.\n\n";
            for (label, value) in values {
                out += &format!("- {label}: `{value}`\n");
            }
        }
        out += "\n## 이미 아는 차이\n\n<<작성: 받는 사람 장비에서 달라질 수 있는 것을 한 줄씩. 없으면 없다고 적기>>\n";
        Ok(out)
    }

    fn journey(&self) -> String {
        let mut out = String::from(
            "# 미검증 작업 기록\n\n\"미검증\"은 아래 내용을 따로 다시 확인하지 않았다는 뜻이다. \
             `serve/`에 없는 저장소 도구 이름이 나오면 찾지 않아도 된다. 태그에 담지 않았다.\n\n",
        );
        if let Some(other) = &self.other {
            let (y, m, d, h, min, _) = crate::civil(other.time + 9 * 3600);
            let word = if other.ok { SERVED } else { FAILED };
            out += &format!("이 설정에는 {y}-{m:02}-{d:02} {h:02}:{min:02}(KST)의 {word} 기록도 있다. 담은 파일은 지금 폴더의 것이다.\n\n");
        }
        for (title, hint) in [
            ("막힌 곳", "어디서 막혔고 어떻게 넘었는지"),
            ("버린 방법", "해 보고 버린 것과 이유"),
            (
                "값의 이유",
                "설정값이 왜 그 값인지. 근거가 불확실하면 그렇다고 적기",
            ),
        ] {
            out += &format!("## {title}\n\n<<작성: {hint}>>\n\n");
        }
        out
    }

    fn payload(
        &self,
        name: &Name,
        result: &str,
        base_model: Option<&str>,
        missing: &[String],
    ) -> Value {
        let values: crate::serde_json::Map<String, Value> = self
            .values()
            .into_iter()
            .map(|(k, v)| (k.to_owned(), Value::String(v)))
            .collect();
        let mut doc = json!({
            "identity": {
                "base_model": base_model, "model": name.model, "vllm": name.vllm, "config": self.cell.config,
                "topology": self.cell.topology, "plane": self.cell.plane, "hw": name.hw,
            },
            "result": result,
            "summary": self.summary(name, result),
            "missing": missing,
            "values": values,
        });
        if !self.record.ok {
            doc["measurement"] = json!({ "verdict": FAILED });
            return doc;
        }
        doc["cell_grade"] = json!("lite");
        if record::file_name(&self.record.path).starts_with("lite_warm_") {
            let source = self
                .record
                .path
                .strip_prefix(&self.cell.repo)
                .unwrap_or(&self.record.path);
            doc["measurement_config"] =
                json!({ "bench_mode": "lite", "source": source.to_string_lossy() });
        }
        doc
    }
}

fn taken(request: &Request<'_>, git_dir: &Path, tag: &str) -> bool {
    let reference = format!("refs/tags/{tag}");
    let local = crate::git::Git::new(git_dir)
        .try_out(&["rev-parse", "--verify", "--quiet", &reference])
        .is_some();
    let remote = crate::git::Git::authenticated(git_dir, request.repo, request.remote)
        .ls_remote(request.remote, &reference)
        .is_ok_and(|rows| !rows.is_empty());
    local || remote
}

/// Writes a draft. `git_dir` is where tags are looked up.
///
/// # Errors
/// When there is no matching record or a needed value cannot be read.
pub fn make(request: &Request<'_>, git_dir: &Path) -> Result<Draft> {
    let cell = Cell::open(
        request.repo,
        request.config,
        request.topology,
        request.plane,
    )?;
    let (record, other) = pick(&cell, request.failed)?;
    let manifest = read_yaml(&cell.dir.join("manifest.yaml"))?;
    let serving = read_yaml(&cell.dir.join(format!("configs/{}.yaml", cell.config)))?;
    let resolved = read_json(&cell.dir.join("resolved.json")).ok();
    let vars = cell.vars();
    let mut name = name::derive(&cell, &record, &serving, &manifest)?;
    if taken(request, git_dir, &name.tag) {
        let stamp = crate::kst_stamp(crate::now());
        name.tag = format!("{}-t{}", name.tag, &stamp[..10]);
    }
    let result = if record.ok { SERVED } else { FAILED };
    let source = Source {
        cell,
        record,
        other,
        manifest,
        serving,
        resolved,
        vars,
        request,
    };

    let mut originals = Vec::new();
    for file in serve_files(&source.cell)? {
        let path = source.cell.dir.join(&file);
        let bytes = std::fs::read(&path)
            .or_else(|e| fail(format!("읽을 수 없습니다: {} ({e})", path.display())))?;
        originals.push((file, bytes));
    }
    if originals.is_empty() {
        return fail("담을 서빙 파일이 없습니다.");
    }
    let envs: Vec<PathBuf> = originals
        .iter()
        .filter(|(f, _)| f == ".env" || Path::new(f).starts_with("envs"))
        .map(|(f, _)| source.cell.dir.join(f))
        .collect();
    let envs: Vec<&Path> = envs.iter().map(PathBuf::as_path).collect();
    let mut texts: Vec<String> = originals
        .iter()
        .map(|(_, b)| String::from_utf8_lossy(b).into_owned())
        .collect();
    if !source.record.ok {
        texts.extend(last_error(&source.record.path));
    }
    let slots = Slots::collect(&source.manifest, &envs, &texts);

    let dir = folder(source.request)?;
    let payload = dir.join("payload");
    let mut files = Vec::new();
    for (file, bytes) in originals {
        let target = payload.join("serve").join(&file);
        let scrubbed = slots.apply_bytes(bytes);
        write(&target, &scrubbed)?;
        let mode = std::fs::metadata(source.cell.dir.join(&file))
            .and_then(|m| std::fs::set_permissions(&target, m.permissions()));
        mode.or_else(|e| fail(format!("파일 권한을 옮기지 못했습니다: {file} ({e})")))?;
        files.push((file, String::from_utf8_lossy(&scrubbed).into_owned()));
    }
    let base_model = source.base_model();
    let missing = source.missing(base_model.as_deref());
    write(
        &payload.join("README.md"),
        slots.apply(&source.readme(&name, result, &slots, &files)?),
    )?;
    write(&payload.join("JOURNEY.md"), source.journey())?;
    let doc = source.payload(&name, result, base_model.as_deref(), &missing);
    write(
        &payload.join("PAYLOAD.json"),
        slots.apply(&crate::json_text(&doc)),
    )?;
    let dockerfile = (source.cell.plane == "venv")
        .then(|| cell_dockerfile(&source.cell))
        .transpose()?;
    let draft = json!({
        "dockerfile": dockerfile,
        "tag": name.tag, "result": result, "remote": source.request.remote, "new_words": name.new_words,
        "config": source.cell.config, "topology": source.cell.topology, "plane": source.cell.plane,
    });
    write(&dir.join("draft.json"), crate::json_text(&draft))?;
    Ok(Draft {
        dir,
        tag: name.tag,
        result,
        new_words: name.new_words,
        missing,
        record: source.record.path,
    })
}

/// Variables of the env files a draft carries.
pub fn draft_vars(serve: &Path, config: &str) -> Vec<(String, String)> {
    let mut vars = env_file(&serve.join(".env"));
    vars.extend(env_file(&serve.join("envs/.env.cluster")));
    vars.extend(env_file(&serve.join(format!("envs/.env.{config}"))));
    vars
}
