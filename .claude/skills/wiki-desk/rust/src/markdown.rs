use crate::frontmatter::{locate, Located};
use crate::trim;
use fancy_regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;

#[derive(Clone, Copy)]
pub(crate) struct Heading<'a> {
    level: usize,
    title: &'a str,
}

#[derive(Clone, Copy)]
pub(crate) enum Line<'a> {
    Heading(Heading<'a>),
    Fence,
    Code,
    Blank,
    Text,
}

pub(crate) struct Markdown<'a> {
    pub(crate) lines: Vec<&'a str>,
    pub(crate) body_start: usize,
}

impl<'a> Markdown<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        let mut lines: Vec<_> = text.split('\n').collect();
        let last = lines.len() - 1;
        for line in &mut lines[..last] {
            *line = line.strip_suffix('\r').unwrap_or(line);
        }
        let body_start = match locate(text) {
            Located::Found {
                body_start_line, ..
            } => body_start_line - 1,
            _ => 0,
        };
        Self { lines, body_start }
    }

    pub(crate) fn scan(&self) -> impl Iterator<Item = (usize, Line<'a>)> + '_ {
        static ATX: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"\A {0,3}(#{1,6})(?:[ \t]+([^\r\n\u{2028}\u{2029}]*?))?[ \t]*\z").unwrap()
        });
        static CLOSING: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?:\A|[ \t]+)#+\z").unwrap());
        static FENCE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"\A {0,3}(`{3,}|~{3,})([^\r\n\u{2028}\u{2029}]*)\z").unwrap()
        });
        let mut fence: Option<(u8, usize)> = None;
        self.lines
            .iter()
            .enumerate()
            .skip(self.body_start)
            .map(move |(i, line)| {
                let line = line.strip_suffix('\r').unwrap_or(line);
                let marker = FENCE.captures(line).unwrap().map(|m| {
                    let run = m.get(1).unwrap().as_str();
                    (run.as_bytes()[0], run.len(), m.get(2).unwrap().as_str())
                });
                let kind = match (fence, marker) {
                    (Some((ch, len)), Some((next, width, info)))
                        if ch == next && width >= len && trim(info).is_empty() =>
                    {
                        fence = None;
                        Line::Fence
                    }
                    (Some(_), _) => Line::Code,
                    (None, Some((ch, len, info))) if ch != b'`' || !info.contains('`') => {
                        fence = Some((ch, len));
                        Line::Fence
                    }
                    _ => {
                        if let Some(m) = ATX.captures(line).unwrap() {
                            let title = m.get(2).map_or("", |m| m.as_str());
                            let end = CLOSING
                                .find(title)
                                .unwrap()
                                .map_or(title.len(), |m| m.start());
                            Line::Heading(Heading {
                                level: m[1].len(),
                                title: trim(&title[..end]),
                            })
                        } else if trim(line).is_empty() {
                            Line::Blank
                        } else {
                            Line::Text
                        }
                    }
                };
                (i + 1, kind)
            })
    }

    pub(crate) fn tree(&self) -> Vec<HeadingNode<'a>> {
        let mut roots = Vec::new();
        let mut stack: Vec<HeadingNode<'a>> = Vec::new();
        let mut preamble = false;
        let mut first = true;
        for (line, kind) in self.scan() {
            let Line::Heading(heading) = kind else {
                preamble |= first && !matches!(kind, Line::Blank);
                continue;
            };
            if first && preamble {
                roots.push(HeadingNode::preamble(self.body_start + 1, line - 1));
            }
            first = false;
            while stack
                .last()
                .is_some_and(|parent| parent.level >= heading.level)
            {
                finish_heading(&mut stack, &mut roots, line - 1);
            }
            stack.push(HeadingNode {
                level: heading.level,
                title: heading.title,
                start: line,
                end: 0,
                children: Vec::new(),
            });
        }
        if first && preamble {
            roots.push(HeadingNode::preamble(self.body_start + 1, self.lines.len()));
        }
        while !stack.is_empty() {
            finish_heading(&mut stack, &mut roots, self.lines.len());
        }
        roots
    }
}

impl<'a> Heading<'a> {
    pub(crate) fn title(self) -> &'a str {
        self.title
    }
}

#[derive(Serialize)]
pub struct HeadingNode<'a> {
    level: usize,
    title: &'a str,
    start: usize,
    end: usize,
    children: Vec<Self>,
}

impl HeadingNode<'_> {
    fn preamble(start: usize, end: usize) -> Self {
        Self {
            level: 0,
            title: "",
            start,
            end,
            children: Vec::new(),
        }
    }
}

fn finish_heading<'a>(
    stack: &mut Vec<HeadingNode<'a>>,
    roots: &mut Vec<HeadingNode<'a>>,
    end: usize,
) {
    let mut node = stack.pop().unwrap();
    node.end = end;
    stack
        .last_mut()
        .map_or(roots, |parent| &mut parent.children)
        .push(node);
}

pub(crate) fn heading_path<'a>(mut tree: &[HeadingNode<'a>], line: usize) -> Vec<&'a str> {
    let mut path = Vec::new();
    while let Some(node) = tree
        .iter()
        .find(|node| node.start <= line && line <= node.end)
    {
        if node.level != 0 {
            path.push(node.title);
        }
        tree = &node.children;
    }
    path
}
