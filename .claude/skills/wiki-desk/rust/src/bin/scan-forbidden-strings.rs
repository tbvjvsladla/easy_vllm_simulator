use agent_runtime_support::serde_json::{self, json};
use serde::Serialize;
use std::{
    fs,
    io::{self, Read},
    path::Path,
};
use wiki_desk::publication::{node_io, package_root, utf16_cmp, walk, FileEntry};

const MAX_BYTES: u64 = 4 * 1024 * 1024;
const EXEMPT_MARK: &str = "pii-scan-fixture";
const GENERIC: &str = concat!("192.", "168.");
const SKIP: &[&str] = &[
    ".git",
    "__pycache__",
    ".pytest_cache",
    "dist",
    "node_modules",
];

#[derive(Serialize)]
struct Hit<'a> {
    line: usize,
    what: String,
    exempt: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<&'a str>,
}

fn scan<'a>(text: &str, terms: &[&str], path: Option<&'a str>) -> Vec<Hit<'a>> {
    let mut hits = Vec::new();
    let text = text.replace("\r\n", "\n");
    for (i, line) in text.split(['\r', '\n']).enumerate() {
        let exempt = line.contains(EXEMPT_MARK);
        let found = terms
            .iter()
            .filter(|&&t| !t.is_empty() && line.contains(t))
            .map(|t| format!("term:{t}"));
        let generic = line.contains(GENERIC).then(|| format!("generic:{GENERIC}"));
        hits.extend(found.chain(generic).map(|what| Hit {
            line: i + 1,
            what,
            exempt,
            path,
        }));
    }
    hits
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Report<'a> {
    hits: Vec<Hit<'a>>,
    exempted: Vec<Hit<'a>>,
    skipped_large: Vec<&'a str>,
    unreadable: Vec<String>,
    scanned: usize,
}

fn scan_files<'a>(files: &'a [String], terms: &[&str], terms_file: &Path) -> Report<'a> {
    let mut report = Report::default();
    let terms_real = fs::canonicalize(terms_file).ok();
    for file in files {
        let meta = match fs::metadata(file) {
            Ok(meta) => meta,
            Err(error) => {
                report
                    .unreadable
                    .push(format!("{file}: {}", node_io("stat", file, error)));
                continue;
            }
        };
        if !meta.is_file()
            || terms_real
                .as_ref()
                .is_some_and(|p| fs::canonicalize(file).as_ref().is_ok_and(|f| f == p))
        {
            continue;
        }
        if meta.len() > MAX_BYTES {
            report.skipped_large.push(file);
            continue;
        }
        let bytes = match fs::read(file) {
            Ok(bytes) => bytes,
            Err(error) => {
                report
                    .unreadable
                    .push(format!("{file}: {}", node_io("open", file, error)));
                continue;
            }
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };
        report.scanned += 1;
        for hit in scan(text, terms, Some(file)) {
            if hit.exempt {
                &mut report.exempted
            } else {
                &mut report.hits
            }
            .push(hit);
        }
    }
    report
}

#[derive(Default)]
struct Args {
    terms: Vec<String>,
    terms_file: Option<String>,
    files_from: Option<String>,
    root: Option<String>,
    json: bool,
    stdin_text: bool,
    meta: bool,
}

fn parse() -> Result<Args, String> {
    let mut options = Args::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--" {
            options.root = options.root.or_else(|| args.next());
            break;
        }
        if arg == "-" || !arg.starts_with('-') {
            options.root.get_or_insert(arg);
            continue;
        }
        let (name, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(name, value)| (name, Some(value)));
        match name {
            "--term" | "--terms-file" | "--files-from" => {
                let value = inline
                    .map(str::to_owned)
                    .or_else(|| args.next())
                    .ok_or_else(|| format!("Option '{name} <value>' argument missing"))?;
                if inline.is_none() && value != "-" && value.starts_with('-') {
                    return Err(format!(
                        "Option '{name}' argument is ambiguous. Use '{name}=-XYZ'."
                    ));
                }
                match name {
                    "--term" => options.terms.push(value),
                    "--terms-file" => options.terms_file = Some(value),
                    _ => options.files_from = Some(value),
                }
            }
            "--json" | "--stdin-text" | "--meta" => {
                if inline.is_some() {
                    return Err(format!("Option '{name}' does not take an argument"));
                }
                match name {
                    "--json" => options.json = true,
                    "--stdin-text" => options.stdin_text = true,
                    _ => options.meta = true,
                }
            }
            _ => return Err(format!("Unknown option '{name}'")),
        }
    }
    Ok(options)
}

