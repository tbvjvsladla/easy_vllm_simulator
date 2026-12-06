mod idf;
mod index;
mod spans;
mod tokenize;

pub use tokenize::{query_tokens, tokenize};

use crate::contract::compile_pattern;
use crate::markdown::Markdown;
use crate::okf::{infer_filename, Card};
use crate::shelf::{Result, Shelf, Source};
use agent_runtime_support::serde_json::{json, Value};
use serde::Serialize;
use std::time::Instant;

struct SearchConfig {
    k1: f64,
    b: f64,
    boosts: [f64; 4],
    authority_weight: f64,
    span_max_lines: usize,
    result_limit: usize,
    spans_per_result: usize,
}

impl SearchConfig {
    fn from_contract(contract: &Value) -> Self {
        let cfg = &contract["search"];
        let number = |key: &str| cfg[key].as_f64().unwrap();
        Self {
            k1: number("bm25_k1"),
            b: number("bm25_b"),
            boosts: index::FIELDS.map(|field| cfg["field_boost"][field].as_f64().unwrap()),
            authority_weight: number("authority_weight"),
            span_max_lines: number("span_max_lines") as usize,
            result_limit: number("result_limit") as usize,
            spans_per_result: number("spans_per_result") as usize,
        }
    }
}

struct Document<'a> {
    path: &'a str,
    hash: &'a str,
    title: String,
    meta: String,
    markdown: Markdown<'a>,
    authority: f64,
}

fn scalars(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Null => {}
        Value::String(value) => out.push(value.clone()),
        Value::Array(items) => items.iter().for_each(|item| scalars(item, out)),
        Value::Object(object) => crate::entries(object)
            .into_iter()
            .for_each(|(_, value)| scalars(value, out)),
        _ => out.push(crate::json(value)),
    }
}

fn metadata(card: &Card) -> String {
    let mut values = vec![card.kind.clone()];
    values.extend(card.tags.iter().cloned());
    for map in [&card.source_meta, &card.source_meta_unknown] {
        for (_, value) in crate::entries(map) {
            scalars(value, &mut values);
        }
    }
    values.join(" ")
}

#[derive(Serialize)]
struct Hit<'a> {
    path: &'a str,
    score: f64,
    authority_rank: f64,
    title: &'a str,
    spans: Vec<spans::Span<'a>>,
}

impl Shelf {
    pub fn query(&self, terms: &[String], limit: Option<usize>) -> Result<Value> {
        if limit == Some(0) {
            return Err("limit는 양의 정수: 0".into());
        }
        let tokens = query_tokens(terms);
        if tokens.is_empty() {
            return Err(format!(
                "질의어가 색인 가능한 토큰을 만들지 못함(1글자 영숫자·기호만): {}",
                crate::json(&json!(terms))
            ));
        }
        let started = Instant::now();
        let paths = self.sources()?;
        let sources = paths
            .iter()
            .map(|path| self.read_listed_source(path))
            .collect::<Result<Vec<Source>>>()?;
        let filename = compile_pattern(self.contract()["filename_pattern"].as_str().unwrap())
            .map_err(|e| e.to_string())?;
        let mut docs = Vec::with_capacity(paths.len());
        let mut stale = Vec::new();
        let mut missing = Vec::new();
        let mut invalid = Vec::new();
        for (path, source) in paths.iter().zip(&sources) {
            let parsed = self.parsed_card(path)?;
            let card = match parsed {
                Some(Ok(card)) => {
                    if card.source_sha256 != source.sha256 {
                        stale.push(path);
                    }
                    Some(card)
                }
                Some(Err(_)) => {
                    invalid.push(path);
                    None
                }
                None => {
                    missing.push(path);
                    None
                }
            };
            let basename = path.rsplit('/').next().unwrap();
            let title = match card.as_ref().and_then(|card| card.title.clone()) {
                Some(title) => title,
                None => infer_filename(&filename, basename)?
                    .map_or_else(|| basename.into(), |(_, title)| title.replace('_', " ")),
            };
            docs.push(Document {
                path,
                hash: &source.sha256,
                title,
                meta: card.as_ref().map_or_else(String::new, metadata),
                markdown: Markdown::new(&source.text),
                authority: self.authority_for(path)?.authority_rank,
            });
        }
        let cached = self.read_cache()?;
        let loaded = index::load(cached.as_deref(), &docs);
        if let Some(bytes) = &loaded.replacement {
            // Concurrent shared readers can publish the same derived data.
            if cached.as_deref() != Some(bytes.as_bytes()) {
                self.replace_cache(bytes.as_bytes())?;
            }
        }
        let cfg = SearchConfig::from_contract(self.contract());
        let weights = loaded.index.weights(&tokens);
        let lookup = tokens
            .iter()
            .zip(&weights)
            .enumerate()
            .filter_map(|(i, (token, weight))| Some((token.as_str(), (i, (*weight)?))))
            .collect();
        let results: Vec<_> = loaded
            .index
            .score(&docs, &tokens, &weights, &cfg)
            .into_iter()
            .take(limit.unwrap_or(cfg.result_limit))
            .map(|(i, score)| {
                let doc = &docs[i];
                Hit {
                    path: doc.path,
                    score,
                    authority_rank: doc.authority,
                    title: &doc.title,
                    spans: spans::find(doc, &lookup, tokens.len(), &cfg),
                }
            })
            .collect();
        let unmatched: Vec<_> = tokens
            .iter()
            .zip(&weights)
            .filter_map(|(token, weight)| weight.is_none().then_some(token))
            .collect();
        let elapsed_ms = (started.elapsed().as_nanos() + 500_000) / 1_000_000;
        Ok(json!({
            "terms": terms, "query_tokens": tokens, "unmatched_tokens": unmatched,
            "results": results, "stale": stale, "missing_cards": missing, "invalid_cards": invalid,
            "corpus": docs.len(), "index_rebuilt": loaded.rebuilt, "index_cache_reset": loaded.reset,
            "elapsed_ms": elapsed_ms as u64,
        }))
    }
}
