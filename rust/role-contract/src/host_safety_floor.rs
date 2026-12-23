//! The memory-watchdog floor terraforming records per node in manifest `host_safety` (plan_26120817 D6'/D6'').
//!
//! The installer derives `mem_floor_mib` from the scanned facts (`gpu_memory_model`, `gpu_model`, host `MemTotal`)
//! and writes the provenance next to it (`mem_floor_source`). Other skills and the installed watchdog read only the
//! manifest value; the constants below are local to this installer (workflow.md: a local constant of one file).
//! Where the facts give no verified ground the field is left `__REQUIRED__`: the agent finds a web-grounded value and
//! the human approves it at the terraforming plan HITL. The emitter never invents a number.
//!
//! The same block carries the margin of the discrete-only VRAM watchdog (`vram_margin_mib`, plan_26120817 D6'''): the
//! MiB a serving process may hold above its applied budget (CUDA-graph pool, allocator fragmentation, the profiling
//! underestimate vLLM itself pads) before the watchdog trips. No field evidence exists for any discrete GPU yet, so a
//! discrete node gets `__REQUIRED__` with an `underivable(...)` source; a unified node gets `null` with a
//! `not-applicable(...)` source (the watchdog is never installed there), so the absence is written, not silent.
//!
//! [`read_mem_floor_mib`] and [`read_vram_watchdog_inputs`] are the readers of the installer and the watchdog: they fail
//! closed on an absent, `__REQUIRED__` or non-integer value and never fall back to a number.

use agent_runtime_support::serde_json::{Map, Value};

/// Field-verified floors: (gpu_memory_model, gpu_model substring, MiB, provenance). A closed list; a new row needs its
/// own field evidence.
#[rustfmt::skip]
const FIELD_VERIFIED: [(&str, &str, u64, &str); 1] = [
    // GB10 (128 GB unified): the relaxed floor approved after the 2026-12-11 main-node audit found that the old
    // 10240 MiB floor overlapped the normal ~8 GiB settling point of gmu 0.90 (plan_26121117).
    ("unified", "GB10", 6144, "field-verified(GB10 unified · main audit 2026-12-11 · plan_26121117)"),
];

/// The derived floor of one node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostSafetyFloor {
    /// `None` = underivable from the scanned facts (`__REQUIRED__` in the emitted block).
    pub mem_floor_mib: Option<u64>,
    pub mem_floor_source: String,
    /// The measured host `MemTotal` (MiB) the derivation saw; recorded for the later re-derivation and HITL.
    pub host_ram_mib: Option<u64>,
    /// The probed online CPU count (the `BUILD_JOBS` render input) and where it came from; `None` = unprobed.
    pub host_cpu_count: Option<crate::scan_node_probe::CpuCount>,
    /// The VRAM watchdog margin as derived (never a number today: see [`VramMargin`]).
    pub vram_margin: VramMargin,
}

/// The VRAM watchdog margin of a node as the emitter derives it. There is no field-verified row, so the emitter never
/// writes a number; the human-approved value replaces `__REQUIRED__` in the manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VramMargin {
    /// Unified memory: the discrete-only watchdog does not apply; emitted as `null` with the reason as the source.
    NotApplicable(String),
    /// Discrete (or an unknown memory model): emitted as `__REQUIRED__` with an `underivable(...)` source.
    Required(String),
}

impl VramMargin {
    fn derive(gpu_memory_model: Option<&str>, gpu_model: Option<&str>) -> VramMargin {
        match gpu_memory_model {
            Some("unified") => VramMargin::NotApplicable(format!(
                "not-applicable({GPU_MEMORY_MODEL_UNIFIED}: the VRAM watchdog is discrete-only)"
            )),
            other => VramMargin::Required(format!(
                "underivable(gpu_memory_model={}, gpu_model={}): no field-verified VRAM margin; web-grounded value + terraforming plan HITL required",
                other.unwrap_or("unknown"),
                gpu_model.unwrap_or("unknown"),
            )),
        }
    }

    fn value(&self) -> Value {
        match self {
            VramMargin::NotApplicable(_) => Value::Null,
            VramMargin::Required(_) => Value::from(REQUIRED),
        }
    }

    pub fn source(&self) -> &str {
        match self {
            VramMargin::NotApplicable(source) | VramMargin::Required(source) => source,
        }
    }
}

const REQUIRED: &str = "__REQUIRED__";
const GPU_MEMORY_MODEL_UNIFIED: &str = "gpu_memory_model=unified";

