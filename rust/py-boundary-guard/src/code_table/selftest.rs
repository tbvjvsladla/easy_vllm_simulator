//! `--self-test`: the judgement against the planted tree of `checks/data/code_table/` (compiled in). The base tree
//! must pass with no finding; each case must give exactly its expected findings (tag and count).
//! The baseline cases hand the judgement a committed table or allowlist directly,
//! so no case reads git.

use std::collections::{BTreeMap, BTreeSet};

use super::sites::Surface;
use super::{judge, Inputs, SourceFile, CONSUMERS_MD, CONSUMERS_TSV, TYPES_MD};

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../../checks/data/code_table/", $name))
    };
}

const TABLE: &str = fixture!("codes.tsv");
const ALLOWLIST: &str = fixture!("allowlist.tsv");
const EXEC_MAP: &str = fixture!("exec_map.tsv");
const FAMILIES: &str = fixture!("reason_families.tsv");
const CONSUMERS: &str = fixture!("consumers.tsv");
const TYPES: &str = fixture!("types.md");
const TYPES_NO_MARKER: &str = fixture!("types_no_marker.md");
const CONSUMERS_DOC: &str = fixture!("consumers.md");
const CARGO: &str = fixture!("Cargo.toml");

const SOURCES: [(&str, Surface, &str); 8] = [
    ("fx/scripts/tool.sh", Surface::Shell, fixture!("tool.sh")),
    ("fx/src/main.rs", Surface::Rust, fixture!("main.rs")),
    ("fx/src/lib.rs", Surface::Rust, fixture!("lib.rs")),
    ("fx/web/cli.ts", Surface::TypeScript, fixture!("cli.ts")),
    ("fx/data.json", Surface::Json, fixture!("data.json")),
    ("fx/x.schema.json", Surface::Json, fixture!("x.schema.json")),
    ("fx/frozen/rec.json", Surface::Json, fixture!("frozen.json")),
    ("fx/src/other_lib.rs", Surface::Rust, "pub fn none() {}\n"),
];
const TOOL_GREW: &str = fixture!("tool_grew.sh");
const DATA_UNKNOWN: &str = fixture!("data_unknown.json");
const UNMAPPED: &str = fixture!("unmapped.rs");
const MAIN: &str = fixture!("main.rs");
const NO_CONSUMERS: &str = "bin\tconsumer\treads\n";
const GREP_PIPELINE: &str = "grep -F status f | grep -F pass\n";
const GREP_PRINTED: &str = "grep -F status f && printf '%s' 'usage: grep -F pass'\n";
const GREP_SSH: &str = "ssh h \"grep -F status f | grep -F pass\"\n";
const GREP_QUOTED_OR_ESCAPED: &str = r#"grep -q 'x|pass' f
grep -q "x;pass" f
grep -q x\&pass f
"#;
const GREP_THEN_ASSIGNMENT: &str = r#"grep -Fqx "$d" f || pass=1
ssh h "grep -Fqx \"\$d\" f || true"; pass=2
grep -F 'x | grep -F status' f | grep -F PASS && pass=3
"#;
const NEW_CLASH: &str = "exec\texit\ttool.sh\t8\tnew clash\tclash-pending\tc99-fixture\t-\t";

/// One planted tree: every input of `judge` as owned text.
#[derive(Clone)]
struct Tree {
    sources: Vec<(String, Surface, String)>,
    table: String,
    base_table: Option<String>,
    allowlist: String,
    base_allowlist: Option<String>,
    exec_map: String,
    families: String,
    consumers: String,
    types: String,
}

fn base() -> Tree {
    Tree {
        sources: SOURCES
            .iter()
            .map(|(p, s, t)| (p.to_string(), *s, t.to_string()))
            .collect(),
        table: TABLE.to_string(),
        base_table: None,
        allowlist: ALLOWLIST.to_string(),
        base_allowlist: None,
        exec_map: EXEC_MAP.to_string(),
        families: FAMILIES.to_string(),
        consumers: CONSUMERS.to_string(),
        types: TYPES.to_string(),
    }
}

/// The lines of `text` with the line holding all of `needles` dropped (exactly one such line).
fn drop_line(text: &str, needles: &[&str]) -> String {
    edit_line(text, needles, |_| None)
}

