use agent_runtime_support::serde_json::{self, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use wiki_desk::cli::{self, Output};
use wiki_desk::search::{query_tokens, tokenize};

const NOW: &str = "2026-11-29T00:00:00.000Z";
const CONTRACT: &str = include_str!("../../checks/fixtures/contract/valid.json");
const A: &str = "docs/devlog/devlog_26110100_A.md";
const B: &str = "docs/devlog/devlog_26110100_B.md";
const C: &str = "docs/devlog/devlog_26110100_C.md";

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "wiki-desk-search-check-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let fixture = Self(root);
        fixture.write("fixture-contract.json", CONTRACT);
        fixture
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn init(&self) -> Output {
        self.call(&[
            "--local",
            "init",
            "--apply",
            "--contract",
            self.0.join("fixture-contract.json").to_str().unwrap(),
        ])
    }

    fn duplicate_titles(&self) {
        let doc =
            "---\ntitle: Guide\n---\nPreamble.\n# Ｂｏｌｄ ###\n\n𐐀 한국.\n\n~~~\n# fenced\n~~~\n";
        self.write(A, doc);
        self.write(B, doc);
        self.write(
            C,
            "---\ntitle: Elsewhere\n---\n# Another\n\nA rather different document.\n",
        );
        self.init();
        assert_eq!(self.call(&["--apply", "sync", "--as=all"]).code, 0);
    }

    fn raw(&self, args: &[&str]) -> Result<Output, cli::CliError> {
        cli::run(
            &args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>(),
            &self.0,
            NOW,
        )
    }

    fn call(&self, args: &[&str]) -> Output {
        self.raw(args).unwrap()
    }

    fn query(&self, term: &str) -> (String, Value) {
        let out = self.call(&["--local", "query", "--terms", term]);
        assert_eq!(out.code, 0);
        let value = serde_json::from_str(&out.stdout).unwrap();
        (out.stdout, value)
    }

    fn cache(&self) -> PathBuf {
        self.0.join("__llm-wiki/.cache/index.json")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn token_rules_match_nfkc_lowercase_and_utf16_length() {
    assert_eq!(
        tokenize("ＡＢＣ ﬃ ΟΣ ΟΣΑ K Agent_Config.yaml 한국 ㅎㅏㄴ 각 𐐀 𑷠 ½ ² a-2 x"),
        [
            "abc",
            "ffi",
            "ος",
            "οσα",
            "agent",
            "config",
            "yaml",
            "agent_config.yaml",
            "한국",
            "하",
            "각",
            "𐐨",
            "𑷠",
            "a-2"
        ],
    );
    assert_eq!(
        query_tokens(&["Agent agent".into(), "AGENT config".into()]),
        ["agent", "config"]
    );
}

#[test]
fn ranking_cache_rebuild_and_card_health_follow_the_source() {
    let shelf = Fixture::new();
    shelf.duplicate_titles();
    let (stdout, first) = shelf.query("bold 𐐀 한국 unmatched");
    assert_eq!(
        first["query_tokens"],
        serde_json::json!(["bold", "𐐨", "한국", "unmatched"])
    );
    assert_eq!(first["unmatched_tokens"], serde_json::json!(["unmatched"]));
    assert_eq!(first["results"][0]["path"], A);
    assert_eq!(first["results"][1]["path"], B);
    assert_eq!(
        first["results"][0]["spans"][0]["heading_path"],
        serde_json::json!(["Ｂｏｌｄ"])
    );
    assert_eq!(first["results"][0]["spans"][0]["ref"], format!("{A}:5-7"));
    assert!(stdout.contains("      \"authority_rank\": 60,\n"));
    assert_eq!(first["index_rebuilt"], 3);
    assert!(first["index_cache_reset"].is_null());
    let cache = fs::read_to_string(shelf.cache()).unwrap();
    assert!(cache.starts_with("{\"v\":1,\"docs\":[{\"p\":"));
    assert!(!cache.ends_with('\n'));

    assert_eq!(shelf.query("bold").1["index_rebuilt"], 0);
    assert_eq!(fs::read_to_string(shelf.cache()).unwrap(), cache);
    fs::write(shelf.cache(), "{\"v\":9,\"docs\":[]}").unwrap();
    let (_, reset) = shelf.query("bold");
    assert_eq!(reset["index_rebuilt"], 3);
    assert_eq!(reset["index_cache_reset"], "캐시 포맷 버전 불일치: 9 ≠ 1");
    assert_eq!(fs::read_to_string(shelf.cache()).unwrap(), cache);

    shelf.write(A, "# Bold\nChanged source.\n");
    shelf.write(&format!("__llm-wiki/cards/{B}.card.md"), "invalid\n");
    fs::remove_file(shelf.0.join(format!("__llm-wiki/cards/{C}.card.md"))).unwrap();
    let (_, changed) = shelf.query("bold");
    assert_eq!(changed["index_rebuilt"], 1);
    assert_eq!(changed["stale"], serde_json::json!([A]));
    assert_eq!(changed["invalid_cards"], serde_json::json!([B]));
    assert_eq!(changed["missing_cards"], serde_json::json!([C]));
    fs::remove_file(shelf.0.join(C)).unwrap();
    assert_eq!(shelf.query("bold").1["index_rebuilt"], 0);
    assert!(!fs::read_to_string(shelf.cache()).unwrap().contains(C));
    fs::write(shelf.cache(), "{oops").unwrap();
    assert_eq!(
        shelf.query("bold").1["index_cache_reset"],
        "캐시 JSON 문법 오류: Expected property name or '}' in JSON at position 1 (line 1 column 2)"
    );
}

#[test]
fn local_verbs_and_parse_diagnostics_share_the_ts_shapes() {
    let shelf = Fixture::new();
    shelf.duplicate_titles();
    let status = shelf.call(&[
        "--local",
        "--root=.",
        "status",
        "ignored",
        "--contract=unused",
    ]);
    assert_eq!(status.stderr, "");
    assert_eq!(status.code, 0);
    assert_eq!(
        status.stdout,
        concat!(
            "{\n  \"wiki_dir\": \"__llm-wiki\",\n  \"project_name\": \"t\",\n",
            "  \"sources\": 3,\n  \"cards\": 3,\n  \"archived\": 0,\n  \"index_cache\": false\n}\n"
        )
    );
    assert_eq!(
        shelf.call(&["read", &format!("{A}:4-5")]).stdout,
        format!("{{\n  \"ref\": \"{A}:4-5\",\n  \"text\": \"Preamble.\\n# Ｂｏｌｄ ###\"\n}}\n")
    );
    let tree: Value = serde_json::from_str(&shelf.call(&["tree", A]).stdout).unwrap();
    assert_eq!(tree[0]["level"], 0);
    assert_eq!(tree[1]["title"], "Ｂｏｌｄ");
    assert_eq!(tree[1]["end"], 12);
    assert_eq!(tree.as_array().unwrap().len(), 2);
    let contract: Value = serde_json::from_str(&shelf.call(&["contract"]).stdout).unwrap();
    assert_eq!(contract["schema_version"], 1);
    assert_eq!(shelf.call(&["check"]).code, 0);
    let removed = shelf.call(&["--apply", "remove"]);
    assert_eq!(removed.code, 0);
    assert!(Path::new(&shelf.0.join("__llm-wiki/contract.json")).exists());
    assert_eq!(shelf.call(&["check"]).code, 1);

    let error = |args: &[&str]| shelf.raw(args).err().unwrap().to_string();
    assert_eq!(
        error(&["--local=true", "status"]),
        "TypeError [ERR_PARSE_ARGS_INVALID_OPTION_VALUE]: Option '--local' does not take an argument"
    );
    assert_eq!(
        error(&["query", "--limit=1e-1"]),
        "Error: --limit는 양의 정수: 1e-1"
    );
    assert_eq!(
        error(&["read", "path:4-2"]),
        "Error: ref 범위 오류: path:4-2"
    );
    assert!(error(&["tree", "../absent.md"]).contains("안전하지 않은 상대경로"));
    assert!(error(&["constructor"]).starts_with("Error: 알 수 없는 명령: constructor\n"));
}