/// The node's GPU memory model as the manifest records it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuMemoryModel {
    Unified,
    Discrete,
}

/// The top-level `gpu_memory_model`; null, `unknown` or anything else is an error (plan_26120817 D6'').
pub fn read_gpu_memory_model(manifest: &Value) -> Result<GpuMemoryModel, String> {
    match manifest.get("gpu_memory_model").and_then(Value::as_str) {
        Some("unified") => Ok(GpuMemoryModel::Unified),
        Some("discrete") => Ok(GpuMemoryModel::Discrete),
        other => Err(format!(
            "manifest gpu_memory_model 이 unified|discrete 가 아니다(got={}) — terraforming 초기화 갱신(scan) 먼저 (plan_26120817 D6'')",
            other.unwrap_or("null/absent")
        )),
    }
}

/// A positive integer field of `host_safety` and its non-empty `*_source`; absent, `__REQUIRED__`, non-integer or a
/// missing source is an error naming the field.
fn read_host_safety_mib(
    manifest: &Value,
    field: &str,
    source_field: &str,
) -> Result<(u64, String), String> {
    let block = manifest
        .get("host_safety")
        .ok_or_else(|| format!("manifest host_safety 블록 부재 — host_safety.{field} 를 읽을 수 없다(terraforming emit 먼저)"))?;
    let value = block.get(field);
    let mib = value
        .and_then(Value::as_u64)
        .filter(|mib| *mib > 0)
        .ok_or_else(|| {
            format!(
                "manifest host_safety.{field} 가 양의 정수가 아니다(got={}) — 근거 값 + terraforming plan HITL 로 기입하라(기본값 없음)",
                value.map_or_else(|| "absent".to_owned(), Value::to_string)
            )
        })?;
    let source = block
        .get(source_field)
        .and_then(Value::as_str)
        .filter(|source| !source.trim().is_empty())
        .ok_or_else(|| {
            format!("manifest host_safety.{source_field} 부재 — 값 옆 출처가 없으면 읽지 않는다")
        })?;
    Ok((mib, source.to_owned()))
}

/// `host_safety.vram_device_headroom_mib` with its source: the free VRAM the device-level VRAM watchdog rule keeps on a
/// host without per-process GPU memory accounting (WDDM / WSL2). Read only when that rule arms. No default.
pub fn read_vram_device_headroom_mib(manifest: &Value) -> Result<(u64, String), String> {
    read_host_safety_mib(
        manifest,
        "vram_device_headroom_mib",
        "vram_device_headroom_source",
    )
}

/// `host_safety.mem_floor_mib` (the memory watchdog threshold) with its source. No default.
pub fn read_mem_floor_mib(manifest: &Value) -> Result<(u64, String), String> {
    read_host_safety_mib(manifest, "mem_floor_mib", "mem_floor_source")
}

/// An explicitly approved absolute floor, when present. Older manifests retain the legacy ETA default.
pub fn read_hard_floor_mib(manifest: &Value) -> Result<Option<(u64, String)>, String> {
    let block = manifest.get("host_safety");
    let has_value = block.and_then(|v| v.get("hard_floor_mib")).is_some();
    let has_source = block.and_then(|v| v.get("hard_floor_source")).is_some();
    if !has_value && !has_source {
        return Ok(None);
    }
    let (floor, source) = read_host_safety_mib(manifest, "hard_floor_mib", "hard_floor_source")?;
    let (band, _) = read_mem_floor_mib(manifest)?;
    if floor >= band {
        return Err("host_safety.hard_floor_mib must be less than mem_floor_mib".into());
    }
    Ok(Some((floor, source)))
}

/// What the VRAM watchdog reads from the manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VramWatchdogInputs {
    pub vram_margin_mib: u64,
    pub vram_margin_source: String,
}

/// The VRAM watchdog's manifest inputs. `Ok(None)` = unified (not applicable, the caller says so and does not arm);
/// unknown memory model or a missing/`__REQUIRED__` margin on a discrete node is an error (fail-closed).
pub fn read_vram_watchdog_inputs(manifest: &Value) -> Result<Option<VramWatchdogInputs>, String> {
    match read_gpu_memory_model(manifest)? {
        GpuMemoryModel::Unified => Ok(None),
        GpuMemoryModel::Discrete => {
            let (vram_margin_mib, vram_margin_source) =
                read_host_safety_mib(manifest, "vram_margin_mib", "vram_margin_source")?;
            Ok(Some(VramWatchdogInputs {
                vram_margin_mib,
                vram_margin_source,
            }))
        }
    }
}