fn edit_line(text: &str, needles: &[&str], edit: impl Fn(&str) -> Option<String>) -> String {
    let hits = text
        .lines()
        .filter(|l| needles.iter().all(|n| l.contains(n)))
        .count();
    assert_eq!(
        hits, 1,
        "self-test fixture: {needles:?} must match one line"
    );
    let mut out = String::new();
    for line in text.lines() {
        let kept = if needles.iter().all(|n| line.contains(n)) {
            edit(line)
        } else {
            Some(line.to_string())
        };
        if let Some(line) = kept {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}

/// Replace cell `index` (0-based) of the one row holding all of `needles`.
fn set_cell(text: &str, needles: &[&str], index: usize, value: &str) -> String {
    edit_line(text, needles, |line| {
        let mut cells: Vec<&str> = line.split('\t').collect();
        cells[index] = value;
        Some(cells.join("\t"))
    })
}

fn with_source(mut tree: Tree, path: &str, surface: Surface, text: &str) -> Tree {
    tree.sources.retain(|(p, _, _)| p != path);
    tree.sources
        .push((path.to_string(), surface, text.to_string()));
    tree
}

type Case = (&'static str, Tree, &'static str, usize);

fn cases() -> Vec<Case> {
    let b = base();
    let status_col = 5;
    let owner_col = 6;
    let evidence_col = 7;
    let ref_col = 8;
    let mut out: Vec<Case> = Vec::new();
    let mut t = b.clone();
    for needles in [
        ["tool.sh\t3"],
        ["fx_bin\t4"],
        ["fx_bin\t6"],
        ["fx_bin\t7"],
        ["cli.ts\t3"],
    ] {
        t.table = drop_line(&t.table, &needles);
    }
    t.consumers = NO_CONSUMERS.to_string();
    out.push((
        "an exit code not in the table (shell, EXIT_*, ExitCode::from, process::exit, TypeScript)",
        t,
        "EXIT-NOT-IN-TABLE",
        5,
    ));
    let mut t = b.clone();
    let value_rows: [&[&str]; 4] = [
        &["fx\tstatus\tstatus\tok"],
        &["fx\tstatus\tstatus\tPASS"],
        &["schema:fx/x.schema.json", "\ta\t"],
        &["schema:fx/x.schema.json", "\tb\t"],
    ];
    for needles in value_rows {
        t.table = drop_line(&t.table, needles);
    }
    out.push((
        "a value not in the table (JSON, shell JSON, Rust pair, TypeScript key, schema enum)",
        t,
        "VALUE-NOT-IN-TABLE",
        6,
    ));
    out.push((
        "an unknown value in a JSON record",
        with_source(b.clone(), "fx/data.json", Surface::Json, DATA_UNKNOWN),
        "VALUE-NOT-IN-TABLE",
        1,
    ));
    let mut t = b.clone();
    t.allowlist = set_cell(
        &t.allowlist,
        &["fx/scripts/tool.sh", "exit-dynamic"],
        2,
        "2",
    );
    t.allowlist
        .push_str("fx/gone.sh\texit-dynamic\t1\ta file that is gone · evs-rust-261122:h30\n");
    out.push((
        "stale allowlist rows (count above the tree, a deleted file)",
        t,
        "ALLOW-STALE",
        2,
    ));
    out.push((
        "an unmapped literal exit",
        with_source(b.clone(), "fx/src/extra.rs", Surface::Rust, UNMAPPED),
        "EXIT-UNMAPPED",
        1,
    ));
    let mut t = with_source(b.clone(), "fx/scripts/tool.sh", Surface::Shell, TOOL_GREW);
    t.base_allowlist = Some(ALLOWLIST.to_string());
    t.allowlist = set_cell(
        &t.allowlist,
        &["fx/scripts/tool.sh", "exit-dynamic"],
        2,
        "2",
    );
    t.allowlist = set_cell(
        &t.allowlist,
        &["fx/scripts/tool.sh", "exit-dynamic"],
        3,
        "one more child code",
    );
    out.push((
        "a grown count without an approval ref",
        t,
        "ALLOW-GREW-WITHOUT-REF",
        1,
    ));
    let mut t = with_source(b.clone(), "fx/src/bin/other.rs", Surface::Rust, MAIN);
    t.base_allowlist = Some(ALLOWLIST.to_string());
    t.allowlist
        .push_str("fx/src/bin/other.rs\texit-dynamic\t1\tnew bin\n");
    out.push((
        "dynamic exits in a new file without an approval ref",
        t,
        "ALLOW-GREW-WITHOUT-REF",
        1,
    ));
    let mut t = b.clone();
    t.table = set_cell(&t.table, &["tool.sh\t3"], status_col, "pending");
    out.push(("a status outside the three", t, "TABLE-FORMAT", 1));
    let mut t = b.clone();
    let dup = t
        .table
        .lines()
        .find(|l| l.contains("tool.sh\t3"))
        .unwrap_or_default()
        .to_string();
    t.table.push_str(&format!("{dup}\n"));
    out.push(("a duplicate key", t, "TABLE-FORMAT", 1));
    let mut t = b.clone();
    t.table = set_cell(&t.table, &["tool.sh\t5"], owner_col, "-");
    out.push((
        "a clash-pending row with no owner cell",
        t,
        "TABLE-FORMAT",
        1,
    ));
    let mut t = b.clone();
    t.table = set_cell(&t.table, &["sub_tool\t9"], evidence_col, "-");
    out.push((
        "an x1 row with no x1 contract location",
        t,
        "TABLE-FORMAT",
        1,
    ));
    let mut t = b.clone();
    t.table = set_cell(&t.table, &["tool.sh\t5"], ref_col, "h30");
    out.push(("an approval ref of the wrong shape", t, "TABLE-FORMAT", 1));
    let mut t = b.clone();
    t.table = set_cell(&t.table, &["fx\tstatus\tstatus\tok"], status_col, "retired");
    out.push(("a retired spelling left in values", t, "VALUE-RETIRED", 3));
    let mut t = b.clone();
    t.table = set_cell(
        &t.table,
        &["fx\tstatus\tstatus\tpass"],
        status_col,
        "retired",
    );
    out.push((
        "a retired spelling left in a shell case pattern",
        t,
        "RETIRED-IN-PATTERN",
        1,
    ));
    let tool = SOURCES[0].2.replace("  pass)", "  PASS)");
    let mut t = with_source(b.clone(), "fx/scripts/tool.sh", Surface::Shell, &tool);
    t.table = set_cell(
        &t.table,
        &["fx\tstatus\tstatus\tpass"],
        status_col,
        "retired",
    );
    for (name, source, count) in [
        (
            "a retired spelling in the second grep of a pipeline",
            GREP_PIPELINE,
            1,
        ),
        (
            "usage text mentioning grep is not a command",
            GREP_PRINTED,
            0,
        ),
        (
            "a retired spelling in a quoted remote grep command",
            GREP_SSH,
            1,
        ),
        (
            "retired grep words after quoted or escaped separators",
            GREP_QUOTED_OR_ESCAPED,
            3,
        ),
        (
            "grep segments followed by assignments using the retired word",
            GREP_THEN_ASSIGNMENT,
            0,
        ),
    ] {
        let t = with_source(t.clone(), "fx/scripts/grep_then.sh", Surface::Shell, source);
        out.push((name, t, "RETIRED-IN-PATTERN", count));
    }
    let mut t = b.clone();
    t.table = set_cell(&t.table, &["tool.sh\t3"], status_col, "retired");
    t.consumers = NO_CONSUMERS.to_string();
    out.push(("a retired exit value still emitted", t, "EXIT-RETIRED", 1));
    let mut t = b.clone();
    t.table
        .push_str("fx\tstatus\tstatus\tOk\tsame word, other case\tfixed\t-\t-\t-\n");
    out.push((
        "two fixed values of one field that differ only in case",
        t,
        "TABLE-CASE-DUP",
        1,
    ));
    let mut t = b.clone();
    t.types = TYPES_NO_MARKER.to_string();
    out.push((
        "a document section without its marker line",
        t,
        "DOC-MARKER-MISSING",
        1,
    ));
    let mut t = b.clone();
    t.consumers.push_str("fx_bin\tfx/web/cli.ts\texit:0/9\n");
    out.push((
        "a consumers.tsv exit: key not in the table",
        t,
        "CONSUMER-EXIT-UNRESOLVED",
        1,
    ));
    let mut t = b.clone();
    t.base_table = Some(TABLE.to_string());
    t.table
        .push_str(&format!("{NEW_CLASH}evs-rust-261122:h99\n"));
    out.push((
        "an approved clash-pending row grows the committed count",
        t.clone(),
        "TABLE-CLASH-GREW",
        1,
    ));
    t.table = set_cell(&t.table, &["tool.sh\t5"], status_col, "fixed");
    out.push((
        "an approved clash-pending row replaces a resolved row",
        t.clone(),
        "TABLE-CLASH-GREW",
        0,
    ));
    t.table = set_cell(&t.table, &["tool.sh\t8"], ref_col, "-");
    out.push((
        "a replacement clash-pending row without an approval ref",
        t,
        "TABLE-CLASH-NEW-WITHOUT-REF",
        1,
    ));
    let mut t = b.clone();
    t.table = set_cell(&t.table, &["tool.sh\t5"], status_col, "fixed");
    t.table = set_cell(&t.table, &["sub_tool\t9"], status_col, "fixed");
    out.push((
        "approved initial clash-pending row without a committed table",
        t.clone(),
        "TABLE-CLASH-GREW",
        0,
    ));
    t.base_table = Some(super::TABLE_HEADER.to_string());
    out.push((
        "an approved clash-pending row grows a committed zero-row table",
        t,
        "TABLE-CLASH-GREW",
        1,
    ));
    let mut t = b.clone();
    t.base_table = Some(TABLE.to_string());
    t.table = set_cell(&t.table, &["tool.sh\t5"], status_col, "fixed");
    out.push((
        "resolving a clash-pending row reduces the committed count",
        t,
        "TABLE-CLASH-GREW",
        0,
    ));
    let mut t = b.clone();
    t.exec_map
        .push_str("fx/src/other_lib.rs\tfx_bin\ta library with no literal exit\n");
    out.push((
        "an exec map row with no judged literal exit",
        t,
        "MAP-STALE",
        1,
    ));
    let mut t = b;
    t.families = set_cell(&t.families, &["FX_*"], 4, "maybe");
    out.push((
        "a reason family status outside the closed list",
        t,
        "FAMILY-FORMAT",
        1,
    ));
    out
}

fn run_tree(tree: &Tree) -> Result<Vec<super::Finding>, String> {
    let sources: Vec<SourceFile> = tree
        .sources
        .iter()
        .map(|(p, s, t)| SourceFile {
            path: p.clone(),
            surface: *s,
            text: t.clone(),
        })
        .collect();
    let mut tracked: BTreeSet<String> = sources.iter().map(|s| s.path.clone()).collect();
    tracked.insert("fx/Cargo.toml".to_string());
    let cargo = vec![("fx/Cargo.toml".to_string(), CARGO.to_string())];
    let docs: BTreeMap<String, String> = [
        (TYPES_MD, tree.types.as_str()),
        (CONSUMERS_MD, CONSUMERS_DOC),
        (CONSUMERS_TSV, tree.consumers.as_str()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let inputs = Inputs {
        sources: &sources,
        cargo: &cargo,
        tracked: &tracked,
        table: &tree.table,
        base_table: tree.base_table.as_deref(),
        families: &tree.families,
        allowlist: &tree.allowlist,
        base_allowlist: tree.base_allowlist.as_deref(),
        exec_map: &tree.exec_map,
        docs: &docs,
    };
    judge(&inputs).map(|(findings, _)| findings)
}

/// The result line of every case, or the mismatches.
pub fn run() -> Result<Vec<String>, Vec<String>> {
    let mut lines = Vec::new();
    let mut failures = Vec::new();
    match run_tree(&base()) {
        Ok(found) if found.is_empty() => {
            lines.push("CASE base tree: PASS (no finding)".to_string())
        }
        Ok(found) => failures.push(format!("base tree: expected no finding, got {:?}", found)),
        Err(e) => failures.push(format!("base tree: input error {e}")),
    }
    for (name, tree, tag, count) in cases() {
        match run_tree(&tree) {
            Ok(found) => {
                let hits = found.iter().filter(|f| f.tag == tag).count();
                let others: Vec<String> = found
                    .iter()
                    .filter(|f| f.tag != tag)
                    .map(|f| format!("{} {}", f.tag, f.text))
                    .collect();
                if hits == count && others.is_empty() {
                    let result = if count == 0 {
                        "PASS (no finding)".to_string()
                    } else {
                        format!("FAIL as expected ({count} × {tag})")
                    };
                    lines.push(format!("CASE {name}: {result}"));
                } else {
                    failures.push(format!(
                        "{name}: expected {count} × {tag} only, got {hits} × {tag} and {others:?}"
                    ));
                }
            }
            Err(e) => failures.push(format!("{name}: input error {e}")),
        }
    }
    if failures.is_empty() {
        Ok(lines)
    } else {
        Err(failures)
    }
}
