//! L2 of `bb_host install` — netconsole cross streaming + rsyslog UDP reception (formerly `install_netconsole.sh`).
//!
//! The observability gap of the 2026-07-30 hard-downs: the kernel's last messages were kept nowhere. This layer is a
//! post-incident black box, not a defence. Installed: netconsole loaded at boot and bound to the peer, rsyslog imudp
//! 514 with one file per sender, `kernel.printk = 7 4 1 7`, and a ufw allow for the peer when ufw is active. The hosts
//! come from the multi manifest (`nodes[]` main/sub `host:`), the interface from `ip route get <peer>`.
use super::host::Host;
use std::path::Path;

/// The `host:` of the first `- role: <role>` entry (the awk of the original: the entry runs to the next `- role:`).
pub fn manifest_host(manifest: &str, role: &str) -> Option<String> {
    let mut inside = false;
    for line in manifest.lines() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix('-') {
            let rest = rest.trim_start();
            if let Some(v) = rest.strip_prefix("role:") {
                let v = v.trim_start();
                let name = v
                    .split(|c: char| c.is_whitespace() || c == '#')
                    .next()
                    .unwrap_or("");
                inside = name == role;
                continue;
            }
        }
        if inside {
            if let Some(v) = t.strip_prefix("host:") {
                let v = v.split('#').next().unwrap_or("");
                let v: String = v
                    .chars()
                    .filter(|c| !matches!(c, ' ' | '"' | '\r' | '\t'))
                    .collect();
                return Some(v);
            }
        }
    }
    None
}

/// `ip route get <peer>` → the word after `dev` (or after `src`).
pub fn route_field(out: &str, key: &str) -> Option<String> {
    let w: Vec<&str> = out.split_whitespace().collect();
    w.iter()
        .position(|x| *x == key)
        .and_then(|i| w.get(i + 1))
        .map(|s| s.to_string())
}

