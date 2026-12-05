//! The original's `--self-test` (T1..T7): the length-target rule, the JSON-object arguments and the sweep offset of
//! `slice`, each printed as `  [PASS] label` / `  [FAIL] label`.

use crate::campaign_record::CampaignField;
use crate::dataset_commands::{cmd_slice, Namespace};
use crate::dataset_prep::{
    column_mapper, dataset_argument, target_rows, Console, Recorder, OUTPUT_COUNT_COL, PREP_META,
    PREP_NAME, PROMPT_COUNT_COL,
};
use crate::guidellm::Failure;
use crate::report_support::ReportValue;
use crate::wire_text::{wire_text, WireText, WireTextExt as _};
use agent_runtime_support::json::wire::{self, Record};
use agent_runtime_support::serde_json::{json, Value};
use std::path::PathBuf;

fn repeated(count: i64, line: &str, times: usize) -> Vec<Value> {
    vec![json!([count, line]); times]
}

fn dict(entries: &[(&str, Record)]) -> Record {
    Record::object(entries.iter().cloned())
}

fn loads(text: &str) -> Result<Record, wire::Error> {
    wire::from_str(text).map(|document| Record::decode(document.root()))
}

fn parsed(text: &WireText) -> Record {
    loads(&text.to_utf8().expect("JSON arguments are ASCII")).expect("JSON argument")
}

struct ScratchDir(PathBuf);

