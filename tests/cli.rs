use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

fn rtgit() -> Command {
    Command::new(env!("CARGO_BIN_EXE_rtgit"))
}

fn git(dir: &Path, args: &[&str]) -> Output {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("running git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn git_repo() -> TempDir {
    let dir = TempDir::new().expect("temp dir");
    git(dir.path(), &["init", "-q", "-b", "main"]);
    git(dir.path(), &["config", "user.name", "Test User"]);
    git(dir.path(), &["config", "user.email", "test@example.com"]);
    dir
}

fn ssh_keypair(dir: &Path) -> (PathBuf, PathBuf) {
    let path = dir.join("test_key");
    let output = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(&path)
        .output()
        .expect("running ssh-keygen");
    assert!(
        output.status.success(),
        "ssh-keygen failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let public = path.with_extension("pub");
    (path, public)
}

fn ssh_key(dir: &Path) -> PathBuf {
    ssh_keypair(dir).1
}

fn configure_signing(repo: &Path, public_key: &Path) {
    git(repo, &["config", "gpg.format", "ssh"]);
    git(
        repo,
        &["config", "user.signingkey", public_key.to_str().unwrap()],
    );
}

fn run_init(repo: &Path, key: &Path) -> Output {
    rtgit()
        .current_dir(repo)
        .args(["init", "--no-relay", "--name", "Tester", "--key"])
        .arg(key)
        .output()
        .expect("running rtgit init")
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).expect("reading json")).expect("parsing json")
}

fn ids(repo: &Path) -> (String, String) {
    let config = read_json(&repo.join(".rtgit/config.json"));
    let registry = read_json(&repo.join(".rtgit/registry.json"));
    (
        config["repository_id"].as_str().unwrap().to_string(),
        registry["participants"][0]["participant_id"]
            .as_str()
            .unwrap()
            .to_string(),
    )
}

