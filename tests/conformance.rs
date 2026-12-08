use rtgit::matching::{glob_match, globs_intersect, resources_overlap};
use rtgit::model::Resource;
use serde::Deserialize;
use serde_json::Value;
use std::fs;
use std::path::Path;

fn default_true() -> bool {
    true
}

fn kind_for(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .expect("fixture file name");
    if stem.starts_with("project-map") {
        "project-map".to_string()
    } else {
        stem.split('-').next().unwrap().to_string()
    }
}

fn check_dir(dir: &Path, expect_errors: bool) {
    let mut count = 0;
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        count += 1;
        let text = fs::read_to_string(&path).unwrap();
        let value: Value = serde_json::from_str(&text).unwrap();
        let errors = rtgit::schema::validate(&kind_for(&path), &value).unwrap();
        if expect_errors {
            assert!(
                !errors.is_empty(),
                "{} should be rejected, but validated",
                path.display()
            );
        } else {
            assert!(
                errors.is_empty(),
                "{} should validate, but failed: {errors:?}",
                path.display()
            );
        }
    }
    assert!(count > 0, "no fixtures in {}", dir.display());
}

#[test]
fn schema_valid_fixtures_validate() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("conformance/schema/valid");
    check_dir(&dir, false);
}

#[test]
fn schema_invalid_fixtures_are_rejected() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("conformance/schema/invalid");
    check_dir(&dir, true);
}

#[derive(Deserialize)]
struct GlobCase {
    pattern: String,
    path: String,
    #[serde(default = "default_true")]
    case_sensitive: bool,
    expected: bool,
}

#[derive(Deserialize)]
struct IntersectCase {
    a: String,
    b: String,
    #[serde(default = "default_true")]
    case_sensitive: bool,
    expected: bool,
}

#[derive(Deserialize)]
struct OverlapCase {
    a: Resource,
    b: Resource,
    #[serde(default = "default_true")]
    case_sensitive: bool,
    expected: Option<bool>,
}

#[derive(Deserialize)]
struct MatchingCorpus {
    glob_match: Vec<GlobCase>,
    globs_intersect: Vec<IntersectCase>,
    resources_overlap: Vec<OverlapCase>,
}

#[test]
fn matching_corpus() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("conformance/derived/matching.json");
    let corpus: MatchingCorpus = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();

    for case in corpus.glob_match {
        assert_eq!(
            glob_match(&case.pattern, &case.path, case.case_sensitive),
            case.expected,
            "glob_match({:?}, {:?}, {})",
            case.pattern,
            case.path,
            case.case_sensitive
        );
    }
    for case in corpus.globs_intersect {
        assert_eq!(
            globs_intersect(&case.a, &case.b, case.case_sensitive),
            case.expected,
            "globs_intersect({:?}, {:?})",
            case.a,
            case.b
        );
    }
    for case in corpus.resources_overlap {
        assert_eq!(
            resources_overlap(&case.a, &case.b, case.case_sensitive),
            case.expected,
            "resources_overlap({:?}, {:?})",
            case.a,
            case.b
        );
    }
}
