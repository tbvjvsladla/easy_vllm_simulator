//! The native `scan_node --self-test`: the regression harness of the original (`_self_test` of `scan_node.py`) over the Rust business of
//! this crate. Same cases, same check order, same stdout lines; no interpreter. Host facts (a loopback name, an unreadable interface) come
//! through [`Host`], the files of the cross-validate cases through [`Files`], the clock through [`Clock`].

use crate::manifest_gate::evaluate_manifest_value;
use crate::scan_node::{
    compare_hardware, emit_gate, evaluate_wire_gate, model_env_blocker, parse_gpu_memory,
    ExactInteger, GateArgs, GateReportValue, GpuMemory, Res, ScanTopology,
};
use crate::scan_node_files::{validate_nccl, Files, NcclValidation};
use crate::scan_node_manifest::{
    assemble_sub_values, emit_observed_manifest, Clock, ManifestScan, ScannedNode,
};
use crate::scan_node_probe::{
    scan_iface_ipv4, scan_loopback_address, Hardware, Host, Interconnect,
};
use agent_runtime_support::json::wire::{self, Record, Text};
use agent_runtime_support::serde_json::Value;
use std::path::Path;

fn j(text: &str) -> Record {
    Record::decode(wire::from_str(text).expect("self-test fixture JSON").root())
}

fn g<'a>(record: &'a Record, name: &str) -> &'a Record {
    record.get(name).unwrap_or(&Record::Null)
}

fn field_text<'a>(record: &'a Record, name: &str) -> Option<&'a str> {
    record
        .get(name)
        .and_then(Record::text)
        .and_then(Text::as_str)
}

fn eqs(value: &Record, text: &str) -> bool {
    value.text().and_then(Text::as_str) == Some(text)
}

fn eqi(value: &Record, number: i64) -> bool {
    matches!(value, Record::Integer(digits) if *digits == number.to_string())
}

fn py(flag: bool) -> &'static str {
    if flag {
        "True"
    } else {
        "False"
    }
}

fn shown(value: &Record) -> String {
    value
        .text()
        .and_then(Text::as_str)
        .map_or_else(|| value.repr(), str::to_owned)
}

fn text_has(value: &Record, needle: &str) -> bool {
    shown(value).contains(needle)
}

fn len_of(value: &Record) -> usize {
    value
        .items()
        .map_or_else(|| value.members().len(), <[Record]>::len)
}

fn fixture_hardware(record: &Record, cuda: &str, driver: &str) -> Res<Hardware> {
    let field = |name| field_text(record, name).map(str::to_owned);
    let gpus_per_node = match record.get("gpus_per_node") {
        Some(Record::Integer(digits)) => Some(ExactInteger::parse(digits)?),
        _ => None,
    };
    Ok(Hardware {
        cpu_arch: field("cpu_arch"),
        gpu_model: field("gpu_model"),
        gpus_per_node,
        cuda: field(cuda),
        driver: field(driver),
    })
}

fn fixture_interconnect(record: &Record) -> Interconnect {
    let integer = |name| match record.get(name) {
        Some(Record::Integer(digits)) => Some(digits.as_str()),
        _ => None,
    };
    let hcas = g(record, "hca_devices")
        .items()
        .unwrap_or_default()
        .iter()
        .map(shown)
        .collect();
    Interconnect::from_scan_fields(
        hcas,
        integer("gid_index"),
        field_text(record, "socket_iface").map(str::to_owned),
        integer("mtu").map(str::to_owned),
    )
}