/// Derive the floor of a node from its scanned facts.
pub fn derive(
    gpu_memory_model: Option<&str>,
    gpu_model: Option<&str>,
    host_ram_mib: Option<u64>,
    host_cpu_count: Option<crate::scan_node_probe::CpuCount>,
) -> HostSafetyFloor {
    let vram_margin = VramMargin::derive(gpu_memory_model, gpu_model);
    let verified = FIELD_VERIFIED.iter().find(|(model, gpu, _, _)| {
        gpu_memory_model == Some(*model) && gpu_model.is_some_and(|name| name.contains(gpu))
    });
    match verified {
        Some((_, _, floor, source)) => HostSafetyFloor {
            mem_floor_mib: Some(*floor),
            mem_floor_source: (*source).to_owned(),
            host_ram_mib,
            host_cpu_count,
            vram_margin,
        },
        None => HostSafetyFloor {
            mem_floor_mib: None,
            mem_floor_source: format!(
                "underivable(gpu_memory_model={}, gpu_model={}, host_ram_mib={}): web-grounded value + terraforming plan HITL required",
                gpu_memory_model.unwrap_or("unknown"),
                gpu_model.unwrap_or("unknown"),
                host_ram_mib.map_or_else(|| "unknown".to_owned(), |mib| mib.to_string()),
            ),
            host_ram_mib,
            host_cpu_count,
            vram_margin,
        },
    }
}

impl HostSafetyFloor {
    /// The `host_safety` lines of the emitted manifest (YAML block text, two-space indent, no `installed` key:
    /// that one is the human's Y/N answer).
    pub fn yaml_lines(&self) -> String {
        let floor = self
            .mem_floor_mib
            .map_or_else(|| "__REQUIRED__".to_owned(), |mib| mib.to_string());
        let ram = self
            .host_ram_mib
            .map_or_else(|| "null".to_owned(), |mib| mib.to_string());
        let (cpus, cpus_source) = match &self.host_cpu_count {
            Some(probed) => (probed.count.to_string(), probed.source),
            None => ("null".to_owned(), "unprobed"),
        };
        format!(
            "host_safety:\n  mem_floor_mib: {floor}   # 메모리 워치독 MemAvailable 하한(MiB) · 스킬·워치독은 이 값만 읽는다\n  mem_floor_source: \"{}\"\n  host_ram_mib: {ram}   # /proc/meminfo MemTotal 실측\n  host_cpu_count: {cpus}   # 온라인 CPU 수 실측(BUILD_JOBS 렌더 입력)\n  host_cpu_count_source: \"{cpus_source}\"\n  vram_margin_mib: {vram}   # discrete 전용 VRAM 워치독 여유(MiB) · unified 는 null(미적용)\n  vram_margin_source: \"{}\"\n",
            self.mem_floor_source,
            self.vram_margin.source(),
            vram = match self.vram_margin.value() {
                Value::Null => "null".to_owned(),
                other => other.as_str().unwrap_or_default().to_owned(),
            },
        )
    }

