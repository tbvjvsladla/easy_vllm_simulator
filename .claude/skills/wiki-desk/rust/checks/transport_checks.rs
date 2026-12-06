use std::fs;
use std::path::{Path, PathBuf};
use wiki_desk::accessor::{self, Accessor};
use wiki_desk::gateway::{self, Route};
use wiki_desk::remote::{encode_argv, PROTOCOL_TOKEN};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("wiki-transport-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn accessor_uses_specialized_manifest_and_explicit_local_override() {
    const MANIFEST: &str = "output/multi/manifest.yaml";
    let fixture = Fixture::new();
    fixture.write("output/single/manifest.yaml", "library: bad");
    let resolve = || accessor::resolve(&fixture.0);
    let provenance = || match resolve().unwrap() {
        Accessor::Local { source, .. } => source,
        accessor => panic!("expected local library: {accessor:?}"),
    };
    assert_eq!(provenance(), "default:no-manifest");
    let header = ".claude/rules/strategy.topology.md";
    fixture.write(header, "**topology: multi**\n");
    fixture.write(MANIFEST, "topology: multi\n");
    let expected = format!("default:no-library-block({MANIFEST})");
    assert_eq!(provenance(), expected);
    fixture.write(MANIFEST, "library: {transport: local}\n");
    assert_eq!(provenance(), MANIFEST);
    fixture.write(MANIFEST, "library:\n  transport: ssh\n  repo_root: /main\n  host: main.example\n  user: wiki\n  identity_file: /keys/id\n  known_hosts: /keys/hosts\n  node_id: sub-1\n");
    let Accessor::Ssh(remote) = resolve().unwrap() else {
        panic!("configured library must be remote");
    };
    assert_eq!(remote.source, MANIFEST);
    assert_eq!(remote.host, "main.example");
    fixture.write(MANIFEST, "library: {transport: ssh, host: 'bad; host'}\n");
    assert!(resolve().unwrap_err().contains("manifest library.host"));
    let local = ["status".into(), "--local".into()];
    let err = wiki_desk::cli::run(&local, &fixture.0, "2026-11-29T00:00:00.000Z")
        .err()
        .unwrap();
    assert!(err.to_string().contains("계약 파일은 정확히 하나"));
}

#[test]
fn gateway_binds_writes_and_accepts_only_closed_routes() {
    let root = Path::new("/trusted");
    let raw = |input: &str| gateway::vet(input, "sub-1", "mirror", root);
    let vet = |argv: &[&str]| {
        let argv: Vec<_> = argv.iter().map(|s| (*s).to_owned()).collect();
        raw(&format!("{PROTOCOL_TOKEN} {}", encode_argv(&argv)))
    };
    let sync = ["sync", "--apply", "--request-id", "req-0001"];
    let mut expected = sync.map(str::to_owned).to_vec();
    expected.extend(["--as", "sub-1", "--root", "/trusted", "--local"].map(str::to_owned));
    assert_eq!(vet(&sync).unwrap(), Route::Wiki(expected));
    for argv in [
        &["remove", "--apply"][..],
        &["sync", "--apply", "--as", "main"][..],
        &[
            "sync",
            "--apply",
            "--request-id",
            "req-0001",
            "--accept-removed",
            "mirror/sub-2/docs/other.md",
        ][..],
        &["sync", "--apply"][..],
        &["read", "one", "two"][..],
        &["query", "--root", "/tmp"][..],
    ] {
        assert_eq!(vet(argv).unwrap_err().code, 126, "{argv:?}");
    }
    assert_eq!(raw("rsync --server . .").unwrap(), Route::Receive);
    assert_eq!(raw("rsync --server --sender . .").unwrap_err().code, 126);
    assert_eq!(raw("sh -c status").unwrap_err().code, 126);
    let elf = Path::new("/trusted/.claude/skills/wiki-desk/rust/target/release/wiki-desk-gateway");
    assert_eq!(gateway::delivered_root(elf).unwrap(), root);
}