fn fixture_manifest(record: &Record, clock: &dyn Clock) -> Res<Text<'static>> {
    let topology = field_text(record, "topology_declared")
        .and_then(ScanTopology::parse)
        .expect("self-test fixture topology");
    let nodes = g(record, "nodes")
        .items()
        .unwrap_or_default()
        .iter()
        .map(|node| {
            let field = |name| field_text(node, name).map(|text| Text::from(text.to_owned()));
            ScannedNode {
                role: if eqs(g(node, "role"), "sub") {
                    "sub"
                } else {
                    "main"
                },
                host: field("host").expect("self-test fixture host"),
                node_id: field("node_id"),
                hostname: field("hostname"),
                ssh_user: field("ssh_user"),
                work_dir: field("work_dir"),
            }
        })
        .collect::<Vec<_>>();
    let interconnect = g(record, "interconnect");
    let homogeneity = g(record, "homogeneity");
    let verified_peer = g(homogeneity, "verified")
        .is_truthy()
        .then(|| fixture_hardware(g(homogeneity, "peer"), "cuda", "driver"))
        .transpose()?;
    let bandwidth = match g(interconnect, "bandwidth_gbps") {
        Record::Float(value) => Some(*value),
        _ => None,
    };
    emit_observed_manifest(
        &ManifestScan {
            topology,
            hardware: &fixture_hardware(record, "cuda_version", "driver_version")?,
            memory: &GpuMemory {
                model: match field_text(record, "gpu_memory_model") {
                    Some("unified") => Some("unified"),
                    Some("discrete") => Some("discrete"),
                    _ => None,
                },
                ..GpuMemory::default()
            },
            interconnect: &fixture_interconnect(interconnect),
            bandwidth,
            nodes: &nodes,
            model_source: field_text(record, "model_source")
                .map(|text| Text::from(text.to_owned()))
                .as_ref(),
            nas_model_path: field_text(record, "nas_model_path")
                .map(|text| Text::from(text.to_owned()))
                .as_ref(),
            egress: None,
            verified_peer: verified_peer.as_ref(),
            host_ram_mib: match g(record, "host_ram_mib") {
                Record::Integer(digits) => digits.parse().ok(),
                _ => None,
            },
            host_cpu_count: match g(record, "host_cpu_count") {
                Record::Integer(digits) => digits.parse().ok().map(|count| crate::scan_node_probe::CpuCount {
                    count,
                    source: crate::scan_node_probe::CPU_COUNT_NPROC_SOURCE,
                }),
                _ => None,
            },
        },
        clock,
    )
}

fn gate_args(kwargs: &str) -> GateArgs<Record> {
    let record = j(kwargs);
    let or = |key: &str, default: Record| record.get(key).cloned().unwrap_or(default);
    GateArgs {
        declared: or("declared", Record::Null),
        ic_present: or("ic_present", Record::Null),
        peer_given: or("peer_given", Record::Null),
        peer_reachable: or("peer_reachable", Record::Null),
        bandwidth: or("bandwidth", Record::Null),
        bw_floor: or("bw_floor", Record::Null),
        per_port_gbps: or("per_port_gbps", Record::Null),
        per_port_floor: or("per_port_floor", Record::Null),
        branch: or("branch", Record::Null),
        branch_topo: or("branch_topo", Record::Null),
        mani_topo: or("mani_topo", Record::Null),
        mani_path: or("mani_path", Record::literal("manifest.yaml")),
        peer_ip: or("peer_ip", Record::Null),
        egress_self: or("egress_self", Record::Null),
        egress_peer: or("egress_peer", Record::Null),
        model_env_ok: or("model_env_ok", Record::Null),
        model_env_reason: or("model_env_reason", Record::Null),
        manifest_read_error: or("manifest_read_error", Record::Null),
    }
}

/// `(gate, exit code, consistent)` of one `evaluate_gate` call, `None` when the function raised.
fn run_gate(kwargs: &str) -> Option<(String, i64, bool)> {
    let verdict = evaluate_wire_gate(&gate_args(kwargs)).ok()?;
    Some((
        verdict.gate.get("branch")?.text()?.as_str()?.to_owned(),
        i64::from(verdict.exit_code),
        verdict.assertion.get("consistent")?.is_truthy(),
    ))
}

struct Tally {
    out: String,
    passed: usize,
    n: usize,
}

impl Tally {
    fn line(&mut self, ok: bool, body: &str) {
        self.out.push_str(&format!(
            "  [{}] {body}\n",
            if ok { "PASS" } else { "FAIL" }
        ));
        self.passed += usize::from(ok);
        self.n += 1;
    }
}

