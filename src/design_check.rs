//! Lightweight design-document lint for the design/test workflow.

use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub struct DesignCheckOptions {
    pub dir: PathBuf,
    pub json: bool,
}

#[derive(Debug, Serialize)]
struct Finding {
    path: String,
    rule: String,
    message: String,
}

#[derive(Debug, Serialize)]
struct Report {
    checked: usize,
    findings: Vec<Finding>,
}

const ERROR_CODES: &[&str] = &[
    "invite_expired",
    "invalid_invite",
    "duplicate_member",
    "email_mismatch",
    "last_owner",
    "invite_required",
    "csrf_failed",
    "bad_origin",
];

pub fn run(options: DesignCheckOptions) -> Result<()> {
    let mut files = Vec::new();
    collect_markdown(&options.dir, &mut files)?;
    files.sort();
    let mut findings = Vec::new();
    for path in &files {
        check_file(path, &mut findings)?;
    }
    check_status_codes(&files, &mut findings)?;
    let report = Report {
        checked: files.len(),
        findings,
    };
    if options.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else if report.findings.is_empty() {
        println!("Design check: {} file(s), 0 finding(s)", report.checked);
    } else {
        for finding in &report.findings {
            eprintln!("{}: [{}] {}", finding.path, finding.rule, finding.message);
        }
        println!(
            "Design check: {} file(s), {} finding(s)",
            report.checked,
            report.findings.len()
        );
    }
    if !report.findings.is_empty() {
        std::process::exit(1);
    }
    Ok(())
}

fn collect_markdown(dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    if !dir.exists() {
        anyhow::bail!("design directory {} does not exist", dir.display());
    }
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        if path.is_dir() {
            collect_markdown(&path, files)?;
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("md") {
            files.push(path);
        }
    }
    Ok(())
}

fn check_file(path: &Path, findings: &mut Vec<Finding>) -> Result<()> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let label = path.display().to_string();
    if text.trim().is_empty() {
        findings.push(finding(&label, "empty", "document is empty"));
        return Ok(());
    }
    if !text.lines().next().unwrap_or("").starts_with("# ") {
        findings.push(finding(
            &label,
            "title",
            "document must start with a level-1 title",
        ));
    }
    let sections = text.lines().filter(|line| line.starts_with("## ")).count();
    if sections < 2 {
        findings.push(finding(
            &label,
            "sections",
            "document needs at least two level-2 sections",
        ));
    }
    for placeholder in ["TODO", "FIXME", "TBD"] {
        if text.contains(placeholder) {
            findings.push(finding(
                &label,
                "placeholder",
                &format!("unresolved {placeholder} marker"),
            ));
        }
    }
    check_links(path, &text, &label, findings);
    Ok(())
}

fn check_links(path: &Path, text: &str, label: &str, findings: &mut Vec<Finding>) {
    let base = path.parent().unwrap_or(Path::new("."));
    for line in text.lines() {
        let mut rest = line;
        while let Some(start) = rest.find("](") {
            let after = &rest[start + 2..];
            let Some(end) = after.find(')') else {
                break;
            };
            let target = after[..end].trim();
            rest = &after[end + 1..];
            if target.starts_with("http://")
                || target.starts_with("https://")
                || target.starts_with('#')
                || target.is_empty()
            {
                continue;
            }
            let clean = target.split('#').next().unwrap_or(target);
            if !base.join(clean).exists() {
                findings.push(finding(
                    label,
                    "link",
                    &format!("broken relative link: {target}"),
                ));
            }
        }
    }
}

fn check_status_codes(files: &[PathBuf], findings: &mut Vec<Finding>) -> Result<()> {
    let mut seen: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for path in files {
        let text = fs::read_to_string(path)?;
        for line in text.lines() {
            if !ERROR_CODES.iter().any(|code| line.contains(code)) {
                continue;
            }
            for code in ERROR_CODES {
                let Some(index) = line.find(code) else {
                    continue;
                };
                if let Some(status) = nearest_status(line, index, code.len()) {
                    seen.entry(code).or_default().insert(status);
                }
            }
        }
    }
    for (code, statuses) in seen {
        if statuses.len() > 1 {
            findings.push(finding(
                "design/",
                "status",
                &format!(
                    "{} is associated with multiple HTTP statuses: {}",
                    code,
                    statuses.into_iter().collect::<Vec<_>>().join(", ")
                ),
            ));
        }
    }
    Ok(())
}

fn nearest_status(line: &str, index: usize, code_len: usize) -> Option<String> {
    let before = &line[..index];
    let before_start = before.len().saturating_sub(12);
    if let Some(status) = last_status(&before[before_start..]) {
        return Some(status);
    }
    let after = &line[index + code_len..];
    let after_end = after.len().min(12);
    first_status(&after[..after_end])
}

const STATUSES: &[&str] = &["400", "401", "403", "404", "409", "410", "429"];

fn first_status(text: &str) -> Option<String> {
    statuses(text).into_iter().next()
}

fn last_status(text: &str) -> Option<String> {
    statuses(text).into_iter().last()
}

fn statuses(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    for window in chars.windows(3) {
        let value: String = window.iter().collect();
        if STATUSES.contains(&value.as_str()) {
            found.push(value);
        }
    }
    found
}

fn finding(path: &str, rule: &str, message: &str) -> Finding {
    Finding {
        path: path.to_string(),
        rule: rule.to_string(),
        message: message.to_string(),
    }
}
