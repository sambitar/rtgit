use crate::model::Resource;
use std::collections::{HashSet, VecDeque};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    Deep,
    Chars(Vec<PatChar>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatChar {
    Lit(char),
    Any,
    Star,
}

pub fn validate_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("path is empty".into());
    }
    if path.starts_with('/') {
        return Err("path must be repository-relative".into());
    }
    if path.ends_with('/') {
        return Err("path must not end with '/'".into());
    }
    if path.contains('\\') {
        return Err("path must use '/' separators".into());
    }
    for segment in path.split('/') {
        if segment.is_empty() {
            return Err("path contains an empty segment".into());
        }
        if segment == "." || segment == ".." {
            return Err("path must not contain '.' or '..' segments".into());
        }
    }
    Ok(())
}

pub fn validate_glob(pattern: &str) -> Result<(), String> {
    parse_glob(pattern).map(|_| ())
}

pub fn parse_glob(pattern: &str) -> Result<Vec<Segment>, String> {
    validate_path(pattern)?;
    let mut segments = Vec::new();
    for raw in pattern.split('/') {
        if raw == "**" {
            segments.push(Segment::Deep);
            continue;
        }
        if raw.contains("**") {
            return Err("'**' must be a whole path segment".into());
        }
        let mut chars = Vec::with_capacity(raw.chars().count());
        for c in raw.chars() {
            match c {
                '*' => chars.push(PatChar::Star),
                '?' => chars.push(PatChar::Any),
                other => chars.push(PatChar::Lit(other)),
            }
        }
        segments.push(Segment::Chars(chars));
    }
    Ok(segments)
}

fn eq_char(a: char, b: char, case_sensitive: bool) -> bool {
    if case_sensitive {
        a == b
    } else {
        a.eq_ignore_ascii_case(&b)
    }
}

fn fold(text: &str, case_sensitive: bool) -> String {
    if case_sensitive {
        text.to_string()
    } else {
        text.to_ascii_lowercase()
    }
}

pub fn path_eq(a: &str, b: &str, case_sensitive: bool) -> bool {
    fold(a, case_sensitive) == fold(b, case_sensitive)
}

fn under(path: &str, dir: &str, case_sensitive: bool) -> bool {
    let path = fold(path, case_sensitive);
    let dir = fold(dir, case_sensitive);
    path == dir || path.starts_with(&format!("{dir}/"))
}