fn gate_rows(tally: &mut Tally, label: &str, rows: &[(&str, String, (&str, i64, bool))]) {
    for (name, kwargs, (eg, ec, econ)) in rows {
        let got = run_gate(kwargs);
        let ok = got
            .as_ref()
            .is_some_and(|(gate, code, con)| gate == eg && code == ec && con == econ);
        let (gate, code, con) = got.unwrap_or((String::from("<raised>"), -1, false));
        let tail = if ok {
            String::new()
        } else {
            format!("  ← 기대 ({eg},{ec},{})", py(*econ))
        };
        let body = if label.is_empty() {
            format!(
                "{name}: gate={gate} exit={code} consistent={}{tail}",
                py(con)
            )
        } else {
            format!("{label}:{name}: gate={gate} exit={code}{tail}")
        };
        tally.line(ok, &body);
    }
}

fn gate_kwargs(extra: &str) -> String {
    format!("{{\"bw_floor\":180.0,{extra}}}")
}

/// Runs the whole self-test; returns the stdout text and the exit status.
pub fn run(host: &dyn Host, files: &dyn Files, clock: &dyn Clock) -> (String, i32) {
    let mut t = Tally {
        out: String::new(),
        passed: 0,
        n: 0,
    };
    let multi = |extra: &str| {
        gate_kwargs(&format!(
            "\"declared\":\"multi\",\"branch_topo\":\"multi\",\"mani_topo\":\"multi\",{extra}"
        ))
    };
    let single = |extra: &str| {
        gate_kwargs(&format!(
            "\"declared\":\"single\",\"peer_given\":false,\"peer_reachable\":null,\"bandwidth\":null,\"branch_topo\":\"single\",\"mani_topo\":\"single\",{extra}"
        ))
    };
    let rows: Vec<(&str, String, (&str, i64, bool))> = vec![
        ("multi-ready(구조+성능)", multi("\"ic_present\":true,\"peer_given\":true,\"peer_reachable\":true,\"bandwidth\":208.2"), ("multi-ready", 0, true)),
        ("multi γ(성능 fail-closed)", multi("\"ic_present\":true,\"peer_given\":true,\"peer_reachable\":true,\"bandwidth\":100.0"), ("gamma", 2, true)),
        ("multi γ(peer 미도달)", multi("\"ic_present\":true,\"peer_given\":true,\"peer_reachable\":false,\"bandwidth\":208.2,\"peer_ip\":\"x\""), ("gamma", 2, true)),
        ("multi γ(no RoCE)", multi("\"ic_present\":false,\"peer_given\":true,\"peer_reachable\":true,\"bandwidth\":208.2"), ("gamma", 2, false)),
        ("multi pending-perf(미측정=fail-closed)", multi("\"ic_present\":true,\"peer_given\":true,\"peer_reachable\":true,\"bandwidth\":null"), ("multi-ready-candidate", 2, true)),
        ("multi 포트당 미달(합산은 통과)", multi("\"ic_present\":true,\"peer_given\":true,\"peer_reachable\":true,\"bandwidth\":200.0,\"per_port_gbps\":60.0,\"per_port_floor\":100.0"), ("gamma", 2, true)),
        ("multi 포트당·합산 모두 통과", multi("\"ic_present\":true,\"peer_given\":true,\"peer_reachable\":true,\"bandwidth\":208.0,\"per_port_gbps\":104.0,\"per_port_floor\":100.0"), ("multi-ready", 0, true)),
        ("single α", single("\"ic_present\":false"), ("alpha", 0, true)),
        ("single α + RoCE(경고 비blocking)", single("\"ic_present\":true"), ("alpha", 0, true)),
        ("single on multi-branch(혼재차단)", gate_kwargs("\"declared\":\"single\",\"ic_present\":true,\"peer_given\":false,\"peer_reachable\":null,\"bandwidth\":null,\"branch_topo\":\"multi\",\"mani_topo\":\"multi\""), ("alpha", 2, false)),
        ("manifest≠branch(혼재차단)", gate_kwargs("\"declared\":\"multi\",\"ic_present\":true,\"peer_given\":true,\"peer_reachable\":true,\"bandwidth\":208.2,\"branch_topo\":\"multi\",\"mani_topo\":\"single\""), ("gamma", 2, false)),
        ("★declared≠manifest 직접모순(③)", gate_kwargs("\"declared\":\"single\",\"ic_present\":false,\"peer_given\":false,\"peer_reachable\":null,\"bandwidth\":null,\"branch\":\"single-node\",\"branch_topo\":\"single\",\"mani_topo\":\"multi\""), ("alpha", 2, false)),
        ("★branch 미해소 → 3자일치 판정불가(③)", gate_kwargs("\"declared\":\"single\",\"ic_present\":false,\"peer_given\":false,\"peer_reachable\":null,\"bandwidth\":null,\"branch\":\"feature/x\",\"branch_topo\":null,\"mani_topo\":\"single\""), ("alpha", 2, false)),
    ];
    gate_rows(&mut t, "", &rows);

    for (name, emit, topo, expect) in [
        ("emit+auto → 거부(fail-closed)", true, "auto", 3),
        ("emit+single → 통과", true, "single", 0),
        ("emit+multi → 통과", true, "multi", 0),
        ("no-emit+auto → 통과(보고만)", false, "auto", 0),
    ] {
        let got = emit_gate(emit, Some(topo));
        let ok = got == expect;
        let tail = if ok {
            String::new()
        } else {
            format!("  ← 기대 {expect}")
        };
        t.line(ok, &format!("{name}: emit_gate={got}{tail}"));
    }

    let emit_cases: Vec<(&str, &str, Vec<&str>)> = vec![
        (
            "single GPU-less(전필드 None)",
            r#"{"topology_declared":"single","cpu_arch":"x86_64","cuda_version":null,"gpus_per_node":null,"nodes":[{"role":"main","host":"node-a","hostname":"node-a","ssh_user":"u","work_dir":"/w"}],"interconnect":{"type":"generic-ethernet","hca_devices":[],"gid_index":null,"socket_iface":null,"bandwidth_gbps":null,"platform_preset":null}}"#,
            vec!["main"],
        ),
        (
            "multi RoCE(채워짐)",
            r#"{"topology_declared":"multi","cpu_arch":"aarch64","cuda_version":"132","gpus_per_node":1,"gpu_model":"NVIDIA GB10","gpu_memory_model":"unified","host_ram_mib":124000,"host_cpu_count":20,"model_source":"managed","nas_model_path":"/srv/fixture-nas/models","nodes":[{"role":"main","node_id":"main","host":"node-a","hostname":"node-a","ssh_user":"u","work_dir":"/w"},{"role":"sub","node_id":"sub","host":"node-b","hostname":"node-b","ssh_user":"u","work_dir":"/w"}],"homogeneity":{"verified":true,"peer":{"gpu_model":"NVIDIA GB10","driver":"580.173.02","cuda":"13.2"}},"interconnect":{"type":"RoCE v2","hca_devices":["mlx5_0"],"gid_index":3,"mtu":9000,"socket_iface":"enp1s0f0","bandwidth_gbps":208.2,"platform_preset":"dgx-spark-gb10"}}"#,
            vec!["main", "sub"],
        ),
        (
            "multi 서브 미상(센티넬 남김)",
            r#"{"topology_declared":"multi","cpu_arch":"aarch64","cuda_version":"132","gpus_per_node":1,"gpu_model":"NVIDIA GB10","nodes":[{"role":"main","host":"node-a","hostname":"node-a","ssh_user":"u","work_dir":"/w"},{"role":"sub","host":"node-b"}],"interconnect":{"type":"RoCE v2","hca_devices":[],"gid_index":null,"socket_iface":null,"bandwidth_gbps":null,"platform_preset":null}}"#,
            vec!["main", "sub"],
        ),
    ];
    for (name, result, roles) in emit_cases {
        let blk = fixture_manifest(&j(result), clock)
            .ok()
            .and_then(Text::into_utf8)
            .unwrap_or_default();
        let no_none = !blk.contains("None");
        let nodes_ok =
            blk.contains("nodes:") && roles.iter().all(|r| blk.contains(&format!("role: {r}")));
        let attest_ok = blk.contains("terraforming:")
            && blk.contains("complete: true")
            && blk.contains("branch_verified: true");
        let preset_ok = (blk.contains("platform_preset: dgx-spark-gb10")
            || blk.contains("platform_preset: generic"))
            && !blk.contains("platform_preset: null")
            && blk.contains("platform_preset_source:");
        let keys_ok = [
            "model_source:",
            "nas_model_path:",
            "ssh_user:",
            "work_dir:",
            "self_role: main",
        ]
        .iter()
        .all(|k| blk.contains(k));
        let has_sentinel = blk
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .any(|l| l.contains("__REQUIRED__"));
        let sentinel_ok = if name.starts_with("multi RoCE") {
            !has_sentinel
                && blk.contains("hw_verified: true")
                && blk.contains("host_cpu_count: 20")
                && blk.contains("host_cpu_count_source: \"probe:nproc\"")
                && blk.contains("vram_margin_mib: null")
                && blk.contains("vram_margin_source: \"not-applicable(gpu_memory_model=unified")
        } else if name.starts_with("multi 서브 미상") {
            has_sentinel && blk.contains("hw_verified: false")
        } else {
            has_sentinel
        };
        let ok = no_none
            && nodes_ok
            && blk.contains("topology:")
            && attest_ok
            && preset_ok
            && keys_ok
            && sentinel_ok;
        t.line(
            ok,
            &format!(
                "emit:{name}: no-None={} nodes={} attest={} preset={} keys={} sentinel={}",
                py(no_none),
                py(nodes_ok),
                py(attest_ok),
                py(preset_ok),
                py(keys_ok),
                py(sentinel_ok)
            ),
        );
    }

    let hl = r#"{"cpu_arch":"aarch64","gpu_model":"NVIDIA GB10","gpus_per_node":1,"cuda":"13.2","driver":"565.57.01"}"#;
    let with = |key: &str, value: &str| {
        let mut base = j(hl);
        base.set(key, j(value));
        base
    };
    let homo_cases = [
        ("동질 pass", j(hl), true, None),
        (
            "arch 불일치 → block",
            with("cpu_arch", "\"x86_64\""),
            false,
            None,
        ),
        (
            "gpu_model 불일치 → block",
            with("gpu_model", "\"NVIDIA RTX 5090\""),
            false,
            None,
        ),
        (
            "gpus_per_node 불일치 → block",
            with("gpus_per_node", "2"),
            false,
            None,
        ),
        (
            "cuda minor drift → warn-pass",
            with("cuda", "\"13.1\""),
            true,
            Some("cuda minor/patch drift(허용·경고): main=13.2 sub=13.1"),
        ),
        (
            "cuda major 불일치 → block",
            with("cuda", "\"12.9\""),
            false,
            None,
        ),
        (
            "driver minor drift → warn-pass",
            with("driver", "\"565.90.07\""),
            true,
            Some("driver minor/patch drift(허용·경고): main=565.57.01 sub=565.90.07"),
        ),
        (
            "gpu_model 미상(None) → block(WARN-4)",
            with("gpu_model", "null"),
            false,
            None,
        ),
        ("peer 수집실패 → block", j("{}"), false, None),
    ];
    let local = fixture_hardware(&j(hl), "cuda", "driver").expect("self-test fixture hardware");
    for (name, peer, want, warning) in homo_cases {
        let peer = peer
            .is_truthy()
            .then(|| fixture_hardware(&peer, "cuda", "driver").expect("self-test peer hardware"));
        let verdict = compare_hardware(&local, peer.as_ref(), false).expect("self-test verdict");
        let blocks = verdict.blocks.len();
        let warns = verdict.warnings.len();
        let verified = blocks == 0;
        let ok = verified == want && verdict.warnings.iter().map(String::as_str).eq(warning);
        t.line(
            ok,
            &format!(
                "homo:{name}: verified={} blocks={blocks} warns={warns}",
                py(verified)
            ),
        );
    }

    let s = Record::literal;
    let cme = [
        (
            "managed+NAS도달 → ok",
            "managed",
            "online",
            Some(true),
            None,
            true,
        ),
        (
            "managed+NAS미도달 → block",
            "managed",
            "online",
            Some(false),
            None,
            false,
        ),
        (
            "managed+NAS미측정(None) → ok(정보부족≠실패)",
            "managed",
            "online",
            None,
            None,
            true,
        ),
        (
            "ephemeral+egress-restricted+토큰부재 → block",
            "ephemeral",
            "restricted",
            None,
            Some(false),
            false,
        ),
        (
            "ephemeral+egress-restricted+토큰존재 → ok",
            "ephemeral",
            "restricted",
            None,
            Some(true),
            true,
        ),
        (
            "ephemeral+egress-online+토큰부재 → ok(온라인이라 무관)",
            "ephemeral",
            "online",
            None,
            Some(false),
            true,
        ),
        (
            "custom+egress-restricted+토큰부재 → block",
            "custom",
            "restricted",
            None,
            Some(false),
            false,
        ),
    ];
    for (name, source, egress, nas, token, want) in cme {
        let got = model_env_blocker(source, egress, nas, token).is_none();
        let ok = got == want;
        let tail = if ok {
            String::new()
        } else {
            format!("  ← 기대 {}", py(want))
        };
        t.line(ok, &format!("model_env:{name}: ok={}{tail}", py(got)));
    }

    let ge: Vec<(&str, String, (&str, i64, bool))> = vec![
        ("egress-restricted+model-ok → pass(egress 는 attestation 뿐)", single("\"ic_present\":false,\"egress_self\":\"online\",\"egress_peer\":\"restricted\",\"model_env_ok\":true"), ("alpha", 0, true)),
        ("model-env-missing → block(fail-closed)", single("\"ic_present\":false,\"model_env_ok\":false,\"model_env_reason\":\"ephemeral: HF_TOKEN 부재 ∧ egress-restricted\""), ("alpha", 2, true)),
        ("multi+model-env-missing → gamma block", multi("\"ic_present\":true,\"peer_given\":true,\"peer_reachable\":true,\"bandwidth\":208.2,\"model_env_ok\":false,\"model_env_reason\":\"managed: NAS 미도달\""), ("gamma", 2, true)),
    ];
    gate_rows(&mut t, "gate-egress", &ge);

    // cross_validate source merge, over a private temporary directory
    let dir = std::env::temp_dir().join(format!("scan-node-selftest-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create cross_validate fixture directory");
    let at = |name: &str| dir.join(name).to_string_lossy().into_owned();
    let (comp, envf, none) = (
        at("docker-compose.yaml"),
        at(".env.interconnect"),
        at("없음"),
    );
    let ic = j(
        r#"{"hca_devices":["roceP2p1s0f1","rocep1s0f1"],"gid_index":3,"socket_iface":"enp1s0f1np1"}"#,
    );
    let write = |path: &str, body: &str| {
        std::fs::write(path, body).expect("write cross_validate fixture");
    };
    let interconnect = fixture_interconnect(&ic);
    let cv = |compose: &str, env: &str| match validate_nccl(
        &interconnect,
        Path::new(compose),
        Some(Path::new(env)),
        files,
    ) {
        Ok(NcclValidation::Compared(report)) => Record::from(report),
        Ok(NcclValidation::Missing(reason)) => Record::record(vec![
            ("checked", Record::Bool(false)),
            ("reason", Record::String(reason)),
        ]),
        Err(_) => Record::Null,
    };
    write(&comp, "services:\n  vllm:\n    environment:\n      NCCL_IB_HCA: \"=rocep1s0f1,roceP2p1s0f1\"\n      NCCL_SOCKET_IFNAME: enp1s0f1np1\n");
    write(&envf, "# rendered\nNCCL_IB_GID_INDEX=3\nNCCL_IB_HCA==rocep1s0f1,roceP2p1s0f1\nNCCL_SOCKET_IFNAME=enp1s0f1np1\n");
    let r = cv(&comp, &none);
    let c1 = g(&r, "checked").is_truthy()
        && g(&r, "all_match").is_truthy()
        && eqs(g(g(&r, "sources"), "NCCL_IB_HCA"), "compose");
    write(
        &comp,
        "services:\n  vllm:\n    env_file:\n      - envs/.env.interconnect\n",
    );
    let r = cv(&comp, &envf);
    let c2 = g(&r, "checked").is_truthy()
        && g(&r, "all_match").is_truthy()
        && len_of(g(&r, "checks")) == 3
        && eqs(g(g(&r, "sources"), "NCCL_IB_GID_INDEX"), "env.interconnect");
    let r = cv(&comp, &none);
    let c3 = !g(&r, "checked").is_truthy() && text_has(g(&r, "reason"), "NCCL env 부재");
    write(&envf, "NCCL_SOCKET_IFNAME=wrong0\n");
    let r = cv(&comp, &envf);
    let c4 = g(&r, "checked").is_truthy() && !g(&r, "all_match").is_truthy();
    let _ = std::fs::remove_dir_all(&dir);
    for (name, ok) in [
        ("compose-inline-only → checked+all_match", c1),
        (
            "env.interconnect-only → checked+all_match(침묵 no-op 아님)",
            c2,
        ),
        ("양쪽 부재 → checked:false + 명시 reason", c3),
        ("env 값 불일치 → all_match False", c4),
    ] {
        t.line(ok, &format!("cross-validate:{name}"));
    }

    let loop_name = scan_loopback_address(host, "localhost").ok().flatten();
    for (name, ok) in [
        (
            "iface 미지정 → None",
            matches!(scan_iface_ipv4(host, None), Ok(None)),
        ),
        (
            "없는 iface → None(예외 ✗)",
            matches!(
                scan_iface_ipv4(host, Some(b"nonexistent-iface-xyz0".to_vec())),
                Ok(None)
            ),
        ),
        (
            "localhost → 루프백 탐지",
            loop_name.is_some_and(|name| name.starts_with("127.")),
        ),
        (
            "빈 이름 → None",
            matches!(scan_loopback_address(host, ""), Ok(None)),
        ),
        (
            "해소 불가 이름 → None(예외 ✗)",
            matches!(
                scan_loopback_address(host, "no-such-host.invalid"),
                Ok(None)
            ),
        ),
    ] {
        t.line(ok, name);
    }

    let fx_result = r#"{"declared_topology":"single","model_source":"managed","nas_model_path":"/srv/test-models","homogeneity":{"verified":true,"verified_rule":"single:peer-observed(gpus>=1)"},"nodes":[{"role":"main","host":"203.0.113.10"},{"role":"sub","host":"203.0.113.11","hw_verified":true}]}"#;
    let fx_peer = r#"{"cpu_arch":"aarch64","gpu_model":"NVIDIA TEST","gpus_per_node":1,"cuda":"13.2","driver":"580.0.1"}"#;
    let fx_main = r#"{"quant_model_path":"/srv/quant","tiktoken_host_path":"/srv/tok","origin_url":"https://example.invalid/r","interconnect":{"type":"RoCE v2","mtu":9000}}"#;
    let patched = |base: &str, key: &str, value: Record| {
        let mut record = j(base);
        record.set(key, value);
        record
    };
    // evs-rust-261122:h1 — the sub issues (`issued_by: sub`); the Flag is readiness only after the main's confirmation, which these cases set
    // by hand on the dictionary (the writer under test elsewhere is `sub_assembly::apply_confirmation`).
    let confirmed_by_hand = |mut record: Record| {
        if let Some(mut terra) = record.get("terraforming").cloned() {
            terra.set("confirmed_by", s("main"));
            terra.set("confirmed_at", s("2026-11-22T13:40:00Z"));
            record.set("terraforming", terra);
        }
        record
    };
    let flag_of = |sub: Res<Record>| sub.ok().map(confirmed_by_hand).and_then(|m| sm_flag(&m));
    let assemble =
        |issuer: &str, result: &Record, peer: &Record, scanned: Record, egress: Record| {
            let json = |record: &Record| record.project_checked().expect("self-test manifest JSON");
            assemble_sub_values(
                issuer,
                &json(result),
                &json(peer),
                &json(&j(fx_main)),
                json(&scanned),
                &json(&egress),
                clock,
            )
            .map(Record::from)
        };
    let build = |result: &Record, peer: &Record, scanned: Record, egress: Record| {
        assemble("sub", result, peer, scanned, egress)
    };
    let sm_unconfirmed =
        build(&j(fx_result), &j(fx_peer), s("2026090516"), s("online")).unwrap_or(Record::Null);
    let sm = confirmed_by_hand(sm_unconfirmed.clone());
    let main_issued = assemble(
        "main",
        &j(fx_result),
        &j(fx_peer),
        s("2026090516"),
        s("online"),
    )
    .map(confirmed_by_hand)
    .unwrap_or(Record::Null);
    let flag = sm_flag(&sm) == Some(true);
    let roles: Vec<String> = match g(&sm, "nodes") {
        Record::Array(items) => items.iter().map(|n| shown(g(n, "role"))).collect(),
        _ => Vec::new(),
    };
    let net = g(&sm, "network");
    let sc: Vec<(&str, bool)> = vec![
        (
            "sub-manifest: Flag 계약 통과(issued_by=sub + 메인 확인)",
            flag && eqs(g(g(&sm, "terraforming"), "issued_by"), "sub"),
        ),
        (
            "sub-manifest: 메인 확인 전에는 readiness 아님",
            sm_flag(&sm_unconfirmed) == Some(false),
        ),
        (
            "sub-manifest 음성대조: 메인 발급(issued_by=main)은 확인돼도 무효",
            sm_flag(&main_issued) == Some(false),
        ),
        (
            "sub-manifest: self_role=sub · topology=single",
            eqs(g(&sm, "self_role"), "sub") && eqs(g(&sm, "topology"), "single"),
        ),
        (
            "sub-manifest: cuda 13.2→'132' · gpus int · driver 실측",
            eqs(g(&sm, "cuda_version"), "132")
                && eqi(g(&sm, "gpus_per_node"), 1)
                && eqs(g(&sm, "driver_version"), "580.0.1"),
        ),
        (
            "sub-manifest: 경로는 공유 NAS(메인 manifest) · egress 는 서브 실측 출처",
            eqs(g(&sm, "quant_model_path"), "/srv/quant")
                && len_of(net) == 2
                && eqs(g(net, "egress"), "online")
                && eqs(g(net, "egress_source"), "measured:peer-probe"),
        ),
        (
            "sub-manifest: 로스터 = 메인과 동일(main+sub)",
            roles == ["main", "sub"],
        ),
        (
            "sub-manifest 음성대조: model_source 없음 → Flag 무효",
            flag_of(build(
                &patched(fx_result, "model_source", Record::Null),
                &j(fx_peer),
                Record::Null,
                Record::Null,
            )) == Some(false),
        ),
        (
            "sub-manifest 음성대조: 서브 GPU 미관측 → Flag 무효(gpus 결손)",
            flag_of(build(
                &j(fx_result),
                &patched(fx_peer, "gpus_per_node", Record::Null),
                Record::Null,
                Record::Null,
            )) == Some(false),
        ),
    ];
    for (name, ok) in sc {
        t.line(ok, name);
    }

    let gm = |line: &str| {
        parse_gpu_memory(line)
            .map(|memory| Record::record(memory.report_fields().into()))
            .unwrap_or(Record::Null)
    };
    let triple = |value: &Record, model: Option<&str>, vram: Option<i64>, compute: Option<&str>| {
        value.get("gpu_memory_model") == Some(&model.map_or(Record::Null, Record::literal))
            && value.get("gpu_vram_mib")
                == Some(&vram.map_or(Record::Null, |n| Record::Integer(n.to_string())))
            && value.get("compute_capability")
                == Some(&compute.map_or(Record::Null, Record::literal))
    };
    for (name, ok) in [
        (
            "GB10 '[N/A], 12.1' → unified · vram None · cc 12.1",
            triple(&gm("[N/A], 12.1"), Some("unified"), None, Some("12.1")),
        ),
        (
            "discrete '32607, 12.0' → discrete · 32607 MiB · cc 12.0",
            triple(
                &gm("32607, 12.0"),
                Some("discrete"),
                Some(32607),
                Some("12.0"),
            ),
        ),
        (
            "nvidia-smi 부재(빈 줄) → 전부 None(추측 ✗)",
            triple(&gm(""), None, None, None),
        ),
        (
            "판독 불가 값 → None(unified 로 접지 않는다)",
            gm("garbage, x").get("gpu_memory_model") == Some(&Record::Null),
        ),
    ] {
        t.line(ok, name);
    }

    let all = t.passed == t.n;
    t.out.push_str(&format!(
        "self-test: {}/{} {}\n",
        t.passed,
        t.n,
        if all { "PASS" } else { "FAIL" }
    ));
    (t.out, if all { 0 } else { 1 })
}

fn sm_flag(sm: &Record) -> Option<bool> {
    let manifest = sm.project_checked().ok()?;
    evaluate_manifest_value(&manifest, &Value::from("single"))
        .ok()
        .map(|e| e.flag())
}
