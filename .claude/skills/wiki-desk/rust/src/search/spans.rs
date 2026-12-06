use super::{tokenize, Document, SearchConfig};
use crate::markdown::{heading_path, Line, Markdown};
use serde::Serialize;
use std::collections::HashMap;

type Weights<'a> = HashMap<&'a str, (usize, f64)>;

#[derive(Clone, Copy)]
struct Block {
    start: usize,
    end: usize,
}

#[derive(Clone, Copy)]
struct Window {
    start: usize,
    end: usize,
    score: f64,
}

#[derive(Serialize)]
pub(super) struct Span<'a> {
    r#ref: String,
    heading_path: Vec<&'a str>,
    start: usize,
    end: usize,
}

fn blocks(markdown: &Markdown<'_>) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut current: Option<Block> = None;
    let mut in_fence = false;
    let mut heading_only = false;
    let flush =
        |blocks: &mut Vec<Block>, current: &mut Option<Block>| blocks.extend(current.take());
    for (line, kind) in markdown.scan() {
        match kind {
            Line::Fence if in_fence => {
                current.as_mut().unwrap().end = line;
                in_fence = false;
                flush(&mut blocks, &mut current);
                continue;
            }
            Line::Heading(_) => {
                flush(&mut blocks, &mut current);
                current = Some(Block {
                    start: line,
                    end: line,
                });
                heading_only = true;
                continue;
            }
            Line::Blank => {
                if !heading_only {
                    flush(&mut blocks, &mut current);
                }
                continue;
            }
            Line::Fence => {
                if !heading_only {
                    flush(&mut blocks, &mut current);
                }
                in_fence = true;
            }
            _ => {}
        }
        current
            .get_or_insert(Block {
                start: line,
                end: line,
            })
            .end = line;
        heading_only = false;
    }
    flush(&mut blocks, &mut current);
    blocks
}

fn line_hits(line: &str, weights: &Weights<'_>) -> Vec<(usize, f64)> {
    let normalized = tokenize::normalize(line);
    if !weights.keys().any(|term| normalized.contains(term)) {
        return Vec::new();
    }
    tokenize::tokens(&normalized)
        .filter_map(|token| weights.get(token).copied())
        .collect()
}

fn best_window(
    block: Block,
    lines: &[&str],
    weights: &Weights<'_>,
    token_count: usize,
    cfg: &SearchConfig,
) -> Option<Window> {
    let hits: Vec<_> = lines[block.start - 1..block.end]
        .iter()
        .map(|line| line_hits(line, weights))
        .collect();
    if hits.iter().all(Vec::is_empty) {
        return None;
    }
    let width = hits.len().min(cfg.span_max_lines);
    let mut counts = vec![None; token_count];
    // Preserve first insertion even if a token's count drops to zero as the window slides.
    let mut seen = Vec::new();
    let add = |line: &[(usize, f64)], delta, counts: &mut [Option<f64>], seen: &mut Vec<_>| {
        for &(i, weight) in line {
            *counts[i].get_or_insert_with(|| {
                seen.push((i, weight));
                0.0
            }) += delta;
        }
    };
    for line in &hits[..width] {
        add(line, 1.0, &mut counts, &mut seen);
    }
    let score = |seen: &[(usize, f64)], counts: &[Option<f64>]| -> f64 {
        seen.iter()
            .filter_map(|&(i, weight)| {
                let tf = counts[i].unwrap();
                (tf > 0.0).then(|| weight * ((tf * (cfg.k1 + 1.0)) / (tf + cfg.k1)))
            })
            .fold(0.0, |sum, score| sum + score)
    };
    let mut best = Window {
        start: block.start,
        end: block.start + width - 1,
        score: score(&seen, &counts),
    };
    for offset in 1..=hits.len() - width {
        add(&hits[offset - 1], -1.0, &mut counts, &mut seen);
        add(&hits[offset + width - 1], 1.0, &mut counts, &mut seen);
        let score = score(&seen, &counts);
        if score > best.score {
            best = Window {
                start: block.start + offset,
                end: block.start + offset + width - 1,
                score,
            };
        }
    }
    (best.score > 0.0).then_some(best)
}

pub(super) fn find<'a>(
    doc: &Document<'a>,
    weights: &Weights<'_>,
    token_count: usize,
    cfg: &SearchConfig,
) -> Vec<Span<'a>> {
    let tree = doc.markdown.tree();
    let mut candidates: Vec<_> = blocks(&doc.markdown)
        .into_iter()
        .filter_map(|block| best_window(block, &doc.markdown.lines, weights, token_count, cfg))
        .collect();
    candidates.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| (a.end - a.start).cmp(&(b.end - b.start)))
            .then_with(|| a.start.cmp(&b.start))
    });
    candidates
        .into_iter()
        .take(cfg.spans_per_result)
        .map(|window| Span {
            r#ref: format!("{}:{}-{}", doc.path, window.start, window.end),
            heading_path: heading_path(&tree, window.start),
            start: window.start,
            end: window.end,
        })
        .collect()
}