fn match_segment(pattern: &[PatChar], text: &str, case_sensitive: bool) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let mut pi = 0usize;
    let mut ti = 0usize;
    let mut star: Option<usize> = None;
    let mut mark = 0usize;

    while ti < chars.len() {
        if pi < pattern.len() {
            match pattern[pi] {
                PatChar::Star => {
                    star = Some(pi);
                    mark = ti;
                    pi += 1;
                    continue;
                }
                PatChar::Any => {
                    pi += 1;
                    ti += 1;
                    continue;
                }
                PatChar::Lit(c) if eq_char(c, chars[ti], case_sensitive) => {
                    pi += 1;
                    ti += 1;
                    continue;
                }
                PatChar::Lit(_) => {}
            }
        }
        if let Some(star_pos) = star {
            pi = star_pos + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && matches!(pattern[pi], PatChar::Star) {
        pi += 1;
    }
    pi == pattern.len()
}

fn match_segments(segments: &[Segment], path: &[&str], case_sensitive: bool) -> bool {
    fn go(
        segments: &[Segment],
        i: usize,
        path: &[&str],
        j: usize,
        case_sensitive: bool,
        seen: &mut HashSet<(usize, usize)>,
    ) -> bool {
        if !seen.insert((i, j)) {
            return false;
        }
        if i == segments.len() {
            return j == path.len();
        }
        match &segments[i] {
            Segment::Deep => {
                if go(segments, i + 1, path, j, case_sensitive, seen) {
                    return true;
                }
                j < path.len() && go(segments, i, path, j + 1, case_sensitive, seen)
            }
            Segment::Chars(pattern) => {
                j < path.len()
                    && match_segment(pattern, path[j], case_sensitive)
                    && go(segments, i + 1, path, j + 1, case_sensitive, seen)
            }
        }
    }
    go(segments, 0, path, 0, case_sensitive, &mut HashSet::new())
}

pub fn glob_match(pattern: &str, path: &str, case_sensitive: bool) -> bool {
    let Ok(segments) = parse_glob(pattern) else {
        return false;
    };
    let path: Vec<&str> = path.split('/').collect();
    match_segments(&segments, &path, case_sensitive)
}

fn closure(pattern: &[PatChar], states: &[usize]) -> Vec<usize> {
    let mut out: Vec<usize> = states.to_vec();
    let mut i = 0;
    while i < out.len() {
        let state = out[i];
        if state < pattern.len()
            && matches!(pattern[state], PatChar::Star)
            && !out.contains(&(state + 1))
        {
            out.push(state + 1);
        }
        i += 1;
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn step(
    pattern: &[PatChar],
    states: &[usize],
    label: Option<char>,
    case_sensitive: bool,
) -> Vec<usize> {
    let mut next = Vec::new();
    for &state in states {
        if state >= pattern.len() {
            continue;
        }
        let accepted = match (&pattern[state], label) {
            (PatChar::Any, _) => true,
            (PatChar::Star, _) => true,
            (PatChar::Lit(c), Some(x)) => eq_char(*c, x, case_sensitive),
            (PatChar::Lit(_), None) => false,
        };
        if accepted {
            let target = match pattern[state] {
                PatChar::Star => state,
                _ => state + 1,
            };
            next.push(target);
        }
    }
    closure(pattern, &next)
}

pub fn segments_intersect(a: &[PatChar], b: &[PatChar], case_sensitive: bool) -> bool {
    let mut labels: Vec<Option<char>> = vec![None];
    for pattern in [a, b] {
        for c in pattern {
            if let PatChar::Lit(ch) = c {
                labels.push(Some(*ch));
            }
        }
    }
    labels.sort_by_key(|label| label.map(|c| c as u32));
    labels.dedup();

    let start = (closure(a, &[0]), closure(b, &[0]));
    let mut seen: HashSet<(Vec<usize>, Vec<usize>)> = HashSet::new();
    let mut queue: VecDeque<(Vec<usize>, Vec<usize>)> = VecDeque::new();
    seen.insert(start.clone());
    queue.push_back(start);

    while let Some((sa, sb)) = queue.pop_front() {
        if sa.contains(&a.len()) && sb.contains(&b.len()) {
            return true;
        }
        for &label in &labels {
            let na = step(a, &sa, label, case_sensitive);
            let nb = step(b, &sb, label, case_sensitive);
            if na.is_empty() || nb.is_empty() {
                continue;
            }
            if seen.insert((na.clone(), nb.clone())) {
                queue.push_back((na, nb));
            }
        }
    }
    false
}

pub fn globs_intersect(pattern_a: &str, pattern_b: &str, case_sensitive: bool) -> bool {
    let (Ok(a), Ok(b)) = (parse_glob(pattern_a), parse_glob(pattern_b)) else {
        return false;
    };

    fn go(
        a: &[Segment],
        i: usize,
        b: &[Segment],
        j: usize,
        consumed: bool,
        case_sensitive: bool,
        seen: &mut HashSet<(usize, usize, bool)>,
    ) -> bool {
        if !seen.insert((i, j, consumed)) {
            return false;
        }
        if i == a.len() && j == b.len() {
            return consumed;
        }
        if i < a.len()
            && matches!(a[i], Segment::Deep)
            && go(a, i + 1, b, j, consumed, case_sensitive, seen)
        {
            return true;
        }
        if j < b.len()
            && matches!(b[j], Segment::Deep)
            && go(a, i, b, j + 1, consumed, case_sensitive, seen)
        {
            return true;
        }
        if i < a.len() && j < b.len() {
            match (&a[i], &b[j]) {
                (Segment::Deep, Segment::Deep) => {
                    if go(a, i, b, j, true, case_sensitive, seen) {
                        return true;
                    }
                }
                (Segment::Deep, Segment::Chars(_)) => {
                    if go(a, i, b, j + 1, true, case_sensitive, seen) {
                        return true;
                    }
                }
                (Segment::Chars(_), Segment::Deep) => {
                    if go(a, i + 1, b, j, true, case_sensitive, seen) {
                        return true;
                    }
                }
                (Segment::Chars(pa), Segment::Chars(pb)) => {
                    if segments_intersect(pa, pb, case_sensitive)
                        && go(a, i + 1, b, j + 1, true, case_sensitive, seen)
                    {
                        return true;
                    }
                }
            }
        }
        false
    }

    go(&a, 0, &b, 0, false, case_sensitive, &mut HashSet::new())
}

pub fn resources_overlap(a: &Resource, b: &Resource, case_sensitive: bool) -> Option<bool> {
    use Resource::*;
    match (a, b) {
        (File { path: p1 }, File { path: p2 }) => Some(path_eq(p1, p2, case_sensitive)),
        (File { path }, FileGlob { pattern }) | (FileGlob { pattern }, File { path }) => {
            Some(glob_match(pattern, path, case_sensitive))
        }
        (File { path }, Directory { path: dir }) | (Directory { path: dir }, File { path }) => {
            Some(under(path, dir, case_sensitive))
        }
        (Directory { path: d1 }, Directory { path: d2 }) => {
            Some(under(d1, d2, case_sensitive) || under(d2, d1, case_sensitive))
        }
        (Directory { path: dir }, FileGlob { pattern })
        | (FileGlob { pattern }, Directory { path: dir }) => {
            let directory_glob = format!("{dir}/**");
            Some(globs_intersect(pattern, &directory_glob, case_sensitive))
        }
        (FileGlob { pattern: p1 }, FileGlob { pattern: p2 }) => {
            Some(globs_intersect(p1, p2, case_sensitive))
        }
        (Symbol { name: n1 }, Symbol { name: n2 })
        | (Module { name: n1 }, Module { name: n2 })
        | (Interface { name: n1 }, Interface { name: n2 })
        | (Custom { name: n1 }, Custom { name: n2 }) => Some(n1 == n2),
        _ => None,
    }
}

pub fn resource_label(resource: &Resource) -> String {
    match resource {
        Resource::File { path } => format!("file:{path}"),
        Resource::Directory { path } => format!("dir:{path}"),
        Resource::FileGlob { pattern } => format!("glob:{pattern}"),
        Resource::Symbol { name } => format!("symbol:{name}"),
        Resource::Module { name } => format!("module:{name}"),
        Resource::Interface { name } => format!("interface:{name}"),
        Resource::Custom { name } => format!("custom:{name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_validation() {
        assert!(validate_path("src/auth/login.ts").is_ok());
        assert!(validate_path("src/auth").is_ok());
        assert!(validate_path("").is_err());
        assert!(validate_path("/abs").is_err());
        assert!(validate_path("a//b").is_err());
        assert!(validate_path("a/../b").is_err());
        assert!(validate_path("a\\b").is_err());
        assert!(validate_path("a/./b").is_err());
    }

    #[test]
    fn glob_validation() {
        assert!(validate_glob("src/auth/**").is_ok());
        assert!(validate_glob("src/**/x?.rs").is_ok());
        assert!(validate_glob("src/**b").is_err());
        assert!(validate_glob("../src").is_err());
        assert!(validate_glob("/src").is_err());
    }

    #[test]
    fn glob_matching() {
        assert!(glob_match("src/auth/**", "src/auth/login.ts", true));
        assert!(glob_match("src/auth/**", "src/auth", true));
        assert!(!glob_match("src/auth/**", "src/db/login.ts", true));
        assert!(glob_match("**/auth/*.rs", "src/auth/x.rs", true));
        assert!(glob_match("src/**/x.rs", "src/x.rs", true));
        assert!(glob_match("src/**/x.rs", "src/a/b/x.rs", true));
        assert!(!glob_match("src/*.rs", "src/a/b.rs", true));
        assert!(glob_match("src/*.RS", "src/a.rs", false));
        assert!(!glob_match("src/*.RS", "src/a.rs", true));
    }

    #[test]
    fn glob_intersection() {
        assert!(globs_intersect("src/**", "src/auth/*", true));
        assert!(!globs_intersect("src/auth/*.rs", "src/db/*.rs", true));
        assert!(globs_intersect("**", "x", true));
        assert!(globs_intersect("**", "**", true));
        assert!(globs_intersect("a/*", "a/b", true));
        assert!(globs_intersect("a/**/b", "a/b", true));
        assert!(globs_intersect("**/b", "a/**", true));
        assert!(!globs_intersect("a/**", "b/**", true));
    }

    #[test]
    fn resource_overlap() {
        let file = Resource::File {
            path: "src/auth/login.ts".into(),
        };
        let glob = Resource::FileGlob {
            pattern: "src/auth/**".into(),
        };
        let dir = Resource::Directory {
            path: "src/auth".into(),
        };
        let symbol = Resource::Symbol {
            name: "ts:AuthService".into(),
        };
        let other_symbol = Resource::Symbol {
            name: "ts:UserService".into(),
        };
        assert_eq!(resources_overlap(&file, &glob, true), Some(true));
        assert_eq!(resources_overlap(&file, &dir, true), Some(true));
        assert_eq!(resources_overlap(&glob, &dir, true), Some(true));
        assert_eq!(resources_overlap(&glob, &symbol, true), None);
        assert_eq!(resources_overlap(&symbol, &other_symbol, true), Some(false));
        assert_eq!(resources_overlap(&symbol, &symbol, true), Some(true));
    }
}