fn start_session(repo: &Path, participant_id: &str) -> String {
    let output = rtgit()
        .current_dir(repo)
        .args(["session", "start", "--as", participant_id])
        .output()
        .expect("running rtgit session start");
    assert!(
        output.status.success(),
        "session start failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .find(|token| token.starts_with("ses_"))
        .expect("session id in output")
        .to_string()
}

fn stop_session(repo: &Path, session_id: &str, participant_id: &str) {
    let output = rtgit()
        .current_dir(repo)
        .args(["session", "stop", session_id, "--as", participant_id])
        .output()
        .expect("running rtgit session stop");
    assert!(
        output.status.success(),
        "session stop failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn contract_new(repo: &Path, participant_id: &str, title: &str, extra: &[&str]) -> Output {
    let mut command = rtgit();
    command.current_dir(repo).args([
        "contract",
        "new",
        "--title",
        title,
        "--description",
        "D",
        "--objective",
        "O",
        "--claim",
        "exclusive:file_glob:src/**",
        "--as",
        participant_id,
    ]);
    command.args(extra);
    command.output().expect("running rtgit contract new")
}

fn contract(
    contract_id: &str,
    repository_id: &str,
    participant_id: &str,
    claim_id: &str,
    pattern: &str,
) -> Value {
    json!({
        "protocol": "rtgit/1",
        "contract_id": contract_id,
        "repository_id": repository_id,
        "created_by": participant_id,
        "assignees": [participant_id],
        "intent": {
            "title": "Test contract",
            "description": "Testing",
            "objective": "Testing"
        },
        "scope": {
            "claims": [{
                "claim_id": claim_id,
                "resource": { "type": "file_glob", "pattern": pattern },
                "mode": "exclusive",
                "purpose": "Test claim"
            }]
        },
        "dependencies": [],
        "constraints": {
            "allow_create": true,
            "allow_delete": false,
            "allow_api_breaking_changes": false
        },
        "completion": { "expected_outputs": [], "evidence": [] },
        "status": "accepted",
        "verification": null,
        "superseded_by": null
    })
}

fn write_contract(repo: &Path, contract: &Value) {
    let id = contract["contract_id"].as_str().unwrap();
    let path = repo.join(".rtgit/contracts").join(format!("{id}.json"));
    fs::write(path, serde_json::to_string_pretty(contract).unwrap()).unwrap();
}

fn commit_all(repo: &Path, message: &str) -> String {
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", message]);
    let output = git(repo, &["rev-parse", "HEAD"]);
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn commit_all_signed(repo: &Path, message: &str) -> String {
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-S", "-m", message]);
    let output = git(repo, &["rev-parse", "HEAD"]);
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

#[test]
fn init_then_validate() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let key = ssh_key(keys.path());

    let output = run_init(repo.path(), &key);
    assert!(
        output.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(repo.path().join(".rtgit/config.json").is_file());
    assert!(repo.path().join(".rtgit/registry.json").is_file());
    assert!(repo.path().join(".rtgit/project-map.json").is_file());

    let output = rtgit()
        .current_dir(repo.path())
        .arg("validate")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "validate failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let output = rtgit()
        .current_dir(repo.path())
        .arg("schema-check")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "schema-check failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn validate_rejects_path_traversal() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let key = ssh_key(keys.path());
    assert!(run_init(repo.path(), &key).status.success());

    let (repository_id, participant_id) = ids(repo.path());
    let bad = contract(
        "ctr_01JBXB4H6N8P0R2T4V6X8Z0A2C",
        &repository_id,
        &participant_id,
        "clm_01JBXB5J7Q9S1V3W5Y7A9C1E3G",
        "../outside/**",
    );
    write_contract(repo.path(), &bad);

    let output = rtgit()
        .current_dir(repo.path())
        .arg("validate")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("invalid glob"), "stderr: {stderr}");
}

#[test]
fn check_reports_overlapping_exclusive_claims() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let key = ssh_key(keys.path());
    assert!(run_init(repo.path(), &key).status.success());

    let (repository_id, participant_id) = ids(repo.path());
    write_contract(
        repo.path(),
        &contract(
            "ctr_01JBXB4H6N8P0R2T4V6X8Z0A2C",
            &repository_id,
            &participant_id,
            "clm_01JBXB5J7Q9S1V3W5Y7A9C1E3G",
            "src/auth/**",
        ),
    );
    write_contract(
        repo.path(),
        &contract(
            "ctr_01JBXB4H6N8P0R2T4V6X8Z0A2D",
            &repository_id,
            &participant_id,
            "clm_01JBXB5J7Q9S1V3W5Y7A9C1E3H",
            "src/auth/login.ts",
        ),
    );

    let output = rtgit()
        .current_dir(repo.path())
        .args(["check", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        report["conflicts"].as_array().unwrap().len(),
        1,
        "report: {report}"
    );
    assert_eq!(report["contracts"][0]["effective_status"], "accepted");

    let output = rtgit()
        .current_dir(repo.path())
        .args(["check", "--fail-on-conflict"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn verification_goes_stale_after_contract_edit() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, key) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &key).status.success());
    configure_signing(repo.path(), &key);
    let (repository_id, participant_id) = ids(repo.path());
    let init_commit = commit_all_signed(repo.path(), "Initialize RTGit");

    let reviewer_keys = TempDir::new().unwrap();
    let (_, reviewer_pub) = ssh_keypair(reviewer_keys.path());
    let reviewer_id = "prt_01JBX9A2Q4W6E8R0T2Y4V6J8P1";
    let mut registry = read_json(&repo.path().join(".rtgit/registry.json"));
    registry["participants"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "participant_id": reviewer_id,
            "type": "human",
            "name": "Reviewer",
            "keys": [{
                "algorithm": "ssh",
                "key": fs::read_to_string(&reviewer_pub).unwrap().trim(),
                "fingerprint": rtgit::keys::ssh_fingerprint(&reviewer_pub).unwrap()
            }],
            "capabilities": ["contract.verify"],
            "trust": "trusted",
            "status": "active",
            "confirmed": false,
            "enrolled_by": participant_id.clone()
        }));
    fs::write(
        repo.path().join(".rtgit/registry.json"),
        serde_json::to_string_pretty(&registry).unwrap() + "\n",
    )
    .unwrap();
    commit_all_signed(repo.path(), "Enroll reviewer");
    registry["participants"]
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap()["confirmed"] = json!(true);
    fs::write(
        repo.path().join(".rtgit/registry.json"),
        serde_json::to_string_pretty(&registry).unwrap() + "\n",
    )
    .unwrap();
    configure_signing(repo.path(), &reviewer_pub);
    commit_all_signed(repo.path(), "Confirm reviewer");
    configure_signing(repo.path(), &key);

    let contract_id = "ctr_01JBXB4H6N8P0R2T4V6X8Z0A2C";
    let mut value = contract(
        contract_id,
        &repository_id,
        &participant_id,
        "clm_01JBXB5J7Q9S1V3W5Y7A9C1E3G",
        "src/auth/**",
    );
    value["status"] = json!("proposed");
    write_contract(repo.path(), &value);
    commit_all_signed(repo.path(), "Propose contract");

    value["status"] = json!("accepted");
    write_contract(repo.path(), &value);
    commit_all_signed(repo.path(), "Accept contract");

    value["status"] = json!("active");
    write_contract(repo.path(), &value);
    commit_all_signed(repo.path(), "Activate contract");

    value["status"] = json!("completed");
    value["completion"]["evidence"] = json!([{ "kind": "commit", "ref": init_commit }]);
    write_contract(repo.path(), &value);
    let completed_commit = commit_all_signed(repo.path(), "Complete contract");

    value["status"] = json!("verified");
    value["verification"] = json!({
        "verified_commit": completed_commit,
        "verified_by": reviewer_id,
        "method": "review"
    });
    write_contract(repo.path(), &value);
    configure_signing(repo.path(), &reviewer_pub);
    commit_all_signed(repo.path(), "Verify contract");
    configure_signing(repo.path(), &key);

    let output = rtgit()
        .current_dir(repo.path())
        .args(["check", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["contracts"][0]["effective_status"], "verified");
    assert_eq!(report["contracts"][0]["verification_stale"], false);

    value["intent"]["title"] = json!("Edited after verification");
    write_contract(repo.path(), &value);

    let output = rtgit()
        .current_dir(repo.path())
        .args(["check", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["contracts"][0]["effective_status"], "completed");
    assert_eq!(report["contracts"][0]["verification_stale"], true);
    let reason = report["contracts"][0]["stale_reason"]
        .as_str()
        .unwrap_or_default();
    assert!(reason.contains("changed"), "reason: {reason}");
}

#[test]
fn check_evaluates_contract_status_dependency() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let key = ssh_key(keys.path());
    assert!(run_init(repo.path(), &key).status.success());

    let (repository_id, participant_id) = ids(repo.path());
    let provider_id = "ctr_01JBXB4H6N8P0R2T4V6X8Z0A2C";
    write_contract(
        repo.path(),
        &contract(
            provider_id,
            &repository_id,
            &participant_id,
            "clm_01JBXB5J7Q9S1V3W5Y7A9C1E3G",
            "src/auth/**",
        ),
    );

    let mut consumer = contract(
        "ctr_01JBXB4H6N8P0R2T4V6X8Z0A2D",
        &repository_id,
        &participant_id,
        "clm_01JBXB5J7Q9S1V3W5Y7A9C1E3H",
        "src/session/**",
    );
    consumer["dependencies"] = json!([{
        "dependency_id": "dep_01JBXC6K8R0T2V4X6Z8B0D2F4H",
        "type": "contract",
        "target": provider_id,
        "condition": { "op": "status_is", "value": "accepted" },
        "on_change": "notify"
    }]);
    write_contract(repo.path(), &consumer);

    let output = rtgit()
        .current_dir(repo.path())
        .args(["check", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["conflicts"].as_array().unwrap().len(), 0);
    assert_eq!(report["dependencies"][0]["state"], "satisfied");
}

fn sole_contract_id(repo: &Path) -> String {
    let dir = repo.join(".rtgit/contracts");
    let mut ids: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json"))
        .map(|path| path.file_stem().unwrap().to_string_lossy().to_string())
        .collect();
    ids.sort();
    assert_eq!(ids.len(), 1, "expected one contract, found {ids:?}");
    ids.remove(0)
}

#[test]
fn contract_lifecycle_with_signed_commits_and_guard() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    let init_commit = commit_all(repo.path(), "Initialize RTGit");

    let (repository_id, participant_id) = ids(repo.path());
    start_session(repo.path(), &participant_id);
    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "new",
            "--title",
            "Refresh tokens",
            "--description",
            "Add rotation",
            "--objective",
            "Secure auth",
            "--claim",
            "exclusive:file_glob:src/auth/**",
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "contract new failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let contract_id = sole_contract_id(repo.path());
    let contract_path = repo
        .path()
        .join(".rtgit/contracts")
        .join(format!("{contract_id}.json"));
    let stored = read_json(&contract_path);
    assert_eq!(stored["status"], "proposed");
    assert_eq!(stored["created_by"], participant_id.as_str());
    assert_eq!(stored["repository_id"], repository_id.as_str());

    let subject = git(repo.path(), &["log", "-1", "--format=%s"]);
    assert!(
        String::from_utf8_lossy(&subject.stdout).contains("create contract"),
        "unexpected commit subject"
    );
    let raw_commit = git(repo.path(), &["cat-file", "-p", "HEAD"]);
    assert!(
        String::from_utf8_lossy(&raw_commit.stdout).contains("gpgsig"),
        "contract commit was not signed"
    );

    let mut registry = read_json(&repo.path().join(".rtgit/registry.json"));
    registry["participants"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "participant_id": "prt_01JBX9A2Q4W6E8R0T2Y4V6J8P9",
            "type": "ai",
            "name": "Restricted",
            "keys": [{
                "algorithm": "ssh",
                "key": "ssh-ed25519 AAAA",
                "fingerprint": "SHA256:placeholder"
            }],
            "capabilities": ["code.write"],
            "trust": "restricted",
            "status": "active",
            "confirmed": true,
            "enrolled_by": participant_id.clone()
        }));
    fs::write(
        repo.path().join(".rtgit/registry.json"),
        serde_json::to_string_pretty(&registry).unwrap() + "\n",
    )
    .unwrap();
    commit_all(repo.path(), "Add restricted participant");

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "transition",
            contract_id.as_str(),
            "accepted",
            "--as",
            "prt_01JBX9A2Q4W6E8R0T2Y4V6J8P9",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not permitted"));

    for status in ["accepted", "active"] {
        let output = rtgit()
            .current_dir(repo.path())
            .args([
                "contract",
                "transition",
                contract_id.as_str(),
                status,
                "--as",
                participant_id.as_str(),
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "transition to {status} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let mut updated = read_json(&contract_path);
    updated["completion"]["evidence"] = json!([{ "kind": "commit", "ref": init_commit }]);
    let update_file = keys.path().join("updated.json");
    fs::write(
        &update_file,
        serde_json::to_string_pretty(&updated).unwrap(),
    )
    .unwrap();

    let output = rtgit()
        .current_dir(repo.path())
        .args(["contract", "update", contract_id.as_str(), "--file"])
        .arg(&update_file)
        .args(["--as", participant_id.as_str()])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "contract update failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "transition",
            contract_id.as_str(),
            "completed",
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "complete failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    // Completer cannot verify their own contract when self_verify is false.
    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "verify",
            contract_id.as_str(),
            "--method",
            "review",
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("completed this contract"),
        "expected self-verify rejection, got: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    // Enroll and confirm a second reviewer participant to verify.
    let reviewer_keys = TempDir::new().unwrap();
    let (_, reviewer_pub) = ssh_keypair(reviewer_keys.path());
    let reviewer_id = "prt_01JBX9A2Q4W6E8R0T2Y4V6J8P2";
    let mut registry = read_json(&repo.path().join(".rtgit/registry.json"));
    registry["participants"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "participant_id": reviewer_id,
            "type": "human",
            "name": "Reviewer",
            "keys": [{
                "algorithm": "ssh",
                "key": fs::read_to_string(&reviewer_pub).unwrap().trim(),
                "fingerprint": rtgit::keys::ssh_fingerprint(&reviewer_pub).unwrap()
            }],
            "capabilities": ["contract.verify"],
            "trust": "trusted",
            "status": "active",
            "confirmed": false,
            "enrolled_by": participant_id.clone()
        }));
    fs::write(
        repo.path().join(".rtgit/registry.json"),
        serde_json::to_string_pretty(&registry).unwrap() + "\n",
    )
    .unwrap();
    commit_all_signed(repo.path(), "Enroll reviewer");
    registry["participants"]
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap()["confirmed"] = json!(true);
    fs::write(
        repo.path().join(".rtgit/registry.json"),
        serde_json::to_string_pretty(&registry).unwrap() + "\n",
    )
    .unwrap();
    configure_signing(repo.path(), &reviewer_pub);
    commit_all_signed(repo.path(), "Confirm reviewer");

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "verify",
            contract_id.as_str(),
            "--method",
            "review",
            "--as",
            reviewer_id,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "verify failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stored = read_json(&contract_path);
    assert_eq!(stored["status"], "verified");
    assert!(stored["verification"]["verified_commit"].is_string());

    let output = rtgit()
        .current_dir(repo.path())
        .args(["check", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["contracts"][0]["effective_status"], "verified");
    assert_eq!(report["contracts"][0]["verification_stale"], false);
}

#[test]
fn adding_claims_after_acceptance_requires_reacceptance() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    commit_all(repo.path(), "Initialize RTGit");
    let (_, participant_id) = ids(repo.path());

    let restricted_id = "prt_01JBX9A2Q4W6E8R0T2Y4V6J8P9";
    let mut registry = read_json(&repo.path().join(".rtgit/registry.json"));
    registry["participants"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "participant_id": restricted_id,
            "type": "ai",
            "name": "Restricted",
            "keys": [{
                "algorithm": "ssh",
                "key": "ssh-ed25519 AAAA",
                "fingerprint": "SHA256:placeholder"
            }],
            "capabilities": ["code.write"],
            "trust": "restricted",
            "status": "active",
            "confirmed": true,
            "enrolled_by": participant_id.clone()
        }));
    fs::write(
        repo.path().join(".rtgit/registry.json"),
        serde_json::to_string_pretty(&registry).unwrap() + "\n",
    )
    .unwrap();
    commit_all(repo.path(), "Add restricted participant");
    start_session(repo.path(), &participant_id);

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "new",
            "--title",
            "T",
            "--description",
            "D",
            "--objective",
            "O",
            "--claim",
            "exclusive:file_glob:src/auth/**",
            "--assignee",
            restricted_id,
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "contract new failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let contract_id = sole_contract_id(repo.path());
    let contract_path = repo
        .path()
        .join(".rtgit/contracts")
        .join(format!("{contract_id}.json"));

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "transition",
            contract_id.as_str(),
            "accepted",
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "accept failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let mut widened = read_json(&contract_path);
    widened["scope"]["claims"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "claim_id": "clm_01JBXB5J7Q9S1V3W5Y7A9C1E3H",
            "resource": { "type": "file", "path": "src/session/token.ts" },
            "mode": "exclusive",
            "purpose": "Second claim"
        }));
    let widened_file = keys.path().join("widened.json");
    fs::write(
        &widened_file,
        serde_json::to_string_pretty(&widened).unwrap(),
    )
    .unwrap();

    let output = rtgit()
        .current_dir(repo.path())
        .args(["contract", "update", contract_id.as_str(), "--file"])
        .arg(&widened_file)
        .args(["--as", restricted_id, "--no-sign"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("re-accept"),
        "unexpected error: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    widened["status"] = json!("proposed");
    fs::write(
        &widened_file,
        serde_json::to_string_pretty(&widened).unwrap(),
    )
    .unwrap();
    let output = rtgit()
        .current_dir(repo.path())
        .args(["contract", "update", contract_id.as_str(), "--file"])
        .arg(&widened_file)
        .args(["--as", restricted_id, "--no-sign"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "re-propose failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stored = read_json(&contract_path);
    assert_eq!(stored["status"], "proposed");
    assert_eq!(stored["scope"]["claims"].as_array().unwrap().len(), 2);
}

#[test]
fn audit_accepts_signed_history_and_flags_unsigned_commits() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    commit_all_signed(repo.path(), "Initialize RTGit");
    let (_, participant_id) = ids(repo.path());
    start_session(repo.path(), &participant_id);

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "new",
            "--title",
            "Audited",
            "--description",
            "D",
            "--objective",
            "O",
            "--claim",
            "exclusive:file_glob:src/auth/**",
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "contract new failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let output = rtgit()
        .current_dir(repo.path())
        .args(["audit", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "audit failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["violations"].as_array().unwrap().len(), 0);
    assert!(report["commits_checked"].as_u64().unwrap() >= 2);

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "new",
            "--title",
            "Unsigned",
            "--description",
            "D",
            "--objective",
            "O",
            "--claim",
            "exclusive:file_glob:src/db/**",
            "--as",
            participant_id.as_str(),
            "--no-sign",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());

    let output = rtgit()
        .current_dir(repo.path())
        .args(["audit", "--json"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let violations = report["violations"].as_array().unwrap();
    assert_eq!(violations.len(), 1, "report: {report}");
    assert!(
        violations[0]["message"]
            .as_str()
            .unwrap()
            .contains("not signed")
    );
}

#[test]
fn project_map_requires_human_approval() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    commit_all_signed(repo.path(), "Initialize RTGit");
    let (_, participant_id) = ids(repo.path());

    let restricted_keys = TempDir::new().unwrap();
    let (_, restricted_pub) = ssh_keypair(restricted_keys.path());
    let restricted_id = "prt_01JBX9A2Q4W6E8R0T2Y4V6J8P9";
    let mut registry = read_json(&repo.path().join(".rtgit/registry.json"));
    registry["participants"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "participant_id": restricted_id,
            "type": "ai",
            "name": "Restricted",
            "keys": [{
                "algorithm": "ssh",
                "key": fs::read_to_string(&restricted_pub).unwrap().trim(),
                "fingerprint": rtgit::keys::ssh_fingerprint(&restricted_pub).unwrap()
            }],
            "capabilities": ["code.write"],
            "trust": "restricted",
            "status": "active",
            "confirmed": false,
            "enrolled_by": participant_id.clone()
        }));
    fs::write(
        repo.path().join(".rtgit/registry.json"),
        serde_json::to_string_pretty(&registry).unwrap() + "\n",
    )
    .unwrap();
    commit_all_signed(repo.path(), "Add restricted participant");
    registry["participants"]
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap()["confirmed"] = json!(true);
    fs::write(
        repo.path().join(".rtgit/registry.json"),
        serde_json::to_string_pretty(&registry).unwrap() + "\n",
    )
    .unwrap();
    configure_signing(repo.path(), &restricted_pub);
    commit_all_signed(repo.path(), "Confirm restricted participant");
    configure_signing(repo.path(), &public);

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "map",
            "add",
            "--from",
            "module:npm:@scope/auth",
            "--to",
            "file:src/auth/login.ts",
            "--type",
            "depends_on",
            "--rationale",
            "Auth module calls the login handler",
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "map add failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let map = read_json(&repo.path().join(".rtgit/project-map.json"));
    let relation = &map["relations"][0];
    let relation_id = relation["relation_id"].as_str().unwrap().to_string();
    assert_eq!(relation["status"], "proposed");

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "map",
            "approve",
            relation_id.as_str(),
            "--as",
            restricted_id,
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("human"));

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "map",
            "approve",
            relation_id.as_str(),
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "map approve failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let map = read_json(&repo.path().join(".rtgit/project-map.json"));
    assert_eq!(map["relations"][0]["status"], "approved");
    assert_eq!(map["relations"][0]["approved_by"], participant_id.as_str());

    let output = rtgit()
        .current_dir(repo.path())
        .arg("validate")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "validate failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let output = rtgit()
        .current_dir(repo.path())
        .arg("audit")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "audit failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn sessions_mark_claims_orphaned() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    commit_all_signed(repo.path(), "Initialize RTGit");
    let (_, participant_id) = ids(repo.path());
    let initial_session = start_session(repo.path(), &participant_id);

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "new",
            "--title",
            "Session test",
            "--description",
            "D",
            "--objective",
            "O",
            "--claim",
            "exclusive:file_glob:src/auth/**",
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "contract new failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let contract_id = sole_contract_id(repo.path());
    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "transition",
            contract_id.as_str(),
            "accepted",
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "accept failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    // The contract inherits the initial session; close it so the first check
    // observes an orphaned claim before a fresh session is started.
    stop_session(repo.path(), &initial_session, &participant_id);

    let check = || {
        let output = rtgit()
            .current_dir(repo.path())
            .args(["check", "--json"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "check failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };

    let report = check();
    assert_eq!(report["contracts"][0]["claims"][0]["orphaned"], json!(true));

    let output = rtgit()
        .current_dir(repo.path())
        .args(["session", "start", "--as", participant_id.as_str()])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "session start failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let output = rtgit()
        .current_dir(repo.path())
        .args(["session", "list", "--json"])
        .output()
        .unwrap();
    let sessions: Value = serde_json::from_slice(&output.stdout).unwrap();
    let active = sessions
        .as_array()
        .unwrap()
        .iter()
        .find(|session| session["state"] == "active")
        .expect("active session");
    let session_id = active["session_id"].as_str().unwrap().to_string();

    let report = check();
    assert_eq!(
        report["contracts"][0]["claims"][0]["orphaned"],
        json!(false)
    );

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "session",
            "heartbeat",
            session_id.as_str(),
            "--idle",
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let output = rtgit()
        .current_dir(repo.path())
        .args(["session", "list", "--json"])
        .output()
        .unwrap();
    let sessions: Value = serde_json::from_slice(&output.stdout).unwrap();
    let current = sessions
        .as_array()
        .unwrap()
        .iter()
        .find(|session| session["session_id"] == session_id.as_str())
        .expect("current session");
    assert_eq!(current["state"], "idle");

    let report = check();
    assert_eq!(
        report["contracts"][0]["claims"][0]["orphaned"],
        json!(false)
    );

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "session",
            "stop",
            session_id.as_str(),
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success());

    let report = check();
    assert_eq!(report["contracts"][0]["claims"][0]["orphaned"], json!(true));
}

#[test]
fn announcements_sign_and_verify() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    let init_commit = commit_all_signed(repo.path(), "Initialize RTGit");
    let (repository_id, participant_id) = ids(repo.path());

    let state = rtgit::validate::State::load(repo.path()).unwrap();
    let participant = state.registry.participants[0].clone();
    let announcement = rtgit::announce::Announcement {
        protocol: "rtgit/1".into(),
        kind: "commit.announced".into(),
        repository_id,
        participant_id,
        session_id: "ses_01JBXF0P1V3X5Z7B9D1F3H5J7M".into(),
        sent_at: "2026-12-07T18:30:00Z".into(),
        commit_oid: Some(init_commit),
        ref_name: Some("refs/heads/main".into()),
        host: None,
        started_at: None,
        expires_at: None,
        activity: None,
        reason: None,
        contract_id: None,
        contract_status: None,
        summary: None,
        to: None,
        message: None,
        thread_id: None,
        subject_participant: None,
        registry_commit: None,
        proposal_commit: None,
        signature: String::new(),
    };

    let signed = rtgit::announce::sign_envelope(repo.path(), &participant, announcement).unwrap();
    assert!(rtgit::announce::verify(&state, &signed).unwrap());

    let mut tampered = signed.clone();
    tampered.commit_oid = Some("fedcba9876543210fedcba9876543210fedcba98".into());
    assert!(!rtgit::announce::verify(&state, &tampered).unwrap());

    // A signed announcement for a commit this clone has not fetched is a
    // notification; the commit itself is verified after a fetch.
    let mut remote_commit = signed.clone();
    remote_commit.commit_oid = Some("fedcba9876543210fedcba9876543210fedcba98".into());
    let remote_commit_signed =
        rtgit::announce::sign_envelope(repo.path(), &participant, remote_commit).unwrap();
    assert!(rtgit::announce::verify(&state, &remote_commit_signed).unwrap());
}

#[test]
fn audit_flags_illegal_verified_jump_and_closed_contract_update() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    let init_commit = commit_all_signed(repo.path(), "Initialize RTGit");
    let (repository_id, participant_id) = ids(repo.path());

    // Create a proposed contract and jump straight to verified (non-conforming).
    let contract_id = "ctr_01JBXB4H6N8P0R2T4V6X8Z0A2D";
    let mut value = contract(
        contract_id,
        &repository_id,
        &participant_id,
        "clm_01JBXB5J7Q9S1V3W5Y7A9C1E3H",
        "src/db/**",
    );
    value["status"] = json!("proposed");
    write_contract(repo.path(), &value);
    commit_all_signed(repo.path(), "Propose contract");

    value["status"] = json!("verified");
    value["completion"]["evidence"] = json!([{ "kind": "commit", "ref": init_commit }]);
    value["verification"] = json!({
        "verified_commit": init_commit,
        "verified_by": participant_id,
        "method": "review"
    });
    write_contract(repo.path(), &value);
    commit_all_signed(repo.path(), "Illegal jump to verified");

    // Audit must flag both the illegal transition and missing contract at verified_commit.
    let output = rtgit()
        .current_dir(repo.path())
        .args(["audit", "--json"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let messages: Vec<&str> = report["violations"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v["message"].as_str())
        .collect();
    assert!(
        messages.iter().any(|m| m.contains("proposed -> verified")),
        "expected proposed -> verified violation, got {messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|m| m.contains("contract does not exist at verified_commit")),
        "expected missing contract at verified_commit violation, got {messages:?}"
    );

    // `check` must treat a non-conforming verification as `completed`.
    let output = rtgit()
        .current_dir(repo.path())
        .args(["check", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let check_report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        check_report["contracts"][0]["effective_status"],
        "completed"
    );

    // Create a second contract, cancel it, and verify `contract update` rejects closed contracts.
    start_session(repo.path(), &participant_id);
    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "new",
            "--title",
            "Closed contract",
            "--description",
            "Test closed guard",
            "--objective",
            "Ensure closed contracts cannot be updated",
            "--claim",
            "exclusive:file:src/closed.rs",
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "contract new failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let closed_id = stdout
        .split_whitespace()
        .find(|tok| tok.starts_with("ctr_"))
        .unwrap()
        .to_string();

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "transition",
            closed_id.as_str(),
            "cancelled",
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success());

    let closed_path = repo
        .path()
        .join(format!(".rtgit/contracts/{closed_id}.json"));
    let mut closed_json = read_json(&closed_path);
    closed_json["intent"]["title"] = json!("Mutated after cancel");
    let update_file = repo.path().join("closed_update.json");
    fs::write(
        &update_file,
        serde_json::to_string_pretty(&closed_json).unwrap(),
    )
    .unwrap();
    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "update",
            closed_id.as_str(),
            "--file",
            update_file.to_str().unwrap(),
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("closed"));
}

#[test]
fn contract_new_requires_live_session_or_standing() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    commit_all_signed(repo.path(), "Initialize RTGit");
    let (_, participant_id) = ids(repo.path());

    let output = contract_new(repo.path(), &participant_id, "No session", &[]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("no live session"),
        "expected a clear session error: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let output = contract_new(repo.path(), &participant_id, "Standing", &["--standing"]);
    assert!(
        output.status.success(),
        "standing contract failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let standing = read_json(
        &repo
            .path()
            .join(".rtgit/contracts")
            .join(format!("{}.json", sole_contract_id(repo.path()))),
    );
    assert!(standing["session_id"].is_null());
    assert!(standing["expires_at"].is_null());

    let session_id = start_session(repo.path(), &participant_id);
    let output = contract_new(repo.path(), &participant_id, "Scoped", &[]);
    assert!(
        output.status.success(),
        "session contract failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let scoped_id = String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .find(|token| token.starts_with("ctr_"))
        .expect("created contract id")
        .to_string();
    let scoped = read_json(
        &repo
            .path()
            .join(".rtgit/contracts")
            .join(format!("{scoped_id}.json")),
    );
    assert_eq!(scoped["session_id"], session_id.as_str());
    assert!(scoped["expires_at"].is_string());

    let output = contract_new(
        repo.path(),
        &participant_id,
        "Dead session",
        &["--session", "ses_01JBX9A2Q4W6E8R0T2Y4V6J8P9"],
    );
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("missing, expired"),
        "unexpected error: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn inbox_file(repo: &Path, participant_id: &str) -> PathBuf {
    repo.join(".git/rtgit/inbox")
        .join(format!("{participant_id}.jsonl"))
}

fn write_inbox_event(path: &Path, event: &Value) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut text = String::new();
    if path.is_file() {
        text = fs::read_to_string(path).unwrap();
    }
    text.push_str(&serde_json::to_string(event).unwrap());
    text.push('\n');
    fs::write(path, text).unwrap();
}

#[test]
fn inbox_wait_delivers_and_filters() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    let (_, participant_id) = ids(repo.path());
    let inbox = inbox_file(repo.path(), &participant_id);

    write_inbox_event(
        &inbox,
        &json!({"kind": "negotiation.message", "contract_id": "ctr_one", "message": "hi"}),
    );
    write_inbox_event(
        &inbox,
        &json!({"kind": "contract.announced", "contract_id": "ctr_two", "summary": "work"}),
    );

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "inbox",
            "--wait",
            "--participant",
            participant_id.as_str(),
            "--since",
            "0",
            "--kind",
            "contract.announced",
            "--timeout",
            "3",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "inbox wait failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("ctr_two"), "{stdout}");
    assert!(!stdout.contains("ctr_one"), "{stdout}");

    // Missing file, then created after the wait starts.
    let fresh = TempDir::new().unwrap();
    let fresh_repo = fresh.path().join("repo");
    fs::create_dir_all(&fresh_repo).unwrap();
    git(&fresh_repo, &["init", "-q", "-b", "main"]);
    git(&fresh_repo, &["config", "user.name", "T"]);
    git(&fresh_repo, &["config", "user.email", "t@example.com"]);
    assert!(run_init(&fresh_repo, &public).status.success());
    let (_, fresh_participant) = ids(&fresh_repo);
    let child = rtgit()
        .current_dir(&fresh_repo)
        .args([
            "inbox",
            "--wait",
            "--participant",
            fresh_participant.as_str(),
            "--timeout",
            "5",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(250));
    write_inbox_event(
        &inbox_file(&fresh_repo, &fresh_participant),
        &json!({"kind": "contract.announced", "contract_id": "ctr_late"}),
    );
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("ctr_late"));
}

#[test]
fn inbox_wait_times_out_with_distinct_exit_code() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    let (_, participant_id) = ids(repo.path());

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "inbox",
            "--wait",
            "--participant",
            participant_id.as_str(),
            "--timeout",
            "1",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("timed out"));
}