impl ScratchDir {
    fn create() -> Result<Self, Failure> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let path =
            std::env::temp_dir().join(format!("dataset_prep_{}_{stamp}", std::process::id()));
        std::fs::create_dir(&path).map_err(|error| {
            Failure::builtin(
                crate::pyfs::os_error_kind(&error),
                &crate::cli::os_error_text(&error, &wire_text(&path.display().to_string())),
            )
        })?;
        Ok(ScratchDir(path))
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `_self_test()`: the exit status, 0 when every check passed.
pub fn self_test(console: &mut dyn Console) -> Result<i32, Failure> {
    let mut failures: Vec<String> = Vec::new();
    let mut check =
        |label: &str, condition: bool, console: &mut dyn Console| -> Result<(), Failure> {
            console.print(&wire_text(&format!(
                "  [{}] {label}",
                if condition { "PASS" } else { "FAIL" }
            )))?;
            if !condition {
                failures.push(label.to_string());
            }
            Ok(())
        };
    let length = Value::from(1024);

    let mut rows = repeated(1025, "a", 5);
    rows.extend(repeated(1024, "b", 2));
    rows.extend(repeated(300, "c", 1));
    let found = target_rows(&Value::Array(rows), &length)?;
    check(
        "T1 BOS 를 세는 토크나이저(1025 최빈) → 목표 1025 · 5 행",
        found.target == 1025 && found.pool.len() == 5,
        console,
    )?;
    let mut rows = repeated(1024, "a", 4);
    rows.extend(repeated(1022, "z", 1));
    let found = target_rows(&Value::Array(rows), &length)?;
    check(
        "T2 최빈 1024 → 꼬리 조각(1022) 제외",
        found.into_value() == json!([1024, ["a", "a", "a", "a"]]),
        console,
    )?;
    let found = target_rows(&Value::Array(repeated(512, "a", 4)), &length)?;
    check(
        "T3 목표가 input_len 에서 크게 벗어나면 빈 목록(호출부 fail-closed)",
        found.pool.is_empty(),
        console,
    )?;
    let spec = dict(&[(
        "column_map",
        dict(&[("text_column", Record::string("article"))]),
    )]);
    let mapper = parsed(&column_mapper(CampaignField::Open(&spec), true)?);
    let data = parsed(&dataset_argument(
        CampaignField::Open(&Record::string("json_file")),
        CampaignField::Open(&Record::string("/out/x.jsonl")),
    )?);
    let expected_mappings = dict(&[
        ("text_column", Record::string("article")),
        (
            "prompt_tokens_count_column",
            Record::string(PROMPT_COUNT_COL),
        ),
        (
            "output_tokens_count_column",
            Record::string(OUTPUT_COUNT_COL),
        ),
    ]);
    let split = dict(&[("split", Record::string("train"))]);
    check(
        "T4 데이터·매퍼 인자는 JSON 객체(쉼표 분할 회피)",
        mapper
            .get("column_mappings")
            .is_some_and(|found| found.same_value(&expected_mappings))
            && data
                .get("load_kwargs")
                .is_some_and(|found| found.same_value(&split)),
        console,
    )?;

    // T5..T7: the sweep offset of `slice`, run against a prepared dataset of 100 identical-length rows.
    let scratch = ScratchDir::create()?;
    let folder = scratch.0.clone();
    let write = |name: &str, text: String| {
        std::fs::write(folder.join(name), text).map_err(|error| {
            Failure::builtin(
                crate::pyfs::os_error_kind(&error),
                &crate::cli::os_error_text(&error, &wire_text(name)),
            )
        })
    };
    write(
        "spec.json",
        "{\"dataset_kind\": \"parquet_file\", \"seed\": 42}".to_string(),
    )?;
    write(
        PREP_META,
        "{\"rows\": 100, \"key\": {\"tokenizer_digest\": \"x\"}}".to_string(),
    )?;
    write(
        PREP_NAME,
        (0..100)
            .map(|id| format!("{{\"{PROMPT_COUNT_COL}\": 1024, \"id\": {id}}}\n"))
            .collect(),
    )?;
    let text_of = |name: &str| Record::string(&folder.join(name).display().to_string());
    let slice = |index: i64, salt: &str| -> Result<Vec<i64>, Failure> {
        let mut namespace = Record::Object(Vec::new());
        namespace.set("spec", text_of("spec.json"));
        namespace.set("cache", Record::string(&folder.display().to_string()));
        namespace.set("run_index", Record::int(index));
        namespace.set("count", Record::int(10));
        namespace.set("input_len", Record::int(1024));
        namespace.set("output_len", Record::int(256));
        namespace.set("out", text_of("o.jsonl"));
        namespace.set("sidecar", text_of("s.json"));
        namespace.set("tokenizer_label", Record::string("t"));
        namespace.set("sweep_salt", Record::string(salt));
        cmd_slice(&Namespace(&namespace), &mut Recorder::default())?;
        let written = std::fs::read_to_string(folder.join("o.jsonl")).unwrap_or_default();
        Ok(written
            .lines()
            .filter_map(|line| loads(line).ok())
            .filter_map(|row| match row.get("id")? {
                Record::Integer(id) => id.parse().ok(),
                _ => None,
            })
            .collect())
    };
    check(
        "T5 salt 부재 = 종전 거동(런 0 = 행 0..9)",
        slice(0, "")? == (0..10).collect::<Vec<i64>>(),
        console,
    )?;
    let first = slice(0, "2026-10-17T00:00:00Z")?;
    let second = slice(1, "2026-10-17T00:00:00Z")?;
    let repeat = slice(0, "2026-10-17T00:00:00Z")?;
    check(
        "T6 같은 salt 의 런끼리 겹치지 않고 재현된다",
        !first.iter().any(|id| second.contains(id)) && first == repeat,
        console,
    )?;
    check(
        "T7 다른 salt(다른 스윕)는 다른 행에서 시작한다(prefix cache 재적중 회피)",
        first != slice(0, "2026-10-17T01:00:00Z")?,
        console,
    )?;
    drop(scratch);
    if !failures.is_empty() {
        let list = Record::Array(failures.iter().map(|label| Record::string(label)).collect());
        console.error(&wire_text(&format!(
            "[dataset_prep] self-test FAIL {}\n",
            list.repr()
        )));
        return Ok(1);
    }
    console.print(&wire_text("[dataset_prep] self-test PASS — T1~T7"))?;
    Ok(0)
}