fn input(file: &str) -> Result<String, String> {
    let bytes = if file == "-" {
        let mut bytes = Vec::new();
        io::stdin().lock().read_to_end(&mut bytes).map(|_| bytes)
    } else {
        fs::read(file)
    };
    bytes
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .map_err(|e| node_io("open", file, e))
}

fn run() -> Result<i32, String> {
    let opts = parse()?;
    let package = package_root()?;
    let default_terms = package
        .ancestors()
        .nth(2)
        .ok_or("missing .claude directory")?
        .join("pii_terms.txt");
    let explicit: Vec<_> = opts.terms.iter().map(String::as_str).collect();
    if opts.meta {
        println!(
            "{}",
            json!({"exempt_mark": EXEMPT_MARK, "max_bytes": MAX_BYTES, "default_terms_file": default_terms})
        );
        return Ok(0);
    }
    if opts.stdin_text {
        println!(
            "{}",
            serde_json::to_string(&scan(&input("-")?, &explicit, None)).unwrap()
        );
        return Ok(0);
    }
    let terms_file = opts
        .terms_file
        .as_deref()
        .map(Path::new)
        .unwrap_or(&default_terms);
    let data = if terms_file.is_file() {
        String::from_utf8_lossy(
            &fs::read(terms_file).map_err(|e| node_io("open", &terms_file.to_string_lossy(), e))?,
        )
        .into_owned()
    } else {
        String::new()
    };
    let terms: Vec<_> = data
        .split('\n')
        .map(wiki_desk::publication::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
        .chain(explicit)
        .collect();
    let files: Vec<String> = if let Some(list) = opts.files_from {
        input(&list)?
            .split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line))
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect()
    } else if let Some(root) = opts.root {
        let mut files = Vec::new();
        walk(Path::new(&root), SKIP, &mut |entry, path| {
            if matches!(entry, FileEntry::Regular) {
                files.push(wiki_desk::publication::joined_path(path));
            }
            Ok(())
        })?;
        files.sort_by(|a, b| utf16_cmp(a, b));
        files
    } else {
        eprintln!("사용: scan-forbidden-strings.ts <root> | --files-from <목록|-> [--term T] [--terms-file F] [--json]");
        return Ok(2);
    };
    let report = scan_files(&files, &terms, terms_file);
    if opts.json {
        println!("{}", serde_json::to_string(&report).unwrap());
    } else {
        for path in &report.skipped_large {
            println!("SKIP(too-large>{MAX_BYTES}B) {path}");
        }
        for path in &report.unreadable {
            println!("SKIP(unreadable) {path}");
        }
        for hit in report.exempted.iter().chain(&report.hits) {
            let label = if hit.exempt {
                format!("EXEMPT({EXEMPT_MARK})")
            } else {
                "HIT".into()
            };
            println!("{label} {}:{}: {}", hit.path.unwrap(), hit.line, hit.what);
        }
        if report.hits.is_empty() {
            println!(
                "PASS forbidden string scan: 0 hits (면제 {} · 미스캔 large={} unreadable={})",
                report.exempted.len(),
                report.skipped_large.len(),
                report.unreadable.len()
            );
        }
    }
    Ok(i32::from(!report.hits.is_empty()))
}

fn main() {
    wiki_desk::publication::exit(run());
}
