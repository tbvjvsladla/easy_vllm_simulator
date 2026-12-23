//! Replaces personal values in serving files with `__HINT_*__` placeholders.

use std::path::Path;

use crate::pii::{generic_pii, matches, SECRETS};
use crate::{env_file, record, Value};

/// One personal value and its placeholder.
pub struct Slot {
    /// The text that is replaced; paths carry no leading `/`.
    value: String,
    pub placeholder: String,
    pub meaning: &'static str,
    pub example: &'static str,
    /// A path found outside the manifests stays where it is written as a shell default.
    keeps_default: bool,
    /// A credential is found by [`secret_hits`], other values by [`word_hits`].
    secret: bool,
}

/// The values replaced in one draft.
#[derive(Default)]
pub struct Slots(pub Vec<Slot>);

fn describe(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "NAS_MODEL_DIR" => ("모델 체크포인트를 둔 폴더", "data/models"),
        "QUANT_MODEL_DIR" => ("양자화 모델을 둔 폴더", "data/quant_models"),
        "TIKTOKEN_DIR" => ("tiktoken 캐시 폴더", "data/tiktoken_cache"),
        "PLE_MMAP_DIR" => ("PLE mmap 스테이징 폴더", "data/ple_mmap"),
        "WORK_DIR" => ("이 저장소를 둔 폴더", "data/easy_vllm"),
        "HOME_DIR" => ("사용자 홈 폴더", "data/user"),
        "NODE_IP" => ("노드 사이 통신에 쓰는 IP", "192.0.2.10"),
        "HOSTNAME" => ("장비 이름", "gpu-node-1"),
        "SSH_USER" => ("SSH 계정", "user"),
        "NIC" => ("노드 사이 통신 랜카드 이름(`ip link`)", "eth0"),
        "HCA" => (
            "노드 사이 RDMA 장치 이름(`ibdev2netdev` 줄의 첫 이름, 랜카드 이름과 다르다)",
            "mlx5_0",
        ),
        "SECRET" => ("비밀 값(토큰·키·비밀번호)", "자기 값"),
        _ => ("개인 경로", "data/path"),
    }
}

/// Words in a manifest that name no person or machine.
fn is_public(value: &str) -> bool {
    value.len() < 3
        || matches!(
            value,
            "main" | "sub" | "local" | "true" | "false" | "0.0.0.0" | "127.0.0.1" | "localhost"
        )
}

/// `(kind, value)` pairs of the personal values a manifest holds.
pub fn manifest_values(manifest: &Value) -> Vec<(&'static str, String)> {
    let mut found: Vec<(&'static str, &Value)> = vec![
        ("NAS_MODEL_DIR", &manifest["nas_model_path"]),
        ("QUANT_MODEL_DIR", &manifest["quant_model_path"]),
        ("TIKTOKEN_DIR", &manifest["tiktoken_host_path"]),
        ("PLE_MMAP_DIR", &manifest["ple_mmap_host_path"]),
        ("WORK_DIR", &manifest["library"]["repo_root"]),
        ("NIC", &manifest["interconnect"]["socket_iface"]),
    ];
    for node in manifest["nodes"].as_array().into_iter().flatten() {
        found.push(("WORK_DIR", &node["work_dir"]));
        found.push(("NODE_IP", &node["host"]));
        found.push(("HOSTNAME", &node["hostname"]));
        found.push(("HOSTNAME", &node["node_name"]));
        found.push(("SSH_USER", &node["ssh_user"]));
    }
    for card in manifest["interconnect"]["hca_devices"]
        .as_array()
        .into_iter()
        .flatten()
    {
        found.push(("HCA", card));
    }
    for point in manifest["library"]["access_points"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, p)| p)
    {
        found.push(("PATH", &point["identity_file"]));
        found.push(("PATH", &point["known_hosts"]));
    }
    found
        .into_iter()
        .filter_map(|(kind, value)| {
            let value = value.as_str()?;
            // A `host` may be a name instead of an address.
            let kind = if kind == "NODE_IP" && value.parse::<std::net::Ipv4Addr>().is_err() {
                "HOSTNAME"
            } else {
                kind
            };
            (!is_public(value)).then(|| (kind, value.to_owned()))
        })
        .collect()
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric()
}

