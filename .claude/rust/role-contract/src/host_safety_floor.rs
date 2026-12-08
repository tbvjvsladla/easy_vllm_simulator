//! The memory-watchdog floor terraforming records per node in manifest `host_safety` (plan_26120817 D6'/D6'').
//!
//! The installer derives `mem_floor_mib` from the scanned facts (`gpu_memory_model`, `gpu_model`, host `MemTotal`)
//! and writes the provenance next to it (`mem_floor_source`). Other skills and the installed watchdog read only the
//! manifest value; the constants below are local to this installer (workflow.md: a local constant of one file).
//! Where the facts give no verified ground the field is left `__REQUIRED__`: the agent finds a web-grounded value and
//! the human approves it at the terraforming plan HITL. The emitter never invents a number.

use agent_runtime_support::serde_json::{Map, Value};

/// Field-verified floors: (gpu_memory_model, gpu_model substring, MiB, provenance). A closed list; a new row needs its
/// own field evidence.
#[rustfmt::skip]
const FIELD_VERIFIED: [(&str, &str, u64, &str); 1] = [
    // GB10 (128 GB unified): the floor the installed watchdog runs with on the GB10 nodes, recorded as field-verified (plan_26120817 D6').
    ("unified", "GB10", 10240, "field-verified(GB10 unified)"),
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
}

/// Derive the floor of a node from its scanned facts.
pub fn derive(
    gpu_memory_model: Option<&str>,
    gpu_model: Option<&str>,
    host_ram_mib: Option<u64>,
    host_cpu_count: Option<crate::scan_node_probe::CpuCount>,
) -> HostSafetyFloor {
    let verified = FIELD_VERIFIED.iter().find(|(model, gpu, _, _)| {
        gpu_memory_model == Some(*model) && gpu_model.is_some_and(|name| name.contains(gpu))
    });
    match verified {
        Some((_, _, floor, source)) => HostSafetyFloor {
            mem_floor_mib: Some(*floor),
            mem_floor_source: (*source).to_owned(),
            host_ram_mib,
            host_cpu_count,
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
            "host_safety:\n  mem_floor_mib: {floor}   # 메모리 워치독 MemAvailable 하한(MiB) · 스킬·워치독은 이 값만 읽는다\n  mem_floor_source: \"{}\"\n  host_ram_mib: {ram}   # /proc/meminfo MemTotal 실측\n  host_cpu_count: {cpus}   # 온라인 CPU 수 실측(BUILD_JOBS 렌더 입력)\n  host_cpu_count_source: \"{cpus_source}\"\n",
            self.mem_floor_source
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
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gb10_unified_is_the_field_verified_floor() {
        let cpus = crate::scan_node_probe::CpuCount { count: 20, source: crate::scan_node_probe::CPU_COUNT_NPROC_SOURCE };
        let floor = derive(Some("unified"), Some("NVIDIA GB10"), Some(124_000), Some(cpus));
        assert_eq!(floor.mem_floor_mib, Some(10240));
        assert!(floor.yaml_lines().contains("host_cpu_count: 20"));
        assert!(floor.yaml_lines().contains("host_cpu_count_source: \"probe:nproc\""));
        assert_eq!(floor.fields()["host_cpu_count"], 20);
        assert_eq!(floor.mem_floor_source, "field-verified(GB10 unified)");
        assert!(floor.yaml_lines().contains("mem_floor_mib: 10240"));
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
