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
    let dir = TempDir::new().unwrap();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    git(dir.path(), &["config", "user.name", "Owner"]);
    git(dir.path(), &["config", "user.email", "owner@example.com"]);
    dir
}

fn ssh_keypair() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("key");
    let output = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(output.status.success());
    let public = path.with_extension("pub");
    (dir, public)
}

fn configure_signing(repo: &Path, public: &Path) {
    git(repo, &["config", "gpg.format", "ssh"]);
    git(
        repo,
        &["config", "user.signingkey", public.to_str().unwrap()],
    );
    git(repo, &["config", "commit.gpgsign", "true"]);
}

fn bare_origin() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("origin.git");
    assert!(
        Command::new("git")
            .args(["init", "--bare", "-q", "-b", "main"])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    (dir, path)
}

fn run_init(repo: &Path, public: &Path, extra: &[&str]) -> Output {
    let mut command = rtgit();
    command
        .current_dir(repo)
        .args(["init", "--open-join", "--name", "Owner", "--key"])
        .arg(public)
        .args(extra);
    command.output().unwrap()
}

fn healthy_workspace() -> (TempDir, TempDir, TempDir, PathBuf) {
    let repo = git_repo();
    let (keys, public) = ssh_keypair();
    let (origin_dir, origin) = bare_origin();
    let output = run_init(
        repo.path(),
        &public,
        &["--local-origin", origin.to_str().unwrap()],
    );
    assert!(
        output.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    configure_signing(repo.path(), &public);
    git(repo.path(), &["add", "-A"]);
    git(
        repo.path(),
        &["commit", "-q", "-S", "-m", "Initialize RTGit"],
    );
    let push = rtgit()
        .current_dir(repo.path())
        .arg("push")
        .output()
        .unwrap();
    assert!(
        push.status.success(),
        "push failed: {}",
        String::from_utf8_lossy(&push.stderr)
    );
    (repo, keys, origin_dir, public)
}

fn doctor(repo: &Path, fix: bool) -> Output {
    let mut command = rtgit();
    command
        .current_dir(repo)
        .args(["doctor", "--offline", "--json"]);
    if fix {
        command.arg("--fix");
    }
    command.output().unwrap()
}

#[test]
fn doctor_healthy_fresh_workspace() {
    let (repo, _keys, _origin, _public) = healthy_workspace();
    let output = doctor(repo.path(), false);
    assert!(
        output.status.success(),
        "doctor failed: {}\n{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["healthy"], json!(true));
    assert_eq!(report["exit_code"], json!(0));
    let ids: Vec<&str> = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|check| check["id"].as_str())
        .collect();
    assert!(ids.contains(&"contracts-dir"));
    assert!(ids.contains(&"origin-configured"));
    assert!(ids.contains(&"enrollment-root-confirmed"));
}

#[test]
fn doctor_fixes_missing_contracts_dir() {
    let (repo, _keys, _origin, _public) = healthy_workspace();
    fs::remove_dir_all(repo.path().join(".rtgit/contracts")).unwrap();
    let before = doctor(repo.path(), false);
    assert_eq!(before.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&before.stdout).unwrap();
    let check = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["id"] == "contracts-dir")
        .unwrap();
    assert_eq!(check["severity"], "warning");

    let fixed = doctor(repo.path(), true);
    assert!(
        fixed.status.success(),
        "doctor --fix failed: {}",
        String::from_utf8_lossy(&fixed.stderr)
    );
    assert!(repo.path().join(".rtgit/contracts/.gitkeep").is_file());
    let after = doctor(repo.path(), false);
    assert!(
        after.status.success(),
        "doctor after fix failed: {}",
        String::from_utf8_lossy(&after.stdout)
    );
}