fn is_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The text an env value spells out: a shell default counts, a bare reference to a variable does not.
fn literal(value: &str) -> &str {
    if let Some(body) = value.strip_prefix("${").and_then(|v| v.strip_suffix('}')) {
        let rest = body.trim_start_matches(is_name);
        let default = rest.strip_prefix(":-").or_else(|| rest.strip_prefix('-'));
        return default.map_or("", |d| literal(d.trim_matches(['"', '\''])));
    }
    match value.strip_prefix('$') {
        Some(name) if name.chars().all(is_name) => "",
        _ => value,
    }
}

/// Words written where a key is required but none is used.
const STAND_INS: [&str; 9] = [
    "true", "false", "none", "null", "empty", "dummy", "token", "changeme", "test",
];

/// Values of the env variables whose name says they are a credential.
pub fn secret_values(pairs: Vec<(String, String)>) -> impl Iterator<Item = String> {
    pairs.into_iter().filter_map(|(key, value)| {
        let named = key.to_ascii_uppercase().split('_').any(|part| {
            // `TIKTOKEN_…` names a tokenizer cache.
            part != "TIKTOKEN"
                && ["TOKEN", "KEY", "SECRET", "PASSWORD"]
                    .iter()
                    .any(|w| part.ends_with(w))
        });
        let value = literal(&value);
        let lower = value.to_ascii_lowercase();
        let placeholder = value.contains("__HINT_") || value.starts_with('<');
        let plain = STAND_INS.contains(&lower.as_str())
            || lower.chars().all(|c| c == 'x')
            // A short number is a setting, such as a token count.
            || (value.len() < 8 && lower.chars().all(|c| c.is_ascii_digit()));
        // Shorter values would be found all over ordinary text.
        (named && !placeholder && !plain && value.len() >= 4).then(|| value.to_owned())
    })
}

/// Whether `before` ends inside the default of `${NAME:-/…`, up to the path's leading `/`.
pub fn is_shell_default(before: &str) -> bool {
    let before = before.strip_suffix('/').unwrap_or(before);
    before
        .strip_suffix(":-")
        .and_then(|head| head.rsplit_once("${"))
        .is_some_and(|(_, name)| !name.is_empty() && name.chars().all(is_name))
}

/// Byte offsets of `value`, ignoring ASCII case.
fn occurrences(text: &str, value: &str) -> Vec<usize> {
    // ASCII lowering keeps every byte offset.
    let lower = text.to_ascii_lowercase();
    lower
        .match_indices(&value.to_ascii_lowercase())
        .map(|(at, _)| at)
        .collect()
}

/// A letters-only credential shorter than this can be part of an ordinary word.
const ORDINARY_WORD_BELOW: usize = 12;

/// Byte ranges of the `__HINT_…__` placeholders already written into `text`.
fn placeholders(text: &str) -> Vec<std::ops::Range<usize>> {
    const OPEN: &str = "__HINT_";
    text.match_indices(OPEN)
        .filter_map(|(start, _)| {
            let body = &text[start + OPEN.len()..];
            let length = body.find("__")?;
            body[..length]
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                .then(|| start..start + OPEN.len() + length + 2)
        })
        .collect()
}

/// Byte offsets of a credential outside placeholders, whatever is attached to it.
/// A short letters-only one counts only with no letter, digit or `_` on either side.
pub fn secret_hits(text: &str, value: &str) -> Vec<usize> {
    let ordinary =
        value.len() < ORDINARY_WORD_BELOW && value.chars().all(|c| c.is_ascii_alphabetic());
    let written = placeholders(text);
    occurrences(text, value)
        .into_iter()
        .filter(|&at| {
            let end = at + value.len();
            let joined = text[..at].ends_with(is_name) || text[end..].starts_with(is_name);
            !(ordinary && joined) && !written.iter().any(|p| p.start <= at && end <= p.end)
        })
        .collect()
}

/// Byte offsets where `value` stands as a whole word, ignoring ASCII case.
pub fn word_hits(text: &str, value: &str) -> Vec<usize> {
    occurrences(text, value)
        .into_iter()
        .filter(|at| {
            let before = text[..*at].chars().next_back();
            let after = text[at + value.len()..].chars().next();
            let joins = |edge: Option<char>, inner: Option<char>| {
                edge.is_some_and(is_word) && inner.is_some_and(is_word)
            };
            !joins(before, value.chars().next()) && !joins(after, value.chars().next_back())
        })
        .collect()
}

