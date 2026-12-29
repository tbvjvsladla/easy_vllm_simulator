//! The serving records and files of one configuration.

use std::path::{Path, PathBuf};

use crate::{env_file, fail, read_json, Result, Value};

/// One configuration of one `output/<topology>/` folder.
pub struct Cell {
    pub repo: PathBuf,
    pub config: String,
    pub topology: String,
    pub plane: String,
    pub dir: PathBuf,
}

/// One serving record.
pub struct Record {
    pub ok: bool,
    /// Epoch seconds.
    pub time: i64,
    pub path: PathBuf,
}

impl Cell {
    /// Finds the topology and plane of a configuration.
    ///
    /// # Errors
    /// When the configuration is absent or exists in both topologies.
    pub fn open(
        repo: &Path,
        config: &str,
        topology: Option<&str>,
        plane: Option<&str>,
    ) -> Result<Self> {
        let plain = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
        if config.is_empty() || !config.chars().all(plain) {
            return fail(format!("설정 이름이 잘못되었습니다: {config}"));
        }
        let found: Vec<&str> = ["single", "multi"]
            .into_iter()
            .filter(|t| topology.is_none_or(|wanted| wanted == *t))
            .filter(|t| {
                repo.join(format!("output/{t}/configs/{config}.yaml"))
                    .is_file()
            })
            .collect();
        let topology = match found[..] {
            [one] => one.to_owned(),
            [] => return fail(format!("output/*/configs/{config}.yaml 이 없습니다.")),
            _ => return fail("single과 multi에 모두 있습니다. --topology 를 주세요."),
        };
        let dir = repo.join("output").join(&topology);
        let plane = plane.map_or_else(
            || {
                if dir.join("docker-compose.yaml").is_file() {
                    "docker"
                } else {
                    "venv"
                }
                .to_owned()
            },
            str::to_owned,
        );
        Ok(Self {
            repo: repo.to_owned(),
            config: config.to_owned(),
            topology,
            plane,
            dir,
        })
    }

    /// Variables compose and the run script see: `.env`, the cluster env and the configuration env.
    pub fn vars(&self) -> Vec<(String, String)> {
        let mut vars = env_file(&self.dir.join(".env"));
        if self.topology == "multi" {
            vars.extend(env_file(&self.dir.join("envs/.env.cluster")));
        }
        vars.extend(env_file(
            &self.dir.join(format!("envs/.env.{}", self.config)),
        ));
        vars
    }

    /// Success and failure records, newest first.
    pub fn records(&self) -> Vec<Record> {
        let bench = self.dir.join("benchlog");
        let mut found = Vec::new();
        if self.topology == "multi" {
            let proof = bench.join(format!("serve_proof_{}.json", self.config));
            let passed = read_json(&proof)
                .is_ok_and(|p| p["ready"] == Value::Bool(true) && p["inference_verdict"] == "PASS");
            if passed {
                found.push(Record {
                    ok: true,
                    time: time_of(&proof),
                    path: proof,
                });
            }
        } else {
            // `lite_publish/<config>_<UTC>/`, a benchmark's `sweep_*/`, or the folder itself.
            let name = format!("lite_warm_{}.json", self.config);
            let runs = entries(&bench)
                .into_iter()
                .chain(entries(&bench.join("lite_publish")))
                .chain([bench.clone()]);
            for run in runs {
                let path = run.join(&name);
                if read_json(&path).is_ok_and(|v| v["completed"].as_i64().is_some_and(|n| n > 0)) {
                    let stamp = file_name(&run).rsplit('_').next().and_then(stamp_epoch);
                    found.push(Record {
                        ok: true,
                        time: stamp.unwrap_or_else(|| time_of(&path)),
                        path,
                    });
                }
            }
        }
        for path in entries(&bench.join(format!("serve_fail_{}", self.config))) {
            let name = file_name(&path);
            let exited = (name.starts_with("engine_exited_") || name.starts_with("master_exited"))
                && name.ends_with(".log");
            // A measured log is also kept for successful starts.
            let measured = name.ends_with("_measured.log")
                && !name.starts_with("slave")
                && !std::fs::read(&path).is_ok_and(|bytes| {
                    String::from_utf8_lossy(&bytes).contains("Application startup complete")
                });
            if exited || measured {
                let time = name
                    .split(['_', '.'])
                    .find_map(stamp_epoch)
                    .unwrap_or_else(|| time_of(&path));
                found.push(Record {
                    ok: false,
                    time,
                    path,
                });
            }
        }
        found.sort_by_key(|r| std::cmp::Reverse(r.time));
        found
    }

    /// The engine start line of the log that belongs to a record.
    pub fn engine_line(&self, record: &Record) -> Option<String> {
        let mut logs = vec![record.path.clone()];
        if record.ok {
            let folder = record.path.parent()?;
            logs = if self.topology == "multi" {
                entries(
                    &self
                        .dir
                        .join(format!("benchlog/serve_fail_{}", self.config)),
                )
            } else {
                // A folder can hold the logs of several configurations.
                ["", "head_"]
                    .map(|part| folder.join(format!("lite_engine_{part}{}.log", self.config)))
                    .to_vec()
            };
        }
        logs.iter()
            .filter_map(|p| std::fs::read(p).ok())
            .find_map(|bytes| {
                String::from_utf8_lossy(&bytes)
                    .lines()
                    .find(|l| l.contains("Initializing a V1 LLM engine"))
                    .map(str::to_owned)
            })
    }
}

/// The last error line of a failure log.
pub fn last_error(log: &Path) -> Option<String> {
    let bytes = std::fs::read(log).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let line = text.lines().rev().find(|l| l.contains("Error:"))?;
    Some(line.trim().chars().take(300).collect())
}

/// Sorted entries of a folder; a missing folder has none.
pub fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    found.sort();
    found
}

pub fn file_name(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("")
}

fn time_of(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// `YYYYMMDDTHHMMSSZ` as epoch seconds.
fn stamp_epoch(stamp: &str) -> Option<i64> {
    if stamp.len() != 16 || !stamp.is_ascii() || &stamp[8..9] != "T" || !stamp.ends_with('Z') {
        return None;
    }
    let part = |from: usize, to: usize| stamp[from..to].parse::<i64>().ok();
    let (y, m, d) = (part(0, 4)?, part(4, 6)?, part(6, 8)?);
    let y = if m <= 2 { y - 1 } else { y };
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = y.div_euclid(400) * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days * 86_400 + part(9, 11)? * 3600 + part(11, 13)? * 60 + part(13, 15)?)
}