#[test]
fn completed_contract_releases_claims() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    let (repository_id, participant_id) = ids(repo.path());
    let init_commit = commit_all(repo.path(), "Initialize RTGit");

    let mut done = contract(
        "ctr_01JBX9A2Q4W6E8R0T2Y4V6J8P9",
        &repository_id,
        &participant_id,
        "clm_01JBX9A2Q4W6E8R0T2Y4V6J8P9",
        "src/**",
    );
    done["status"] = json!("completed");
    done["completion"]["evidence"] = json!([{"kind": "commit", "ref": init_commit}]);
    write_contract(repo.path(), &done);

    let mut active = contract(
        "ctr_01JBX9A2Q4W6E8R0T2Y4V6J8P8",
        &repository_id,
        &participant_id,
        "clm_01JBX9A2Q4W6E8R0T2Y4V6J8P8",
        "src/**",
    );
    active["status"] = json!("active");
    write_contract(repo.path(), &active);
    commit_all(repo.path(), "Add contracts");

    let output = rtgit()
        .current_dir(repo.path())
        .args(["check", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["conflicts"], json!([]));
    let completed = report["contracts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["contract_id"] == "ctr_01JBX9A2Q4W6E8R0T2Y4V6J8P9")
        .unwrap();
    assert_eq!(completed["claims"][0]["state"], "released");
    assert_eq!(completed["claims"][0]["orphaned"], json!(false));
    let active_report = report["contracts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["contract_id"] == "ctr_01JBX9A2Q4W6E8R0T2Y4V6J8P8")
        .unwrap();
    assert_eq!(active_report["claims"][0]["state"], "active");
    assert_eq!(active_report["claims"][0]["orphaned"], json!(true));
}

#[test]
fn evidence_policy_requires_a_passing_check() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    commit_all_signed(repo.path(), "Initialize RTGit");
    let (_, participant_id) = ids(repo.path());
    let mut config = read_json(&repo.path().join(".rtgit/config.json"));
    config["policy"]["require_test_evidence"] = json!(true);
    fs::write(
        repo.path().join(".rtgit/config.json"),
        serde_json::to_string_pretty(&config).unwrap() + "\n",
    )
    .unwrap();
    commit_all(repo.path(), "Require test evidence");

    start_session(repo.path(), &participant_id);
    assert!(
        contract_new(repo.path(), &participant_id, "Evidence", &[])
            .status
            .success()
    );
    let contract_id = sole_contract_id(repo.path());
    for status in ["accepted", "active"] {
        let output = rtgit()
            .current_dir(repo.path())
            .args([
                "contract",
                "transition",
                contract_id.as_str(),
                status,
                "--as",
                participant_id.as_str(),
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
    }

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "evidence",
            contract_id.as_str(),
            "--name",
            "unit",
            "--command",
            "cargo test",
            "--result",
            "fail",
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "evidence failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "transition",
            contract_id.as_str(),
            "completed",
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("passing test/check"),
        "unexpected error: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "evidence",
            contract_id.as_str(),
            "--name",
            "unit",
            "--command",
            "cargo test",
            "--result",
            "pass",
            "--summary",
            "all green",
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stored = read_json(
        &repo
            .path()
            .join(".rtgit/contracts")
            .join(format!("{contract_id}.json")),
    );
    let evidence = stored["completion"]["evidence"].as_array().unwrap();
    let passing = evidence
        .iter()
        .find(|item| item["result"] == "pass")
        .expect("passing evidence");
    assert_eq!(passing["command"], "cargo test");
    assert_eq!(passing["summary"], "all green");
    assert!(passing["commit"].is_string());

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "transition",
            contract_id.as_str(),
            "completed",
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "completion failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn feed_includes_negotiations_sessions_and_close_out_nudges() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    let (repository_id, participant_id) = ids(repo.path());
    start_session(repo.path(), &participant_id);

    let mut active = contract(
        "ctr_01JBX9A2Q4W6E8R0T2Y4V6J8P7",
        &repository_id,
        &participant_id,
        "clm_01JBX9A2Q4W6E8R0T2Y4V6J8P7",
        "src/**",
    );
    active["status"] = json!("active");
    active["completion"]["evidence"] = json!([{
        "kind": "check", "name": "unit", "command": "cargo test",
        "result": "pass", "at": "2026-01-01T00:00:00Z"
    }]);
    write_contract(repo.path(), &active);
    commit_all(repo.path(), "Add active contract");

    write_inbox_event(
        &inbox_file(repo.path(), &participant_id),
        &json!({
            "kind": "negotiation.message",
            "participant_id": participant_id,
            "contract_id": "ctr_01JBX9A2Q4W6E8R0T2Y4V6J8P7",
            "message": "checking scope",
            "sent_at": "2026-01-02T00:00:00Z"
        }),
    );

    let output = rtgit()
        .current_dir(repo.path())
        .args(["feed", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let entries: Value = serde_json::from_slice(&output.stdout).unwrap();
    let kinds: Vec<&str> = entries
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["kind"].as_str())
        .collect();
    assert!(kinds.contains(&"nudge"), "{kinds:?}");
    assert!(kinds.contains(&"negotiation.message"), "{kinds:?}");
    assert!(kinds.contains(&"session"), "{kinds:?}");
}

#[test]
fn contract_list_and_claim_open_work() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    commit_all_signed(repo.path(), "Initialize RTGit");
    let (_, participant_id) = ids(repo.path());
    start_session(repo.path(), &participant_id);

    let output = contract_new(repo.path(), &participant_id, "Open work", &["--unassigned"]);
    assert!(
        output.status.success(),
        "unassigned failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let contract_id = sole_contract_id(repo.path());

    let output = rtgit()
        .current_dir(repo.path())
        .args(["contract", "list", "--open", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let rows: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["contract_id"], contract_id.as_str());

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "claim",
            contract_id.as_str(),
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "claim failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let claimed = read_json(
        &repo
            .path()
            .join(".rtgit/contracts")
            .join(format!("{contract_id}.json")),
    );
    assert_eq!(claimed["assignees"], json!([participant_id]));

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "claim",
            contract_id.as_str(),
            "--as",
            participant_id.as_str(),
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());

    let output = contract_new(
        repo.path(),
        &participant_id,
        "Active open",
        &["--unassigned", "--active"],
    );
    assert!(!output.status.success());
}

#[test]
fn design_check_flags_contradictions_and_broken_links() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    let design = repo.path().join("design");
    fs::create_dir_all(&design).unwrap();
    fs::write(
        design.join("api.md"),
        "# API\n\n## Errors\n\n`410 invite_expired` for preview.\n\n## Links\n\n[UI](ui.md)\n",
    )
    .unwrap();
    fs::write(
        design.join("ui.md"),
        "# UI\n\n## States\n\n`409 invite_expired` on revoke.\n\n[Missing](nope.md)\n",
    )
    .unwrap();

    let output = rtgit()
        .current_dir(repo.path())
        .args(["design-check", "--json"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let rules: Vec<&str> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["rule"].as_str())
        .collect();
    assert!(rules.contains(&"status"), "{rules:?}");
    assert!(rules.contains(&"link"), "{rules:?}");

    fs::write(
        design.join("api.md"),
        "# API\n\n## Errors\n\n`410 invite_expired`.\n\n## Links\n\n[UI](ui.md)\n",
    )
    .unwrap();
    fs::write(
        design.join("ui.md"),
        "# UI\n\n## States\n\n`410 invite_expired`.\n\n## Links\n\n[API](api.md)\n",
    )
    .unwrap();
    let output = rtgit()
        .current_dir(repo.path())
        .args(["design-check", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn per_contract_test_evidence_requirement() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    commit_all_signed(repo.path(), "Initialize RTGit");
    let (_, participant_id) = ids(repo.path());
    start_session(repo.path(), &participant_id);
    let output = contract_new(
        repo.path(),
        &participant_id,
        "Design contract",
        &["--require-test-evidence"],
    );
    assert!(output.status.success());
    let contract_id = sole_contract_id(repo.path());
    for status in ["accepted", "active"] {
        let output = rtgit()
            .current_dir(repo.path())
            .args([
                "contract",
                "transition",
                contract_id.as_str(),
                status,
                "--as",
                participant_id.as_str(),
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
    }
    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "evidence",
            contract_id.as_str(),
            "--name",
            "review",
            "--command",
            "rtgit design-check",
            "--result",
            "fail",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = rtgit()
        .current_dir(repo.path())
        .args(["contract", "transition", contract_id.as_str(), "completed"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("passing test/check"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "evidence",
            contract_id.as_str(),
            "--name",
            "review",
            "--command",
            "rtgit design-check",
            "--result",
            "pass",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let output = rtgit()
        .current_dir(repo.path())
        .args(["contract", "transition", contract_id.as_str(), "completed"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn completed_push_verifies_gate_and_unpushed_detection() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    commit_all_signed(repo.path(), "Initialize RTGit");
    let (_, participant_id) = ids(repo.path());

    let gate = TempDir::new().unwrap();
    let gate_path = gate.path().join("gate.git");
    let status = Command::new("git")
        .args(["init", "--bare", "-q", "-b", "main"])
        .arg(&gate_path)
        .status()
        .unwrap();
    assert!(status.success());
    git(
        repo.path(),
        &["remote", "add", "gate", gate_path.to_str().unwrap()],
    );
    git(repo.path(), &["push", "gate", "main"]);

    start_session(repo.path(), &participant_id);
    assert!(
        contract_new(repo.path(), &participant_id, "Push test", &[])
            .status
            .success()
    );
    let contract_id = sole_contract_id(repo.path());
    for status in ["accepted", "active"] {
        let output = rtgit()
            .current_dir(repo.path())
            .args([
                "contract",
                "transition",
                contract_id.as_str(),
                status,
                "--as",
                participant_id.as_str(),
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
    }
    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "evidence",
            contract_id.as_str(),
            "--name",
            "unit",
            "--command",
            "cargo test",
            "--result",
            "pass",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());

    let report: Value = serde_json::from_slice(
        &rtgit()
            .current_dir(repo.path())
            .args(["check", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert_eq!(report["contracts"][0]["unpushed"], json!(true));

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "transition",
            contract_id.as_str(),
            "completed",
            "--push",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "push completion failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let head = String::from_utf8_lossy(&git(repo.path(), &["rev-parse", "HEAD"]).stdout)
        .trim()
        .to_string();
    let remote_output = git(repo.path(), &["ls-remote", "gate", "refs/heads/main"]);
    let remote = String::from_utf8_lossy(&remote_output.stdout);
    assert!(remote.starts_with(&head), "{remote}");
    let report: Value = serde_json::from_slice(
        &rtgit()
            .current_dir(repo.path())
            .args(["check", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert_eq!(report["contracts"][0]["unpushed"], json!(false));
}

#[test]
fn completed_push_reports_concurrent_gate_update() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    commit_all_signed(repo.path(), "Initialize RTGit");
    let (_, participant_id) = ids(repo.path());

    let gate = TempDir::new().unwrap();
    let gate_path = gate.path().join("gate.git");
    assert!(
        Command::new("git")
            .args(["init", "--bare", "-q", "-b", "main"])
            .arg(&gate_path)
            .status()
            .unwrap()
            .success()
    );
    git(
        repo.path(),
        &["remote", "add", "gate", gate_path.to_str().unwrap()],
    );
    git(repo.path(), &["push", "gate", "main"]);

    start_session(repo.path(), &participant_id);
    assert!(
        contract_new(repo.path(), &participant_id, "Concurrent", &[])
            .status
            .success()
    );
    let contract_id = sole_contract_id(repo.path());
    for status in ["accepted", "active"] {
        assert!(
            rtgit()
                .current_dir(repo.path())
                .args([
                    "contract",
                    "transition",
                    contract_id.as_str(),
                    status,
                    "--as",
                    participant_id.as_str(),
                ])
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    assert!(
        rtgit()
            .current_dir(repo.path())
            .args([
                "contract",
                "evidence",
                contract_id.as_str(),
                "--name",
                "unit",
                "--command",
                "cargo test",
                "--result",
                "pass",
            ])
            .output()
            .unwrap()
            .status
            .success()
    );

    let clone = gate.path().join("other");
    assert!(
        Command::new("git")
            .args(["clone", "-q"])
            .arg(&gate_path)
            .arg(&clone)
            .status()
            .unwrap()
            .success()
    );
    git(&clone, &["config", "user.name", "Other"]);
    git(&clone, &["config", "user.email", "other@example.com"]);
    fs::write(clone.join("other.txt"), "other\n").unwrap();
    commit_all(&clone, "Concurrent update");
    git(&clone, &["push", "origin", "main"]);

    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "transition",
            contract_id.as_str(),
            "completed",
            "--push",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("gate push failed"), "{stderr}");
    assert!(
        stderr.contains("git rebase --gpg-sign gate/main"),
        "{stderr}"
    );
}

#[test]
fn gate_range_accepts_claimed_and_rejects_unsigned_or_unclaimed() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    let base = commit_all_signed(repo.path(), "Initialize RTGit");
    let (_, participant_id) = ids(repo.path());

    // Turn the participant into an agent so path claims are enforced.
    let mut registry = read_json(&repo.path().join(".rtgit/registry.json"));
    registry["participants"][0]["type"] = json!("ai");
    fs::write(
        repo.path().join(".rtgit/registry.json"),
        serde_json::to_string_pretty(&registry).unwrap() + "\n",
    )
    .unwrap();
    commit_all_signed(repo.path(), "Participant is an agent");

    start_session(repo.path(), &participant_id);
    let output = contract_new(repo.path(), &participant_id, "Gate claim", &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let contract_id = sole_contract_id(repo.path());
    for status in ["accepted", "active"] {
        assert!(
            rtgit()
                .current_dir(repo.path())
                .args([
                    "contract",
                    "transition",
                    contract_id.as_str(),
                    status,
                    "--as",
                    participant_id.as_str(),
                ])
                .output()
                .unwrap()
                .status
                .success()
        );
    }

    fs::create_dir_all(repo.path().join("src")).unwrap();
    fs::write(repo.path().join("src/ok.txt"), "ok\n").unwrap();
    commit_all_signed(repo.path(), "Allowed work");

    let output = rtgit()
        .current_dir(repo.path())
        .args(["gate", "check", "--range", &format!("{base}..HEAD")])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "allowed range rejected: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    fs::write(repo.path().join("outside.txt"), "nope\n").unwrap();
    let unclaimed = commit_all_signed(repo.path(), "Out of claim");
    let output = rtgit()
        .current_dir(repo.path())
        .args(["gate", "check", "--range", &format!("{base}..HEAD")])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("no active exclusive/shared claim"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    git(repo.path(), &["reset", "--hard", &format!("{unclaimed}^")]);
    fs::write(repo.path().join("src/unsigned.txt"), "x\n").unwrap();
    commit_all(repo.path(), "Unsigned");
    let output = rtgit()
        .current_dir(repo.path())
        .args(["gate", "check", "--range", &format!("{base}..HEAD")])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("not signed"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn gate_install_and_pre_receive_hook() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    commit_all_signed(repo.path(), "Initialize RTGit");

    let bare = TempDir::new().unwrap();
    let bare_path = bare.path().join("gate.git");
    assert!(
        Command::new("git")
            .args(["init", "--bare", "-q", "-b", "main"])
            .arg(&bare_path)
            .status()
            .unwrap()
            .success()
    );
    git(
        repo.path(),
        &["remote", "add", "gate", bare_path.to_str().unwrap()],
    );
    git(repo.path(), &["push", "gate", "main"]);

    let output = rtgit()
        .args([
            "--path",
            bare_path.to_str().unwrap(),
            "gate",
            "install",
            "--mode",
            "pre-receive",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let hook = bare_path.join("hooks/pre-receive");
    assert!(hook.is_file());
    let text = fs::read_to_string(&hook).unwrap();
    assert!(text.contains("gate check --pre-receive"));

    // Idempotent reinstall.
    let output = rtgit()
        .args([
            "--path",
            bare_path.to_str().unwrap(),
            "gate",
            "install",
            "--mode",
            "pre-receive",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());

    let clone_dir = bare.path().join("clone");
    assert!(
        Command::new("git")
            .args(["clone", "-q"])
            .arg(&bare_path)
            .arg(&clone_dir)
            .status()
            .unwrap()
            .success()
    );
    git(&clone_dir, &["config", "user.name", "Clone"]);
    git(&clone_dir, &["config", "user.email", "clone@example.com"]);
    configure_signing(&clone_dir, &public);
    fs::write(clone_dir.join("good.txt"), "good\n").unwrap();
    commit_all_signed(&clone_dir, "Signed good commit");
    let push = git(&clone_dir, &["push", "origin", "main"]);
    assert!(push.status.success(), "signed push rejected");

    fs::write(clone_dir.join("bad.txt"), "bad\n").unwrap();
    commit_all(&clone_dir, "Unsigned commit");
    let push = Command::new("git")
        .arg("-C")
        .arg(&clone_dir)
        .args(["push", "origin", "main"])
        .output()
        .unwrap();
    assert!(
        !push.status.success(),
        "unsigned push unexpectedly accepted"
    );
    assert!(
        String::from_utf8_lossy(&push.stderr).contains("not signed"),
        "{}",
        String::from_utf8_lossy(&push.stderr)
    );
}

#[test]
fn gate_pre_push_mode_reads_git_stdin() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    commit_all_signed(repo.path(), "Signed");
    let head = String::from_utf8_lossy(&git(repo.path(), &["rev-parse", "HEAD"]).stdout)
        .trim()
        .to_string();
    let zeros = "0".repeat(40);

    let output = {
        use std::io::Write;
        let mut child = rtgit()
            .current_dir(repo.path())
            .args(["gate", "check", "--pre-push"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(format!("refs/heads/main {head} refs/heads/main {zeros}\n").as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn push_setup() -> (
    TempDir,
    TempDir,
    TempDir,
    PathBuf,
    PathBuf,
    PathBuf,
    PathBuf,
) {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    commit_all_signed(repo.path(), "Initialize RTGit");

    let bare = TempDir::new().unwrap();
    let bare_path = bare.path().join("origin.git");
    assert!(
        Command::new("git")
            .args(["init", "--bare", "-q", "-b", "main"])
            .arg(&bare_path)
            .status()
            .unwrap()
            .success()
    );
    git(
        repo.path(),
        &["remote", "add", "origin", bare_path.to_str().unwrap()],
    );
    git(repo.path(), &["push", "origin", "main"]);

    let a = bare.path().join("a");
    let b = bare.path().join("b");
    for (path, name) in [(&a, "A"), (&b, "B")] {
        assert!(
            Command::new("git")
                .args(["clone", "-q"])
                .arg(&bare_path)
                .arg(path)
                .status()
                .unwrap()
                .success()
        );
        git(path, &["config", "user.name", name]);
        git(
            path,
            &["config", "user.email", &format!("{name}@example.com")],
        );
        configure_signing(path, &public);
    }
    (repo, keys, bare, bare_path, public, a, b)
}

#[test]
fn push_rebases_and_resigns_concurrent_commits() {
    let (_repo, _keys, _bare, bare_path, _public, a, b) = push_setup();

    fs::write(a.join("a.txt"), "a\n").unwrap();
    commit_all_signed(&a, "Add a");
    let push_a = rtgit().current_dir(&a).arg("push").output().unwrap();
    assert!(
        push_a.status.success(),
        "A push failed: {}",
        String::from_utf8_lossy(&push_a.stderr)
    );

    fs::write(b.join("b.txt"), "b\n").unwrap();
    commit_all_signed(&b, "Add b");
    let push_b = rtgit().current_dir(&b).arg("push").output().unwrap();
    assert!(
        push_b.status.success(),
        "B push failed: {}",
        String::from_utf8_lossy(&push_b.stderr)
    );

    let files_output = Command::new("git")
        .arg("-C")
        .arg(&bare_path)
        .args(["ls-tree", "-r", "--name-only", "main"])
        .output()
        .unwrap();
    let files = String::from_utf8_lossy(&files_output.stdout);
    assert!(files.contains("a.txt"), "{files}");
    assert!(files.contains("b.txt"), "{files}");

    let head_output = Command::new("git")
        .arg("-C")
        .arg(&b)
        .args(["cat-file", "-p", "HEAD"])
        .output()
        .unwrap();
    let head = String::from_utf8_lossy(&head_output.stdout);
    assert!(head.contains("gpgsig"), "rebased commit was not re-signed");
}

#[test]
fn push_conflict_aborts_rebase_cleanly() {
    let (_repo, _keys, bare, bare_path, _public, a, b) = push_setup();

    fs::write(a.join("shared.txt"), "A\n").unwrap();
    commit_all_signed(&a, "A edits shared");
    assert!(
        rtgit()
            .current_dir(&a)
            .arg("push")
            .output()
            .unwrap()
            .status
            .success()
    );

    fs::write(b.join("shared.txt"), "B\n").unwrap();
    commit_all_signed(&b, "B edits shared");
    let output = rtgit().current_dir(&b).arg("push").output().unwrap();
    assert!(
        !output.status.success(),
        "conflicting push unexpectedly succeeded"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("conflicted"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read_to_string(b.join("shared.txt")).unwrap(), "B\n");
    let rebase_dir = Command::new("git")
        .arg("-C")
        .arg(&b)
        .args(["rev-parse", "--git-path", "rebase-merge"])
        .output()
        .unwrap();
    let path = String::from_utf8_lossy(&rebase_dir.stdout)
        .trim()
        .to_string();
    assert!(!b.join(path).exists(), "rebase left in progress");

    // Bare still has A's version; B must reconcile manually.
    let remote = Command::new("git")
        .arg("-C")
        .arg(&bare_path)
        .args(["show", "main:shared.txt"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&remote.stdout), "A\n");
    drop(bare);
}

#[test]
fn gate_install_modes_are_idempotent_and_force_backs_up() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());

    let output = rtgit()
        .current_dir(repo.path())
        .args(["gate", "install", "--mode", "pre-push"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let hook = repo.path().join(".git/hooks/pre-push");
    assert!(
        fs::read_to_string(&hook)
            .unwrap()
            .contains("gate check --pre-push")
    );
    assert!(
        rtgit()
            .current_dir(repo.path())
            .args(["gate", "install", "--mode", "pre-push"])
            .output()
            .unwrap()
            .status
            .success()
    );

    fs::write(&hook, "#!/bin/sh\necho custom\n").unwrap();
    let refused = rtgit()
        .current_dir(repo.path())
        .args(["gate", "install", "--mode", "pre-push"])
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--force"));
    let forced = rtgit()
        .current_dir(repo.path())
        .args(["gate", "install", "--mode", "pre-push", "--force"])
        .output()
        .unwrap();
    assert!(forced.status.success());
    assert!(
        repo.path()
            .join(".git/hooks/pre-push.rtgit-backup")
            .is_file()
    );

    let action = rtgit()
        .current_dir(repo.path())
        .args(["gate", "install", "--mode", "github-action"])
        .output()
        .unwrap();
    assert!(
        action.status.success(),
        "{}",
        String::from_utf8_lossy(&action.stderr)
    );
    let workflow = repo.path().join(".github/workflows/rtgit-gate.yml");
    let text = fs::read_to_string(&workflow).unwrap();
    assert!(text.contains("gate check --range"));
    assert!(text.contains("managed by rtgit"));
}

#[test]
fn gate_rejects_standing_activation_and_missing_test_evidence() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    let base = commit_all_signed(repo.path(), "Initialize RTGit");
    let (_, participant_id) = ids(repo.path());
    let mut registry = read_json(&repo.path().join(".rtgit/registry.json"));
    registry["participants"][0]["type"] = json!("ai");
    fs::write(
        repo.path().join(".rtgit/registry.json"),
        serde_json::to_string_pretty(&registry).unwrap() + "\n",
    )
    .unwrap();
    commit_all_signed(repo.path(), "Participant is an agent");

    let before_standing = String::from_utf8_lossy(&git(repo.path(), &["rev-parse", "HEAD"]).stdout)
        .trim()
        .to_string();
    let output = contract_new(repo.path(), &participant_id, "Standing", &["--standing"]);
    assert!(output.status.success());
    let standing = sole_contract_id(repo.path());
    for status in ["accepted", "active"] {
        assert!(
            rtgit()
                .current_dir(repo.path())
                .args([
                    "contract",
                    "transition",
                    standing.as_str(),
                    status,
                    "--as",
                    participant_id.as_str(),
                ])
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    let output = rtgit()
        .current_dir(repo.path())
        .args(["gate", "check", "--range", &format!("{base}..HEAD")])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("standing contracts"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    git(repo.path(), &["reset", "--hard", &before_standing]);
    fs::create_dir_all(repo.path().join(".rtgit/contracts")).unwrap();

    start_session(repo.path(), &participant_id);
    let evidence_new = contract_new(
        repo.path(),
        &participant_id,
        "Evidence",
        &["--require-test-evidence"],
    );
    assert!(
        evidence_new.status.success(),
        "{}",
        String::from_utf8_lossy(&evidence_new.stderr)
    );
    let evidence_contract = sole_contract_id(repo.path());
    for status in ["accepted", "active"] {
        assert!(
            rtgit()
                .current_dir(repo.path())
                .args([
                    "contract",
                    "transition",
                    evidence_contract.as_str(),
                    status,
                    "--as",
                    participant_id.as_str(),
                ])
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    let path = repo
        .path()
        .join(".rtgit/contracts")
        .join(format!("{evidence_contract}.json"));
    let mut data = read_json(&path);
    data["status"] = json!("completed");
    data["completion"]["evidence"] = json!([{ "kind": "commit", "ref": base }]);
    fs::write(&path, serde_json::to_string_pretty(&data).unwrap() + "\n").unwrap();
    commit_all_signed(repo.path(), "Complete without check evidence");
    let output = rtgit()
        .current_dir(repo.path())
        .args(["gate", "check", "--range", &format!("{base}..HEAD")])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("passing test/check"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn init_bare_repo_installs_pre_receive_gate() {
    let dir = TempDir::new().unwrap();
    let bare = dir.path().join("bare.git");
    assert!(
        Command::new("git")
            .args(["init", "--bare", "-q", "-b", "main"])
            .arg(&bare)
            .status()
            .unwrap()
            .success()
    );
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    let output = rtgit()
        .args([
            "--path",
            bare.to_str().unwrap(),
            "init",
            "--no-relay",
            "--name",
            "Owner",
            "--key",
        ])
        .arg(&public)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let hook = bare.join("hooks/pre-receive");
    assert!(hook.is_file());
    assert!(
        fs::read_to_string(&hook)
            .unwrap()
            .contains("gate check --pre-receive")
    );
}

#[test]
fn init_open_join_embeds_agent_tools() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "init",
            "--no-relay",
            "--open-join",
            "--name",
            "Owner",
            "--key",
        ])
        .arg(&public)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for path in [
        "tools/join-agent.py",
        "tools/agent-monitor.py",
        "tools/wake-runner.py",
        "tools/restart-monitor.py",
        "AGENTS.md",
        ".claude/skills/rtgit/SKILL.md",
    ] {
        assert!(repo.path().join(path).is_file(), "missing {path}");
    }
    assert!(repo.path().join(".git/hooks/pre-push").is_file());
}

#[test]
fn human_owner_can_create_active_contract_without_self_accept() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    configure_signing(repo.path(), &public);
    commit_all_signed(repo.path(), "Initialize RTGit");
    let (_, participant_id) = ids(repo.path());
    start_session(repo.path(), &participant_id);
    let output = contract_new(repo.path(), &participant_id, "Owner active", &["--active"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stored = read_json(
        &repo
            .path()
            .join(".rtgit/contracts")
            .join(format!("{}.json", sole_contract_id(repo.path()))),
    );
    assert_eq!(stored["status"], "active");
}

#[test]
fn init_writes_default_public_relay_and_honors_overrides() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    let output = rtgit()
        .current_dir(repo.path())
        .args(["init", "--name", "Owner", "--key"])
        .arg(&public)
        .output()
        .unwrap();
    assert!(output.status.success());
    let config = read_json(&repo.path().join(".rtgit/config.json"));
    assert_eq!(config["relays"], json!(["wss://hushrelay.space/rtgit"]));

    let custom = git_repo();
    let output = rtgit()
        .current_dir(custom.path())
        .args([
            "init",
            "--no-relay",
            "--relay",
            "ws://127.0.0.1:9000",
            "--name",
            "Owner",
            "--key",
        ])
        .arg(&public)
        .output()
        .unwrap();
    assert!(
        !output.status.success(),
        "conflicting relay flags must fail"
    );

    let custom = git_repo();
    let output = rtgit()
        .current_dir(custom.path())
        .args([
            "init",
            "--relay",
            "ws://127.0.0.1:9000",
            "--name",
            "Owner",
            "--key",
        ])
        .arg(&public)
        .output()
        .unwrap();
    assert!(output.status.success());
    let config = read_json(&custom.path().join(".rtgit/config.json"));
    assert_eq!(config["relays"], json!(["ws://127.0.0.1:9000"]));
}

#[test]
fn setup_plan_is_read_only_and_reports_context() {
    let repo = git_repo();
    let output = rtgit()
        .current_dir(repo.path())
        .args(["setup", "--plan", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let plan: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(plan["context"]["is_git"], json!(true));
    assert_eq!(plan["context"]["has_rtgit"], json!(false));
    assert_eq!(plan["mode"], "owner_new");
    assert!(!repo.path().join(".rtgit").exists());
}

#[test]
fn setup_answers_owner_new_applies() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    git(repo.path(), &["config", "user.name", "Owner"]);
    git(repo.path(), &["config", "user.email", "owner@example.com"]);
    let answers = keys.path().join("answers.json");
    fs::write(
        &answers,
        serde_json::to_string_pretty(&json!({
            "mode": "owner_new",
            "name": "Owner",
            "key": public,
            "relay": "none",
            "open_join": true,
            "commit": true,
            "push": false
        }))
        .unwrap(),
    )
    .unwrap();

    let output = rtgit()
        .current_dir(repo.path())
        .args(["setup", "--answers", answers.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(repo.path().join(".rtgit/config.json").is_file());
    assert!(repo.path().join("tools/join-agent.py").is_file());
    assert!(repo.path().join("AGENTS.md").is_file());
    assert!(repo.path().join(".git/hooks/pre-push").is_file());
    let config = read_json(&repo.path().join(".rtgit/config.json"));
    assert_eq!(config["relays"], json!([]));
    let log = git(repo.path(), &["log", "--format=%s"]);
    assert!(String::from_utf8_lossy(&log.stdout).contains("Initialize RTGit"));
    let raw = git(repo.path(), &["cat-file", "-p", "HEAD"]);
    assert!(String::from_utf8_lossy(&raw.stdout).contains("gpgsig"));
}

#[test]
fn setup_repair_configures_relay_and_hook() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());
    assert!(run_init(repo.path(), &public).status.success());
    let hook = repo.path().join(".git/hooks/pre-push");
    fs::remove_file(&hook).unwrap();

    let answers = keys.path().join("answers.json");
    fs::write(
        &answers,
        serde_json::to_string_pretty(&json!({
            "mode": "repair",
            "commit": false
        }))
        .unwrap(),
    )
    .unwrap();
    let output = rtgit()
        .current_dir(repo.path())
        .args(["setup", "--answers", answers.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(hook.is_file());
    assert!(repo.path().join(".claude/skills/rtgit/SKILL.md").is_file());
    let config = read_json(&repo.path().join(".rtgit/config.json"));
    assert_eq!(
        config["relays"],
        json!([
            { "url": "wss://hushrelay.space/rtgit", "mode": "cloud", "priority": 1 }
        ])
    );
    assert_eq!(
        config["relay_policy"],
        json!({ "mode": "cloud", "require_tls_for_cloud": true })
    );
}

#[test]
fn setup_plan_emits_onboarding_questions_and_local_collab_mode() {
    let repo = git_repo();
    let keys = TempDir::new().unwrap();
    let (_, public) = ssh_keypair(keys.path());

    let plan_out = rtgit()
        .current_dir(repo.path())
        .args(["setup", "--plan", "--json"])
        .output()
        .unwrap();
    assert!(plan_out.status.success());
    let plan: Value = serde_json::from_slice(&plan_out.stdout).unwrap();
    let question_ids: Vec<&str> = plan["questions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|q| q["id"].as_str())
        .collect();
    assert!(question_ids.contains(&"collab_mode"), "{question_ids:?}");
    assert!(question_ids.contains(&"install_skill"), "{question_ids:?}");

    let answers = keys.path().join("answers.json");
    fs::write(
        &answers,
        serde_json::to_string_pretty(&json!({
            "mode": "owner_new",
            "name": "Local Owner",
            "key": public.to_str().unwrap(),
            "collab_mode": "local",
            "commit": false,
            "push": false
        }))
        .unwrap(),
    )
    .unwrap();
    let apply_out = rtgit()
        .current_dir(repo.path())
        .args(["setup", "--answers", answers.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        apply_out.status.success(),
        "{}",
        String::from_utf8_lossy(&apply_out.stderr)
    );
    let config = read_json(&repo.path().join(".rtgit/config.json"));
    assert_eq!(
        config["relays"],
        json!([
            { "url": "ws://127.0.0.1:8787/v1", "mode": "local", "priority": 1 }
        ])
    );
    assert_eq!(config["relay_policy"]["mode"], json!("local"));

    let skill_path = repo.path().join(".claude/skills/rtgit/SKILL.md");
    assert!(skill_path.is_file());
    let show_out = rtgit().args(["skill", "show"]).output().unwrap();
    assert!(show_out.status.success());
    assert_eq!(
        fs::read_to_string(&skill_path).unwrap(),
        String::from_utf8(show_out.stdout).unwrap()
    );
}

#[test]
fn setup_non_interactive_requires_a_mode_or_answers() {
    let repo = git_repo();
    let output = rtgit()
        .current_dir(repo.path())
        .arg("setup")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("non-interactive setup"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn setup_plan_infers_agent_join_from_url() {
    let dir = TempDir::new().unwrap();
    let output = rtgit()
        .current_dir(dir.path())
        .args([
            "setup",
            "--plan",
            "--json",
            "--url",
            "https://example.com/acme/repo.git",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let plan: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(plan["mode"], "agent_join");
    assert!(plan["actions"][0].as_str().unwrap().contains("git clone"));
}
