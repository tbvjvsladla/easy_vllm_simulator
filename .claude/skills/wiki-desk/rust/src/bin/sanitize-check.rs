use fancy_regex::Regex;
use std::{env, fs};
use wiki_desk::publication::{exit, node_io, package_root, walk, FileEntry};

fn run() -> Result<i32, String> {
    let root = env::args_os()
        .nth(1)
        .map_or_else(package_root, |root| Ok(root.into()))?;
    let patterns = [
        ("site_name", r"\u{acbd}\u{b9ac}\u{b098}\u{b77c}|[kK][yY][uU][nN][gG][rR][iI][nN][aA][rR][aA]"),
        ("home_path", r"/home/[a-z_][a-z0-9_-]*/"),
        ("private_ip", r"(?<![0-9.])(?:10\.[0-9]{1,3}|172\.(?:1[6-9]|2[0-9]|3[01])|192\.168)\.[0-9]{1,3}\.[0-9]{1,3}(?![0-9])"),
        ("project_identifier", r"(?<![A-Za-z0-9_])(?:[0-9]{2}_[A-Z][A-Za-z]+_[A-Za-z_]+|(?<!\\)x[0-9]{2}(?:_unknown)?)(?![A-Za-z0-9_])"),
    ].map(|(name, regex)| (name, Regex::new(regex).expect("constant sanitation pattern")));
    let mut hits = Vec::new();
    walk(
        &root,
        &[".git", "node_modules", ".cache", "target"],
        &mut |kind, path| {
            if matches!(kind, FileEntry::Regular) {
                let bytes =
                    fs::read(path).map_err(|e| node_io("open", &path.to_string_lossy(), e))?;
                if !bytes.contains(&0) {
                    let rel = path.strip_prefix(&root).unwrap().display();
                    for (i, line) in String::from_utf8_lossy(&bytes).split('\n').enumerate() {
                        for (name, pattern) in &patterns {
                            if pattern.is_match(line).map_err(|e| e.to_string())? {
                                hits.push(format!("{rel}:{}: {name}", i + 1));
                            }
                        }
                    }
                }
            }
            Ok(())
        },
    )?;
    for hit in &hits {
        println!("{hit}");
    }
    println!(
        "SANITIZE {} ({} hits)",
        if hits.is_empty() { "OK" } else { "FAIL" },
        hits.len()
    );
    Ok(i32::from(!hits.is_empty()))
}

fn main() {
    exit(run());
}
