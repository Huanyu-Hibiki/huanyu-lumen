//! Repository-level structural guardrails split from [`crate::lib`] to keep
//! every source file under 400 lines.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{Finding, Severity, rel};

const WORKFLOWS_DIR: &str = ".github/workflows";
const TAURI_CONFIG: &str = "src-tauri/tauri.conf.json";
const LUMEN_IR_CARGO: &str = "crates/lumen-ir/Cargo.toml";
const I18N_FILE: &str = "src/i18n.ts";

const FORBIDDEN_IR_PREFIXES: &[&str] = &[
    "lumen-", "windows", "objc2", "core-", "tauri", "wgpu", "ffmpeg",
];
const FORBIDDEN_IR_EXACT: &[&str] = &[
    "tokio",
    "async-std",
    "smol",
    "futures",
    "winapi",
    "cocoa",
    "cpal",
    "ort",
    "ash",
    "winit",
    "raw-window-handle",
];

pub(crate) fn check_ci_npm_lockfile(root: &Path, out: &mut Vec<Finding>) {
    let Ok(entries) = std::fs::read_dir(root.join(WORKFLOWS_DIR)) else {
        return;
    };
    let has_lockfile = root.join("package-lock.json").is_file();
    if has_lockfile {
        return;
    }
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e == "yml" || e == "yaml")
        })
        .collect();
    paths.sort();

    for path in paths {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if workflow_requires_npm_lockfile(&text) {
            out.push(Finding {
                severity: Severity::Error,
                rule: "ci-npm-lockfile",
                path: rel(root, &path),
                message: "workflow uses `cache: npm` or `npm ci` without package-lock.json; run `npm install --package-lock-only` and commit it".into(),
            });
        }
    }
}

fn workflow_requires_npm_lockfile(text: &str) -> bool {
    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let code = trimmed.split(" #").next().unwrap_or(trimmed).trim();
        if let Some(rest) = code.strip_prefix("cache:") {
            let val = rest.trim().trim_matches(|c| c == '"' || c == '\'');
            if val == "npm" {
                return true;
            }
        }
        if contains_npm_ci(code) {
            return true;
        }
    }
    false
}

fn contains_npm_ci(line: &str) -> bool {
    let mut search = line;
    while let Some(pos) = search.find("npm ci") {
        let before_ok = search[..pos]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != '-');
        let after = &search[pos + "npm ci".len()..];
        let after_ok = after
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != '-');
        if before_ok && after_ok {
            return true;
        }
        search = &search[pos + 1..];
    }
    false
}

pub(crate) fn check_tauri_bundle_paths(root: &Path, out: &mut Vec<Finding>) {
    let conf_path = root.join(TAURI_CONFIG);
    let Ok(text) = std::fs::read_to_string(&conf_path) else {
        return;
    };
    let parsed: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(err) => {
            out.push(Finding {
                severity: Severity::Error,
                rule: "tauri-bundle-paths",
                path: PathBuf::from(TAURI_CONFIG),
                message: format!("invalid JSON: {err}"),
            });
            return;
        }
    };
    let Some(bundle) = parsed.get("bundle").and_then(Value::as_object) else {
        return;
    };
    if bundle.get("active").and_then(Value::as_bool) != Some(true) {
        return;
    }

    let base = root.join("src-tauri");
    let mut to_check: Vec<(&str, &str)> = Vec::new();
    if let Some(license) = bundle.get("licenseFile").and_then(Value::as_str) {
        to_check.push(("bundle.licenseFile", license));
    }
    if let Some(icons) = bundle.get("icon").and_then(Value::as_array) {
        for icon in icons {
            if let Some(s) = icon.as_str() {
                to_check.push(("bundle.icon", s));
            }
        }
    }
    match bundle.get("resources") {
        Some(Value::Object(map)) => {
            for key in map.keys() {
                to_check.push(("bundle.resources", key.as_str()));
            }
        }
        Some(Value::Array(items)) => {
            for item in items {
                if let Some(s) = item.as_str() {
                    to_check.push(("bundle.resources", s));
                }
            }
        }
        _ => {}
    }

    for (field, raw_rel) in to_check {
        if raw_rel.contains('*') {
            continue;
        }
        let target = base.join(raw_rel);
        if !target.exists() {
            out.push(Finding {
                severity: Severity::Error,
                rule: "tauri-bundle-paths",
                path: PathBuf::from(TAURI_CONFIG),
                message: format!("{field} path `{raw_rel}` does not exist on disk"),
            });
        }
    }
}

pub(crate) fn check_lumen_ir_pure_deps(root: &Path, out: &mut Vec<Finding>) {
    let cargo_path = root.join(LUMEN_IR_CARGO);
    let Ok(text) = std::fs::read_to_string(&cargo_path) else {
        return;
    };
    let mut section = String::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(header) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = header.trim().to_owned();
            if let Some(dep_name) = subtable_dep_name(&section) {
                report_if_forbidden_ir_dep(dep_name, idx + 1, out);
            }
            continue;
        }
        if !is_runtime_deps_section(&section) {
            continue;
        }
        let Some((key, _)) = line.split_once('=') else {
            continue;
        };
        let dep_name = key.trim().trim_matches(|c| c == '"' || c == '\'');
        report_if_forbidden_ir_dep(dep_name, idx + 1, out);
    }
}