impl Slots {
    /// Collects the values of the manifest, the env files and the texts themselves.
    pub fn collect(manifest: &Value, envs: &[&Path], texts: &[String]) -> Self {
        let mut values = manifest_values(manifest);
        let manifest_count = values.len();
        for path in envs {
            let pairs = env_file(path);
            values.extend(secret_values(pairs.clone()).map(|v| ("SECRET", v)));
            for (key, value) in pairs {
                let kind = match key.as_str() {
                    "NAS_MODEL_PATH" => "NAS_MODEL_DIR",
                    "QUANT_MODEL_PATH" => "QUANT_MODEL_DIR",
                    "TIKTOKEN_HOST_PATH" => "TIKTOKEN_DIR",
                    "PLE_MMAP_HOST_PATH" => "PLE_MMAP_DIR",
                    "SSH_USER" => "SSH_USER",
                    k if k.ends_with("_IP") => "NODE_IP",
                    _ => continue,
                };
                if !is_public(&value) && !value.starts_with("./") {
                    values.push((kind, value));
                }
            }
        }
        for text in texts {
            for (at, found) in generic_pii("abs-op-path")
                .into_iter()
                .flat_map(|p| matches(p, text))
            {
                if found.starts_with("/home/") && !is_shell_default(&text[..at]) {
                    let home: Vec<&str> = found.splitn(4, '/').take(3).collect();
                    values.push(("HOME_DIR", home.join("/")));
                }
            }
            let addresses = generic_pii("private-ipv4").into_iter().chain(
                SECRETS
                    .iter()
                    .filter(|(n, _)| *n == "tailscale-ip")
                    .map(|(_, p)| p),
            );
            for pattern in addresses {
                for (_, found) in matches(pattern, text) {
                    if found.parse::<std::net::Ipv4Addr>().is_ok() {
                        values.push(("NODE_IP", found.to_owned()));
                    }
                }
            }
            for (_, found) in generic_pii("spark-host")
                .into_iter()
                .flat_map(|p| matches(p, text))
            {
                values.push(("HOSTNAME", found.to_owned()));
            }
        }

        let mut slots: Vec<Slot> = Vec::new();
        let mut counts: Vec<(&str, usize)> = Vec::new();
        for (at, (kind, value)) in values.into_iter().enumerate() {
            let value = match kind {
                "SECRET" => value,
                _ => value.trim_matches('/').to_owned(),
            };
            let path = kind.ends_with("_DIR") || kind == "PATH";
            if value.is_empty() || slots.iter().any(|s| s.value == value) {
                continue;
            }
            let count = if let Some((_, n)) = counts.iter_mut().find(|(k, _)| *k == kind) {
                *n += 1;
                *n
            } else {
                counts.push((kind, 1));
                1
            };
            let suffix = if count == 1 {
                String::new()
            } else {
                format!("_{count}")
            };
            let (meaning, example) = describe(kind);
            slots.push(Slot {
                value,
                placeholder: format!("__HINT_{kind}{suffix}__"),
                meaning,
                example,
                keeps_default: path && at >= manifest_count,
                secret: kind == "SECRET",
            });
        }
        slots.sort_by_key(|s| std::cmp::Reverse(s.value.len()));
        Self(slots)
    }

    /// Replaces every value. Only paths that no manifest names stay as `${VAR:-…}` defaults.
    pub fn apply(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for slot in &self.0 {
            let hits = if slot.secret { secret_hits } else { word_hits };
            for at in hits(&text, &slot.value).into_iter().rev() {
                if slot.keeps_default && is_shell_default(&text[..at]) {
                    continue;
                }
                text.replace_range(at..at + slot.value.len(), &slot.placeholder);
            }
        }
        text
    }

    /// Scrubs the content of one file; bytes that are not UTF-8 are returned unchanged.
    pub fn apply_bytes(&self, bytes: Vec<u8>) -> Vec<u8> {
        match String::from_utf8(bytes) {
            Ok(text) => self.apply(&text).into_bytes(),
            Err(e) => e.into_bytes(),
        }
    }
}

/// All files below a folder.
pub fn files_below(dir: &Path) -> Vec<std::path::PathBuf> {
    record::entries(dir)
        .into_iter()
        .flat_map(|path| {
            if path.is_dir() {
                files_below(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}
