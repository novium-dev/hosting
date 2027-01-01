use super::{AnalysisFinding, FindingCode, FindingLine, FindingSeverity};
use std::collections::BTreeMap;

const MAX_LINES_PER_FINDING: usize = 3;

const MAX_LINE_LENGTH: usize = 500;

struct Rule {
    code: FindingCode,
    severity: FindingSeverity,
    needles: &'static [&'static str],
}

const RULES: [Rule; 7] = [
    Rule {
        code: FindingCode::OutOfMemory,
        severity: FindingSeverity::Error,
        needles: &[
            "java.lang.outofmemoryerror",
            "cannot allocate memory",
            "std::bad_alloc",
            "out of memory",
        ],
    },
    Rule {
        code: FindingCode::PortInUse,
        severity: FindingSeverity::Error,
        needles: &[
            "address already in use",
            "failed to bind to port",
            "eaddrinuse",
        ],
    },
    Rule {
        code: FindingCode::DiskFull,
        severity: FindingSeverity::Error,
        needles: &["no space left on device", "disk quota exceeded"],
    },
    Rule {
        code: FindingCode::Segfault,
        severity: FindingSeverity::Error,
        needles: &["segmentation fault", "sigsegv", "core dumped"],
    },
    Rule {
        code: FindingCode::JavaVersion,
        severity: FindingSeverity::Error,
        needles: &[
            "unsupportedclassversionerror",
            "has been compiled by a more recent version of the java runtime",
        ],
    },
    Rule {
        code: FindingCode::MissingLibrary,
        severity: FindingSeverity::Error,
        needles: &["error while loading shared libraries"],
    },
    Rule {
        code: FindingCode::PermissionDenied,
        severity: FindingSeverity::Warning,
        needles: &["permission denied", "accessdeniedexception"],
    },
];

pub(super) fn strip_ansi(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(current) = chars.next() {
        if current == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            } else {
                chars.next();
            }
            continue;
        }
        if current != '\r' {
            output.push(current);
        }
    }
    output
}

pub(super) fn tail(text: &str, max_bytes: usize, max_lines: usize) -> &str {
    let mut start = text.len().saturating_sub(max_bytes);
    while !text.is_char_boundary(start) {
        start = start.saturating_add(1);
    }
    let mut window = text.get(start..).unwrap_or_default();
    if start > 0 {
        window = window
            .split_once('\n')
            .map_or(window, |(_partial, rest)| rest);
    }
    match window
        .trim_end_matches('\n')
        .match_indices('\n')
        .rev()
        .nth(max_lines.saturating_sub(1))
    {
        Some((index, _)) => window.get(index.saturating_add(1)..).unwrap_or_default(),
        None => window,
    }
}

pub(super) fn truncate_line(line: &str) -> String {
    if line.len() <= MAX_LINE_LENGTH {
        return line.to_owned();
    }
    let mut end = MAX_LINE_LENGTH;
    while !line.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    format!("{}…", line.get(..end).unwrap_or_default())
}

pub(super) fn scan(text: &str, source: Option<&str>) -> Vec<AnalysisFinding> {
    let mut found: BTreeMap<usize, AnalysisFinding> = BTreeMap::new();

    for (index, line) in text.lines().enumerate() {
        let lower = line.to_lowercase();
        for (rule_index, rule) in RULES.iter().enumerate() {
            if !rule.needles.iter().any(|needle| lower.contains(needle)) {
                continue;
            }
            let finding = found.entry(rule_index).or_insert_with(|| AnalysisFinding {
                code: rule.code,
                severity: rule.severity,
                source: source.map(ToOwned::to_owned),
                title: None,
                solutions: Vec::new(),
                params: BTreeMap::new(),
                lines: Vec::new(),
                count: 0,
            });
            finding.count = finding.count.saturating_add(1);
            if finding.lines.len() < MAX_LINES_PER_FINDING {
                finding.lines.push(FindingLine {
                    number: u32::try_from(index.saturating_add(1)).unwrap_or(u32::MAX),
                    content: truncate_line(line.trim_end()),
                });
            }
        }
    }

    found.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_color_codes() {
        assert_eq!(strip_ansi("\u{1b}[31mred\u{1b}[0m\r\n"), "red\n");
    }

    #[test]
    fn keeps_the_last_lines() {
        assert_eq!(tail("a\nb\nc\nd", 1024, 2), "c\nd");
        assert_eq!(tail("first\nsecond\nthird", 8, 10), "third");
    }

    #[test]
    fn finds_known_problems_once_per_rule() {
        let findings = scan(
            "ok\nException: java.lang.OutOfMemoryError: Java heap space\nOutOfMemoryError again: java.lang.OutOfMemoryError\nFAILED TO BIND TO PORT!",
            None,
        );
        let codes: Vec<_> = findings.iter().map(|finding| finding.code).collect();
        assert_eq!(
            codes,
            vec![FindingCode::OutOfMemory, FindingCode::PortInUse]
        );
        assert_eq!(findings.first().map(|finding| finding.count), Some(2));
        assert_eq!(
            findings
                .first()
                .and_then(|finding| finding.lines.first())
                .map(|line| line.number),
            Some(2)
        );
    }
}