fn is_runtime_deps_section(section: &str) -> bool {
    section == "dependencies"
        || (section.starts_with("target.") && section.ends_with(".dependencies"))
}

fn subtable_dep_name(section: &str) -> Option<&str> {
    if let Some(rest) = section.strip_prefix("dependencies.") {
        return rest.split('.').next();
    }
    if section.starts_with("target.") {
        if let Some(idx) = section.find(".dependencies.") {
            let rest = &section[idx + ".dependencies.".len()..];
            return rest.split('.').next();
        }
    }
    None
}

fn is_forbidden_ir_dep(name: &str) -> bool {
    FORBIDDEN_IR_EXACT.contains(&name) || FORBIDDEN_IR_PREFIXES.iter().any(|p| name.starts_with(p))
}

fn report_if_forbidden_ir_dep(dep: &str, line_no: usize, out: &mut Vec<Finding>) {
    if is_forbidden_ir_dep(dep) {
        out.push(Finding {
            severity: Severity::Error,
            rule: "lumen-ir-pure-deps",
            path: PathBuf::from(LUMEN_IR_CARGO),
            message: format!(
                "line {line_no}: runtime dependency `{dep}` violates lumen-ir purity (zero OS/GPU/async/reverse deps; see docs/CODING_STANDARDS.md & ADR-0002)"
            ),
        });
    }
}

pub(crate) fn check_i18n_key_parity(root: &Path, out: &mut Vec<Finding>) {
    let i18n_path = root.join(I18N_FILE);
    let Ok(text) = std::fs::read_to_string(&i18n_path) else {
        return;
    };
    let zh = extract_locale_block(&text, "zh-CN");
    let en = extract_locale_block(&text, "en");

    let (Some(zh_body), Some(en_body)) = (zh, en) else {
        if zh.is_none() {
            out.push(i18n_error("missing `\"zh-CN\"` locale block".into()));
        }
        if en.is_none() {
            out.push(i18n_error("missing `en` locale block".into()));
        }
        return;
    };

    let zh_keys = parse_locale_entries("zh-CN", zh_body, out);
    let en_keys = parse_locale_entries("en", en_body, out);

    for key in zh_keys.difference(&en_keys) {
        out.push(i18n_error(format!(
            "key `{key}` exists in `zh-CN` but is missing in `en`"
        )));
    }
    for key in en_keys.difference(&zh_keys) {
        out.push(i18n_error(format!(
            "key `{key}` exists in `en` but is missing in `zh-CN`"
        )));
    }
}

fn i18n_error(message: String) -> Finding {
    Finding {
        severity: Severity::Error,
        rule: "i18n-key-parity",
        path: PathBuf::from(I18N_FILE),
        message,
    }
}

fn extract_locale_block<'a>(text: &'a str, locale: &str) -> Option<&'a str> {
    let quoted = format!("\"{locale}\":");
    let single = format!("'{locale}':");
    let bare = format!("{locale}:");
    let bytes = text.as_bytes();
    let mut i = 0_usize;
    while i < bytes.len() {
        let slice = &text[i..];
        let matched = [quoted.as_str(), single.as_str(), bare.as_str()]
            .into_iter()
            .find(|pat| {
                slice.starts_with(pat)
                    && (i == 0
                        || matches!(bytes[i - 1], b' ' | b'\t' | b'\n' | b'\r' | b'{' | b','))
            });
        if let Some(pat) = matched {
            let after_colon = i + pat.len();
            let rel_open = text[after_colon..].find('{')?;
            let open_idx = after_colon + rel_open;
            let close_idx = find_matching_brace(text, open_idx)?;
            return Some(&text[open_idx + 1..close_idx]);
        }
        let ch_len = slice.chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }
    None
}

fn find_matching_brace(text: &str, open_idx: usize) -> Option<usize> {
    let mut depth = 0_usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (offset, ch) in text[open_idx..].char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open_idx + offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_locale_entries(locale: &str, body: &str, out: &mut Vec<Finding>) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for raw in body.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        let Some((raw_key, raw_val)) = trimmed.split_once(':') else {
            continue;
        };
        let key = raw_key.trim().trim_matches(|c| c == '"' || c == '\'');
        if key.is_empty() {
            continue;
        }
        if !keys.insert(key.to_owned()) {
            out.push(i18n_error(format!(
                "duplicate key `{key}` in `{locale}` block"
            )));
        }
        let val = raw_val.trim().trim_end_matches(',').trim();
        if val == "\"\"" || val == "''" {
            out.push(i18n_error(format!(
                "empty value for key `{key}` in `{locale}` block"
            )));
        }
    }
    keys
}