const RSYSLOG: &str = "\
# netconsole 원격 커널 로그 수신 (bb_host install L2 — 하드다운 관측성 계층)
module(load=\"imudp\")
input(type=\"imudp\" port=\"514\")
template(name=\"RemoteKmsg\" type=\"string\" string=\"/var/log/remote-kmsg-%fromhost-ip%.log\")
if ($fromhost-ip != \"127.0.0.1\") then {
    action(type=\"omfile\" dynaFile=\"RemoteKmsg\")
    stop
}
";

/// Installs (or, without `apply`, describes) the netconsole layer. `false` = a precondition or step failed (reported).
pub fn install(host: &Host, apply: bool, manifest: &Path) -> bool {
    let say = |m: &str| println!("[netconsole] {m}");
    let Ok(text) = std::fs::read_to_string(manifest) else {
        eprintln!("FAIL: manifest 부재: {}", manifest.display());
        return false;
    };
    let (Some(main_ip), Some(sub_ip)) = (manifest_host(&text, "main"), manifest_host(&text, "sub"))
    else {
        eprintln!("FAIL: manifest nodes[] 에 main/sub host 해소 불가");
        return false;
    };
    if main_ip.is_empty() || sub_ip.is_empty() {
        eprintln!("FAIL: manifest nodes[] 에 main/sub host 해소 불가");
        return false;
    }
    let addrs = host
        .run(&["ip", "-4", "-o", "addr", "show", "scope", "global"])
        .stdout;
    let local: Vec<String> = addrs
        .lines()
        .filter_map(|l| {
            l.split_whitespace()
                .nth(3)
                .map(|a| a.split('/').next().unwrap_or("").to_string())
        })
        .collect();
    let joined = local.join("\n");
    let (self_ip, peer_ip) = if joined.contains(&main_ip) {
        (main_ip.clone(), sub_ip.clone())
    } else if joined.contains(&sub_ip) {
        (sub_ip.clone(), main_ip.clone())
    } else {
        eprintln!("FAIL: 이 머신의 주소({joined})가 manifest main/sub 어느 쪽과도 불일치");
        return false;
    };
    let route = host.run(&["ip", "route", "get", &peer_ip]);
    let Some(iface) = route
        .ok()
        .then(|| route_field(&route.stdout, "dev"))
        .flatten()
    else {
        eprintln!("FAIL: {peer_ip} 행 인터페이스 해소 불가");
        return false;
    };
    say(&format!(
        "role: self={self_ip} peer={peer_ip} iface={iface} (manifest={})",
        manifest.display()
    ));
    let options = format!("options netconsole netconsole=@{self_ip}/{iface},514@{peer_ip}/\n");
    if !apply {
        println!("[dry-run] 아래를 설치한다(적용은 --apply + sudo):");
        println!("  /etc/rsyslog.d/49-netconsole-remote.conf  (imudp 514 → /var/log/remote-kmsg-<peer>.log)");
        println!("  /etc/modules-load.d/netconsole.conf       (부팅 자동 로드)");
        println!(
            "  /etc/modprobe.d/netconsole.conf           ({})",
            options.trim_end()
        );
        println!("  /etc/sysctl.d/90-netconsole-printk.conf   (kernel.printk = 7 4 1 7)");
        println!("  ufw 활성 시: allow {peer_ip} udp/514");
        println!("  + rsyslog 재시작, netconsole 재로드, /proc/modules 검증");
        return true;
    }
    // Target port before the IP: `@IP/514` parses 514 as the MAC and the module fails to load (2026-07-30).
    let writes = [
        (
            "/etc/rsyslog.d/49-netconsole-remote.conf",
            RSYSLOG.to_string(),
        ),
        (
            "/etc/modules-load.d/netconsole.conf",
            "netconsole\n".to_string(),
        ),
        ("/etc/modprobe.d/netconsole.conf", options),
        (
            "/etc/sysctl.d/90-netconsole-printk.conf",
            "kernel.printk = 7 4 1 7\n".to_string(),
        ),
    ];
    for (abs, body) in &writes {
        if let Err(e) = host.write(abs, body, 0o644) {
            eprintln!("FAIL: {abs}: {e}");
            return false;
        }
    }
    let printk = host
        .p("/etc/sysctl.d/90-netconsole-printk.conf")
        .display()
        .to_string();
    if !host.run(&["sysctl", "--system"]).ok() {
        host.run(&["sysctl", "-p", &printk]);
    }
    if host.which("ufw").is_some()
        && host
            .run(&["ufw", "status"])
            .stdout
            .contains("Status: active")
    {
        host.run(&[
            "ufw",
            "allow",
            "from",
            &peer_ip,
            "to",
            "any",
            "port",
            "514",
            "proto",
            "udp",
            "comment",
            "netconsole peer",
        ]);
        say(&format!("ufw allow {peer_ip} udp/514"));
    }
    host.run(&["systemctl", "restart", "rsyslog"]);
    host.run(&["modprobe", "-r", "netconsole"]);
    host.run(&["modprobe", "netconsole"]);
    if !host
        .read("/proc/modules")
        .is_some_and(|m| m.lines().any(|l| l.starts_with("netconsole ")))
    {
        eprintln!("FAIL: netconsole not loaded");
        return false;
    }
    say(&format!(
        "OK: {self_ip} -> {peer_ip}:514 (수신 로그: /var/log/remote-kmsg-{peer_ip}.log)"
    ));
    say("자체시험: echo \"netconsole-selftest\" | sudo tee /dev/kmsg → 상대 노드 파일에 도착해야 함");
    true
}

#[cfg(test)]
mod tests {
    #[test]
    fn manifest_hosts_by_role() {
        // Documentation addresses (RFC 5737 TEST-NET-1), not an operator network.
        let m = "nodes:\n  - role: main\n    host: 192.0.2.1  # m\n  - role: sub # x\n    name: s\n    host: \"192.0.2.2\"\n";
        assert_eq!(
            super::manifest_host(m, "main").as_deref(),
            Some("192.0.2.1")
        );
        assert_eq!(super::manifest_host(m, "sub").as_deref(), Some("192.0.2.2"));
        assert_eq!(super::manifest_host(m, "other"), None);
        assert_eq!(
            super::route_field("192.0.2.2 dev enp1 src 192.0.2.1 uid 0", "dev").as_deref(),
            Some("enp1")
        );
    }
}