    /// The same fields as a JSON object, for the YAML writer of the sub assembly.
    pub fn fields(&self) -> Map<String, Value> {
        let mut out = Map::new();
        out.insert(
            "mem_floor_mib".into(),
            self.mem_floor_mib
                .map_or_else(|| Value::from("__REQUIRED__"), Value::from),
        );
        out.insert(
            "mem_floor_source".into(),
            self.mem_floor_source.clone().into(),
        );
        out.insert(
            "host_ram_mib".into(),
            self.host_ram_mib.map_or(Value::Null, Value::from),
        );
        out.insert(
            "host_cpu_count".into(),
            self.host_cpu_count
                .as_ref()
                .map_or(Value::Null, |probed| Value::from(probed.count)),
        );
        out.insert(
            "host_cpu_count_source".into(),
            Value::from(
                self.host_cpu_count
                    .as_ref()
                    .map_or("unprobed", |probed| probed.source),
            ),
        );
        out.insert("vram_margin_mib".into(), self.vram_margin.value());
        out.insert(
            "vram_margin_source".into(),
            Value::from(self.vram_margin.source()),
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_hard_floor_requires_provenance_and_order() {
        let parse = |s: &str| agent_runtime_support::yaml::from_str(s).unwrap();
        let ok = parse("host_safety:\n  mem_floor_mib: 4096\n  mem_floor_source: approved\n  hard_floor_mib: 3072\n  hard_floor_source: approved\n");
        assert_eq!(
            read_hard_floor_mib(&ok).unwrap(),
            Some((3072, "approved".into()))
        );
        for extra in [
            "  hard_floor_mib: 4096\n  hard_floor_source: approved\n",
            "  hard_floor_mib: 3072\n",
            "  hard_floor_mib: 0\n  hard_floor_source: approved\n",
        ] {
            let m = parse(&format!(
                "host_safety:\n  mem_floor_mib: 4096\n  mem_floor_source: approved\n{extra}"
            ));
            assert!(read_hard_floor_mib(&m).is_err());
        }
        let legacy = parse("host_safety:\n  mem_floor_mib: 6144\n  mem_floor_source: legacy\n");
        assert_eq!(read_hard_floor_mib(&legacy).unwrap(), None);
    }

    #[test]
    fn the_device_headroom_is_read_with_its_source_and_never_defaulted() {
        let m = |t: &str| agent_runtime_support::yaml::from_str(t).unwrap();
        assert_eq!(
            read_vram_device_headroom_mib(&m(
                "host_safety:\n  vram_device_headroom_mib: 1024\n  vram_device_headroom_source: \"fixture\"\n"
            )),
            Ok((1024, "fixture".to_owned()))
        );
        for bad in [
            "host_safety:\n  vram_margin_mib: 1536\n  vram_margin_source: \"x\"\n",
            "host_safety:\n  vram_device_headroom_mib: __REQUIRED__\n  vram_device_headroom_source: \"x\"\n",
            "host_safety:\n  vram_device_headroom_mib: 1024\n",
        ] {
            assert!(read_vram_device_headroom_mib(&m(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn gb10_unified_is_the_field_verified_floor() {
        let cpus = crate::scan_node_probe::CpuCount {
            count: 20,
            source: crate::scan_node_probe::CPU_COUNT_NPROC_SOURCE,
        };
        let floor = derive(
            Some("unified"),
            Some("NVIDIA GB10"),
            Some(124_000),
            Some(cpus),
        );
        assert_eq!(floor.mem_floor_mib, Some(6144));
        assert!(floor.yaml_lines().contains("host_cpu_count: 20"));
        assert!(floor
            .yaml_lines()
            .contains("host_cpu_count_source: \"probe:nproc\""));
        assert_eq!(floor.fields()["host_cpu_count"], 20);
        assert_eq!(
            floor.mem_floor_source,
            "field-verified(GB10 unified · main audit 2026-12-11 · plan_26121117)"
        );
        assert!(floor.yaml_lines().contains("mem_floor_mib: 6144"));
        assert!(!floor.yaml_lines().contains("installed"));
    }

    #[test]
    fn other_nodes_are_left_required_with_the_facts_in_the_source() {
        for (model, gpu) in [
            (Some("discrete"), Some("NVIDIA GeForce RTX 5090")),
            (Some("unified"), Some("NVIDIA Thor")),
            (None, Some("NVIDIA GB10")),
            (Some("discrete"), Some("NVIDIA GB10")),
        ] {
            let floor = derive(model, gpu, Some(64_000), None);
            assert_eq!(floor.mem_floor_mib, None, "{model:?} {gpu:?}");
            assert!(floor.mem_floor_source.starts_with("underivable("));
            assert!(floor.mem_floor_source.contains("host_ram_mib=64000"));
            assert!(floor.yaml_lines().contains("mem_floor_mib: __REQUIRED__"));
            assert!(floor.yaml_lines().contains("host_cpu_count: null"));
            assert_eq!(floor.fields()["host_cpu_count_source"], "unprobed");
        }
    }

    #[test]
    fn the_vram_margin_is_required_on_discrete_and_not_applicable_on_unified() {
        let discrete = derive(
            Some("discrete"),
            Some("NVIDIA GeForce RTX 5090"),
            Some(64_000),
            None,
        );
        assert!(discrete
            .yaml_lines()
            .contains("vram_margin_mib: __REQUIRED__"));
        assert!(discrete
            .vram_margin
            .source()
            .starts_with("underivable(gpu_memory_model=discrete"));
        assert_eq!(discrete.fields()["vram_margin_mib"], "__REQUIRED__");
        let unified = derive(Some("unified"), Some("NVIDIA GB10"), Some(124_000), None);
        assert!(unified.yaml_lines().contains("vram_margin_mib: null"));
        assert!(unified
            .yaml_lines()
            .contains("vram_margin_source: \"not-applicable(gpu_memory_model=unified"));
        assert!(unified.fields()["vram_margin_mib"].is_null());
        let emitted = agent_runtime_support::yaml::from_str(&unified.yaml_lines()).unwrap();
        assert!(emitted["host_safety"]["vram_margin_mib"].is_null());
    }

    fn manifest(text: &str) -> Value {
        agent_runtime_support::yaml::from_str(text).unwrap()
    }

    #[test]
    fn the_readers_fail_closed_and_never_default() {
        let ok = manifest("gpu_memory_model: discrete\nhost_safety:\n  mem_floor_mib: 8192\n  mem_floor_source: \"web(x)\"\n  vram_margin_mib: 1024\n  vram_margin_source: \"web(y)\"\n");
        assert_eq!(
            read_mem_floor_mib(&ok).unwrap(),
            (8192, "web(x)".to_owned())
        );
        assert_eq!(
            read_vram_watchdog_inputs(&ok).unwrap(),
            Some(VramWatchdogInputs {
                vram_margin_mib: 1024,
                vram_margin_source: "web(y)".into()
            })
        );
        let unified = manifest("gpu_memory_model: unified\nhost_safety:\n  mem_floor_mib: 10240\n  mem_floor_source: \"f\"\n");
        assert_eq!(read_vram_watchdog_inputs(&unified).unwrap(), None);
        for bad in [
            "gpu_memory_model: discrete\nhost_safety:\n  vram_margin_mib: __REQUIRED__\n  vram_margin_source: \"underivable(x)\"\n",
            "gpu_memory_model: discrete\nhost_safety:\n  mem_floor_mib: 1\n",
            "gpu_memory_model: discrete\nhost_safety:\n  vram_margin_mib: 1024\n",
            "gpu_memory_model: discrete\n",
            "gpu_memory_model: unknown\nhost_safety:\n  vram_margin_mib: 1024\n  vram_margin_source: \"s\"\n",
            "host_safety:\n  vram_margin_mib: 1024\n  vram_margin_source: \"s\"\n",
        ] {
            assert!(read_vram_watchdog_inputs(&manifest(bad)).is_err(), "{bad}");
        }
        for bad in [
            "host_safety:\n  mem_floor_mib: __REQUIRED__\n  mem_floor_source: \"underivable(x)\"\n",
            "host_safety:\n  mem_floor_mib: 0\n  mem_floor_source: \"s\"\n",
            "host_safety:\n  mem_floor_mib: 10240\n",
            "gpu_memory_model: unified\n",
        ] {
            assert!(read_mem_floor_mib(&manifest(bad)).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod cpu_count_tests {
    use crate::scan_node_probe::parse_cpuinfo_processors;

    #[test]
    fn cpuinfo_processor_rows_are_counted() {
        let text = "processor\t: 0\nBogoMIPS\t: 2000\n\nprocessor\t: 1\nmodel name : x\n";
        assert_eq!(parse_cpuinfo_processors(text), Some(2));
        assert_eq!(parse_cpuinfo_processors("BogoMIPS : 1\n"), None);
    }
}

pub fn host_profile(model: Option<&str>, wsl: bool) -> Option<&'static str> {
    match model {
        Some("unified") => Some("unified"),
        Some("discrete") if wsl => Some("wsl_discrete"),
        Some("discrete") => Some("linux_discrete"),
        _ => None,
    }
}

pub fn local_profile(model: Option<&str>) -> Option<&'static str> {
    let wsl = std::path::Path::new("/dev/dxg").exists()
        || std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .is_ok_and(|s| s.to_lowercase().contains("microsoft"));
    host_profile(model, wsl)
}

pub const PROFILE_SOURCE: &str = "scan:gpu_memory_model + /dev/dxg or Microsoft kernel release";

#[test]
fn scan_host_profiles() {
    assert_eq!(host_profile(Some("unified"), false), Some("unified"));
    assert_eq!(host_profile(Some("discrete"), true), Some("wsl_discrete"));
    assert_eq!(
        host_profile(Some("discrete"), false),
        Some("linux_discrete")
    );
    assert_eq!(host_profile(None, false), None);
}