#[test]
fn doctor_fixes_stale_remote_refs() {
    let (repo, _keys, _origin, _public) = healthy_workspace();
    let (new_dir, new_origin) = bare_origin();
    git(
        repo.path(),
        &["remote", "set-url", "origin", new_origin.to_str().unwrap()],
    );
    let before = doctor(repo.path(), false);
    assert_eq!(before.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&before.stdout).unwrap();
    let check = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["id"] == "stale-remote-refs")
        .unwrap();
    assert_eq!(check["severity"], "warning");

    let fixed = doctor(repo.path(), true);
    let report: Value = serde_json::from_slice(&fixed.stdout).unwrap();
    let check = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["id"] == "stale-remote-refs")
        .unwrap();
    assert_eq!(check["fixed"], json!(true));
    assert_eq!(check["severity"], "ok");
    let refs = Command::new("git")
        .arg("-C")
        .arg(repo.path())
        .args([
            "for-each-ref",
            "--format=%(refname)",
            "refs/remotes/origin/",
        ])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&refs.stdout).trim().is_empty());
    drop(new_dir);
}

#[test]
fn root_enrollment_false_is_rejected_and_true_passes() {
    let false_repo = git_repo();
    let (false_keys, false_public) = ssh_keypair();
    assert!(
        run_init(false_repo.path(), &false_public, &["--no-relay"])
            .status
            .success()
    );
    let registry_path = false_repo.path().join(".rtgit/registry.json");
    let mut registry =
        serde_json::from_str::<Value>(&fs::read_to_string(&registry_path).unwrap()).unwrap();
    registry["participants"][0]["confirmed"] = json!(false);
    fs::write(
        &registry_path,
        serde_json::to_string_pretty(&registry).unwrap() + "\n",
    )
    .unwrap();
    configure_signing(false_repo.path(), &false_public);
    git(false_repo.path(), &["add", "-A"]);
    git(
        false_repo.path(),
        &["commit", "-q", "-S", "-m", "Initialize unconfirmed root"],
    );
    let denied = rtgit()
        .current_dir(false_repo.path())
        .args(["gate", "check", "--range", "HEAD"])
        .output()
        .unwrap();
    assert!(!denied.status.success());
    let stderr = String::from_utf8_lossy(&denied.stderr);
    assert!(stderr.contains("enrollment.root-confirmed"), "{stderr}");
    assert!(stderr.contains("confirmed:true"), "{stderr}");
    drop(false_keys);

    let true_repo = git_repo();
    let (_true_keys, true_public) = ssh_keypair();
    assert!(
        run_init(true_repo.path(), &true_public, &["--no-relay"])
            .status
            .success()
    );
    configure_signing(true_repo.path(), &true_public);
    git(true_repo.path(), &["add", "-A"]);
    git(
        true_repo.path(),
        &["commit", "-q", "-S", "-m", "Initialize confirmed root"],
    );
    let allowed = rtgit()
        .current_dir(true_repo.path())
        .args(["gate", "check", "--range", "HEAD"])
        .output()
        .unwrap();
    assert!(
        allowed.status.success(),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
}

#[test]
fn contract_new_creates_missing_contracts_dir() {
    let repo = git_repo();
    let (_keys, public) = ssh_keypair();
    assert!(
        run_init(repo.path(), &public, &["--no-relay"])
            .status
            .success()
    );
    configure_signing(repo.path(), &public);
    git(repo.path(), &["add", "-A"]);
    git(repo.path(), &["commit", "-q", "-S", "-m", "Initialize"]);
    fs::remove_dir_all(repo.path().join(".rtgit/contracts")).unwrap();
    let session = rtgit()
        .current_dir(repo.path())
        .args(["session", "start"])
        .output()
        .unwrap();
    assert!(session.status.success());
    let output = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "new",
            "--title",
            "No directory",
            "--description",
            "D",
            "--objective",
            "O",
            "--claim",
            "exclusive:directory:src",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(repo.path().join(".rtgit/contracts").is_dir());
}

#[test]
fn init_local_origin_creates_bare_and_sets_origin() {
    let repo = git_repo();
    let (_keys, public) = ssh_keypair();
    let (origin_dir, origin) = bare_origin();
    fs::remove_dir_all(&origin).unwrap();
    git(
        repo.path(),
        &["commit", "--allow-empty", "-q", "-m", "baseline"],
    );
    git(
        repo.path(),
        &["update-ref", "refs/remotes/origin/main", "HEAD"],
    );
    git(
        repo.path(),
        &["remote", "add", "origin", "/nonexistent/old-origin.git"],
    );
    let output = run_init(
        repo.path(),
        &public,
        &[
            "--no-relay",
            "--local-origin",
            origin.to_str().unwrap(),
            "--force",
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(origin.is_dir());
    let url = String::from_utf8_lossy(&git(repo.path(), &["remote", "get-url", "origin"]).stdout)
        .trim()
        .to_string();
    assert_eq!(url, origin.display().to_string());
    let refs = Command::new("git")
        .arg("-C")
        .arg(repo.path())
        .args([
            "for-each-ref",
            "--format=%(refname)",
            "refs/remotes/origin/",
        ])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&refs.stdout).trim().is_empty(),
        "stale refs survived: {}",
        String::from_utf8_lossy(&refs.stdout)
    );
    drop(origin_dir);
}

#[test]
fn push_refuses_stale_tracking_ref() {
    let (repo, _keys, _origin, _public) = healthy_workspace();
    let (new_dir, new_origin) = bare_origin();
    git(
        repo.path(),
        &["remote", "set-url", "origin", new_origin.to_str().unwrap()],
    );
    let output = rtgit()
        .current_dir(repo.path())
        .arg("push")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("stale remote-tracking ref"), "{stderr}");
    assert!(stderr.contains("refs/remotes/origin/main"), "{stderr}");
    assert!(stderr.contains("git update-ref -d"), "{stderr}");
    drop(new_dir);
}

