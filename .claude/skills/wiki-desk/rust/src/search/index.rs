use super::{tokenize, Document, SearchConfig};
use crate::markdown::Line;
use crate::shelf::{is_digest, utf16_cmp, Result};
use crate::{entries, json, Object};
use agent_runtime_support::serde_json::{self, Value};
use std::collections::HashMap;

const FORMAT: u64 = 1;
pub(super) const FIELDS: [&str; 4] = ["title", "heading", "meta", "body"];

#[derive(Default)]
struct Frequencies {
    counts: Object,
    len: f64,
}

impl Frequencies {
    fn add(&mut self, text: &str) {
        let normalized = tokenize::normalize(text);
        for token in tokenize::tokens(&normalized) {
            let count = self
                .counts
                .entry(token.to_owned())
                .or_insert(Value::from(0));
            *count = Value::from(count.as_u64().unwrap() + 1);
            self.len += 1.0;
        }
    }
}

struct CachedText {
    hash: String,
    heading: Frequencies,
    body: Frequencies,
}

impl CachedText {
    fn index(doc: &Document<'_>) -> Self {
        let mut heading = Frequencies::default();
        let mut body = Frequencies::default();
        for (line, kind) in doc.markdown.scan() {
            match kind {
                Line::Heading(h) => heading.add(h.title()),
                _ => body.add(doc.markdown.lines[line - 1]),
            }
        }
        Self {
            hash: doc.hash.to_owned(),
            heading,
            body,
        }
    }

    fn serialize(self, path: &str) -> Value {
        serde_json::json!({
            "p": path, "h": self.hash,
            "l": [self.heading.len, self.body.len],
            "t": [self.heading.counts, self.body.counts],
        })
    }
}

#[derive(Default)]
pub(super) struct Index {
    lengths: Vec<[f64; 4]>,
    averages: [f64; 4],
    postings: HashMap<String, Vec<(usize, [f64; 4])>>,
}

pub(super) struct LoadedIndex {
    pub index: Index,
    pub rebuilt: usize,
    pub reset: Option<String>,
    pub replacement: Option<String>,
}

pub(super) fn load(cached: Option<&[u8]>, docs: &[Document<'_>]) -> LoadedIndex {
    let (mut cache, reset) = match cached.map(read_cache).transpose() {
        Ok(cache) => (cache.unwrap_or_default(), None),
        Err(reset) => (HashMap::new(), Some(reset)),
    };
    let cache_size = cache.len();
    let mut indexed_text = Vec::with_capacity(docs.len());
    let mut index = Index::default();
    let mut rebuilt = 0;
    for (doc_no, doc) in docs.iter().enumerate() {
        let text = cache
            .remove(doc.path)
            .filter(|entry| entry.hash == doc.hash)
            .unwrap_or_else(|| {
                rebuilt += 1;
                CachedText::index(doc)
            });
        let mut title = Frequencies::default();
        let mut meta = Frequencies::default();
        title.add(&doc.title);
        meta.add(&doc.meta);
        let fields = [&title, &text.heading, &meta, &text.body];
        let lengths = fields.map(|field| field.len);
        for (f, field) in fields.into_iter().enumerate() {
            index.averages[f] += lengths[f];
            for (token, count) in &field.counts {
                let postings = index.postings.entry(token.clone()).or_default();
                if postings.last().is_none_or(|(last, _)| *last != doc_no) {
                    postings.push((doc_no, [0.0; 4]));
                }
                postings.last_mut().unwrap().1[f] = count.as_f64().unwrap();
            }
        }
        index.lengths.push(lengths);
        indexed_text.push(text);
    }
    if !docs.is_empty() {
        index
            .averages
            .iter_mut()
            .for_each(|n| *n /= docs.len() as f64);
    }
    let unchanged = cached.is_some() && reset.is_none() && rebuilt == 0 && cache_size == docs.len();
    let replacement = (!unchanged).then(|| {
        let records: Vec<_> = docs
            .iter()
            .zip(indexed_text)
            .map(|(doc, text)| text.serialize(doc.path))
            .collect();
        json(&serde_json::json!({"v": FORMAT, "docs": records}))
    });
    LoadedIndex {
        index,
        rebuilt,
        reset,
        replacement,
    }
}

impl Index {
    pub(super) fn weights(&self, tokens: &[String]) -> Vec<Option<f64>> {
        tokens
            .iter()
            .map(|token| {
                let frequency = self.postings.get(token)?.len();
                Some(super::idf::weight(self.lengths.len(), frequency))
            })
            .collect()
    }

    pub(super) fn score(
        &self,
        docs: &[Document<'_>],
        terms: &[String],
        weights: &[Option<f64>],
        cfg: &SearchConfig,
    ) -> Vec<(usize, f64)> {
        let mut scores = vec![None; self.lengths.len()];
        for (token, weight) in terms.iter().zip(weights) {
            let Some(weight) = weight else { continue };
            for (doc, tf) in &self.postings[token] {
                let mut score = 0.0;
                for (f, &tf) in tf.iter().enumerate() {
                    if tf != 0.0 {
                        let norm = 1.0 - cfg.b + (cfg.b * self.lengths[*doc][f]) / self.averages[f];
                        score +=
                            cfg.boosts[f] * weight * ((tf * (cfg.k1 + 1.0)) / (tf + cfg.k1 * norm));
                    }
                }
                *scores[*doc].get_or_insert(0.0) += score;
            }
        }
        let mut hits: Vec<_> = scores
            .into_iter()
            .enumerate()
            .filter_map(|(i, score)| Some((i, score? + docs[i].authority * cfg.authority_weight)))
            .collect();
        hits.sort_by(|&(i, a), &(j, b)| {
            b.partial_cmp(&a)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| utf16_cmp(docs[i].path, docs[j].path))
        });
        hits
    }
}

fn nonnegative_int(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| *n >= 0.0 && n.fract() == 0.0)
}

