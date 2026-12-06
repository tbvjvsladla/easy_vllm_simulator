//! `rust_package_check METADATA_JSON CRATE_DIR` — the post-build check of `build_rust_packages.sh` (formerly a Python
//! heredoc): the crate's root package in `cargo metadata` output must be unique; every normal binary target (no
//! `required-features`) must exist under `target/release` as an executable ELF; every library target must have its
//! `.rlib`. Prints `{"package": ..., "normal_bins": [...], "normal_bin_count": N, "libraries": [...]}`; a failure is one
//! message on standard error and status 1.

use agent_runtime_support::serde_json::{json, Value};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use terraforming_runtime::agent_control::pyhelp::{dumps_ascii, load_wire, truthy};

fn fail(m: &str) -> ! {
    eprintln!("{m}");
    std::process::exit(1)
}

fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        fail("usage: rust_package_check METADATA_JSON CRATE_DIR");
    }
    let text =
        std::fs::read_to_string(&args[0]).unwrap_or_else(|e| fail(&format!("{}: {e}", args[0])));
    let data = load_wire(&text).unwrap_or_else(|e| fail(&format!("metadata: {e}")));
    let krate: PathBuf =
        std::fs::canonicalize(&args[1]).unwrap_or_else(|e| fail(&format!("{}: {e}", args[1])));
    let want = krate.join("Cargo.toml");
    let packages: Vec<&Value> = array(&data["packages"])
        .iter()
        .filter(|p| {
            p["manifest_path"]
                .as_str()
                .filter(|path| !path.is_empty())
                .is_some_and(|m| std::fs::canonicalize(m).is_ok_and(|c| c == want))
        })
        .collect();
    if packages.len() != 1 {
        fail("metadata root package is ambiguous");
    }
    let package = packages[0];
    let targets = array(&package["targets"]);
    let has_kind =
        |target: &Value, kind: &str| array(&target["kind"]).iter().any(|item| item == kind);
    let mut bins: Vec<String> = targets
        .iter()
        .filter(|t| has_kind(t, "bin") && !truthy(&t["required-features"]))
        .filter_map(|t| {
            t["name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
        })
        .collect();
    bins.sort();
    for name in &bins {
        let b = krate.join("target/release").join(name);
        let exec = b.is_file()
            && b.metadata()
                .is_ok_and(|m| m.permissions().mode() & 0o111 != 0);
        if !exec {
            fail(&format!(
                "normal binary missing/non-executable: {}",
                b.display()
            ));
        }
        let mut magic = [0u8; 4];
        let ok = std::fs::File::open(&b)
            .and_then(|mut f| f.read_exact(&mut magic))
            .is_ok()
            && &magic == b"\x7fELF";
        if !ok {
            fail(&format!("normal binary is not ELF: {}", b.display()));
        }
    }
    let libraries: Vec<String> = targets
        .iter()
        .filter(|t| has_kind(t, "lib"))
        .filter_map(|t| {
            t["name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
        })
        .collect();
    for name in &libraries {
        if !Path::new(&krate.join("target/release").join(format!("lib{name}.rlib"))).is_file() {
            fail(&format!("library missing: {name}"));
        }
    }
    let record = json!({
        "package": package["name"],
        "normal_bins": bins,
        "normal_bin_count": bins.len(),
        "libraries": libraries,
    });
    println!("{}", dumps_ascii(&record));
}