#[test]
fn agent_two_step_enrollment_then_claim_evidence_complete_passes() {
    let (repo, _keys, _origin, owner_public) = healthy_workspace();
    let (agent_keys, agent_public) = ssh_keypair();
    let agent_id = "prt_01ARZ3NDEKTSV4RRFFQ69G5FAV";
    let registry_path = repo.path().join(".rtgit/registry.json");
    let mut registry: Value =
        serde_json::from_str(&fs::read_to_string(&registry_path).unwrap()).unwrap();
    let owner_id = registry["participants"][0]["participant_id"]
        .as_str()
        .unwrap()
        .to_string();
    registry["participants"].as_array_mut().unwrap().push(json!({
        "participant_id": agent_id,
        "type": "ai",
        "name": "Agent",
        "keys": [{
            "algorithm": "ssh",
            "key": fs::read_to_string(&agent_public).unwrap().trim(),
            "fingerprint": "",
            "added_by": owner_id,
        }],
        "capabilities": ["code.read", "code.write", "contract.create", "contract.accept", "contract.verify"],
        "trust": "trusted",
        "status": "active",
        "confirmed": false,
        "enrolled_by": owner_id
    }));
    let fingerprint = String::from_utf8_lossy(
        &Command::new("ssh-keygen")
            .args(["-lf", agent_public.to_str().unwrap()])
            .output()
            .unwrap()
            .stdout,
    )
    .split_whitespace()
    .find(|token| token.starts_with("SHA256:"))
    .unwrap()
    .to_string();
    registry["participants"][1]["keys"][0]["fingerprint"] = json!(fingerprint);
    fs::write(
        &registry_path,
        serde_json::to_string_pretty(&registry).unwrap() + "\n",
    )
    .unwrap();

    // Owner introduces the agent with confirmed:false.
    configure_signing(repo.path(), &owner_public);
    git(repo.path(), &["add", "-A"]);
    git(
        repo.path(),
        &["commit", "-q", "-S", "-m", "Add agent enrollment"],
    );
    assert!(
        rtgit()
            .current_dir(repo.path())
            .arg("push")
            .output()
            .unwrap()
            .status
            .success()
    );

    // Agent confirms with its own pinned key.
    git(repo.path(), &["config", "user.name", "Agent"]);
    git(repo.path(), &["config", "user.email", "agent@example.com"]);
    configure_signing(repo.path(), &agent_public);
    let mut registry: Value =
        serde_json::from_str(&fs::read_to_string(&registry_path).unwrap()).unwrap();
    registry["participants"][1]["confirmed"] = json!(true);
    fs::write(
        &registry_path,
        serde_json::to_string_pretty(&registry).unwrap() + "\n",
    )
    .unwrap();
    git(repo.path(), &["add", "-A"]);
    git(
        repo.path(),
        &["commit", "-q", "-S", "-m", "Acknowledge enrollment"],
    );
    assert!(
        rtgit()
            .current_dir(repo.path())
            .arg("push")
            .output()
            .unwrap()
            .status
            .success()
    );

    // Owner assigns an active contract.
    git(repo.path(), &["config", "user.name", "Owner"]);
    git(repo.path(), &["config", "user.email", "owner@example.com"]);
    configure_signing(repo.path(), &owner_public);
    let session = rtgit()
        .current_dir(repo.path())
        .args(["session", "start"])
        .output()
        .unwrap();
    assert!(session.status.success());
    let session_id = String::from_utf8_lossy(&session.stdout)
        .split_whitespace()
        .find(|token| token.starts_with("ses_"))
        .unwrap()
        .to_string();
    let created = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "new",
            "--active",
            "--session",
            &session_id,
            "--assignee",
            agent_id,
            "--claim",
            "exclusive:directory:work",
            "--title",
            "Agent work",
            "--description",
            "D",
            "--objective",
            "O",
        ])
        .output()
        .unwrap();
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    let contract_id = String::from_utf8_lossy(&created.stdout)
        .split_whitespace()
        .find(|token| token.starts_with("ctr_"))
        .unwrap()
        .to_string();
    assert!(
        rtgit()
            .current_dir(repo.path())
            .arg("push")
            .output()
            .unwrap()
            .status
            .success()
    );

    // Agent pulls, works within the claim, pushes.
    git(repo.path(), &["config", "user.name", "Agent"]);
    git(repo.path(), &["config", "user.email", "agent@example.com"]);
    configure_signing(repo.path(), &agent_public);
    fs::create_dir_all(repo.path().join("work")).unwrap();
    fs::write(repo.path().join("work/feature.txt"), "agent work\n").unwrap();
    git(repo.path(), &["add", "-A"]);
    git(
        repo.path(),
        &["commit", "-q", "-S", "-m", "Implement agent work"],
    );
    let push = rtgit()
        .current_dir(repo.path())
        .arg("push")
        .output()
        .unwrap();
    assert!(
        push.status.success(),
        "{}",
        String::from_utf8_lossy(&push.stderr)
    );

    // Evidence and completion.
    let evidence = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "evidence",
            &contract_id,
            "--name",
            "tests",
            "--command",
            "true",
            "--result",
            "pass",
        ])
        .output()
        .unwrap();
    assert!(
        evidence.status.success(),
        "{}",
        String::from_utf8_lossy(&evidence.stderr)
    );
    let complete = rtgit()
        .current_dir(repo.path())
        .args([
            "contract",
            "transition",
            &contract_id,
            "completed",
            "--push",
        ])
        .output()
        .unwrap();
    assert!(
        complete.status.success(),
        "{}",
        String::from_utf8_lossy(&complete.stderr)
    );

    let doctor = doctor(repo.path(), false);
    assert!(
        doctor.status.success(),
        "{}",
        String::from_utf8_lossy(&doctor.stdout)
    );
    drop(agent_keys);
}