fn read_cache(bytes: &[u8]) -> Result<HashMap<String, CachedText>> {
    let input = String::from_utf8_lossy(bytes);
    let top = crate::parse_json(&input).map_err(|error| format!("캐시 JSON 문법 오류: {error}"))?;
    if !top.is_object() {
        return Err("캐시 최상위가 객체가 아니다".into());
    }
    if top["v"].as_f64() != Some(FORMAT as f64) {
        let version = top.get("v").map_or_else(|| "undefined".to_owned(), json);
        return Err(format!("캐시 포맷 버전 불일치: {version} ≠ {FORMAT}"));
    }
    let docs = top["docs"].as_array().ok_or("캐시 docs가 배열이 아니다")?;
    let mut cache = HashMap::new();
    for (i, doc) in docs.iter().enumerate() {
        let at = format!("캐시 docs[{i}]");
        if !doc.is_object() {
            return Err(format!("{at}: 객체 필요"));
        }
        let path = doc["p"]
            .as_str()
            .ok_or_else(|| format!("{at}.p: 문자열 필요"))?;
        if cache.contains_key(path) {
            return Err(format!("{at}.p: 경로 중복 {path}"));
        }
        let hash = doc["h"]
            .as_str()
            .filter(|h| is_digest(h))
            .ok_or_else(|| format!("{at}.h: 64자리 16진수 필요"))?;
        let tf = |field: &Value| {
            field
                .as_object()
                .filter(|values| values.values().all(|v| nonnegative_int(v).is_some()))
                .cloned()
        };
        let [Some(heading), Some(body)] =
            pair(&doc["t"]).map_or([None, None], |items| items.each_ref().map(tf))
        else {
            return Err(format!("{at}.t: 비음수 정수 tf 객체 2개 필요"));
        };
        let [Some(heading_len), Some(body_len)] =
            pair(&doc["l"]).map_or([None, None], |items| items.each_ref().map(nonnegative_int))
        else {
            return Err(format!("{at}.l: 비음수 정수 2개 필요"));
        };
        let sum = |counts: &Object| {
            entries(counts)
                .into_iter()
                .map(|(_, n)| n.as_f64().unwrap())
                .sum::<f64>()
        };
        if heading_len != sum(&heading) || body_len != sum(&body) {
            return Err(format!("{at}.l: tf 합계와 다르다"));
        }
        cache.insert(
            path.into(),
            CachedText {
                hash: hash.into(),
                heading: Frequencies {
                    counts: heading,
                    len: heading_len,
                },
                body: Frequencies {
                    counts: body,
                    len: body_len,
                },
            },
        );
    }
    Ok(cache)
}

fn pair(value: &Value) -> Option<&[Value; 2]> {
    value.as_array()?.as_slice().try_into().ok()
}
