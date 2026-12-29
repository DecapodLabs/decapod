use super::*;
use std::process::Command;
use tempfile::TempDir;

fn init_bare_remote(path: &Path) {
    let out = Command::new("git")
        .args(["init", "--bare", "-q", path.to_str().unwrap()])
        .output()
        .expect("git init --bare");
    assert!(
        out.status.success(),
        "git init --bare failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn make_task(id: &str, now: u64) -> FrontierTask {
    FrontierTask {
        id: id.to_string(),
        hash: id.chars().take(6).collect(),
        title: format!("Task {id}"),
        description: String::new(),
        status: "open".to_string(),
        priority: "high".to_string(),
        category: "bugs".to_string(),
        component: "sidecar".to_string(),
        scope: "src/".to_string(),
        dir_path: ".".to_string(),
        owner: String::new(),
        r#ref: String::new(),
        parent_task_id: None,
        due: None,
        one_shot: 0,
        tags: vec![],
        depends_on: Vec::new(),
        blocks: Vec::new(),
        assigned_to: None,
        lease_generation: 0,
        lease_expires_at: None,
        lease_authority: None,
        resource_locks: Vec::new(),
        revision: 1,
        intent_anchor: format!("intent:todo:{id}"),
        created_at: now,
        updated_at: now,
        completed_at: None,
    }
}

fn setup_remote_and_sidecar(
    root: &Path,
    task_id: &str,
    now: u64,
) -> (PathBuf, SidecarStateRepo, SidecarStateRepo) {
    let remote_bare = root.join("remote.decapod.git");
    init_bare_remote(&remote_bare);

    let boot_dir = root.join("boot.decapod");
    let mut boot = SidecarStateRepo::init_or_open(&boot_dir, "sidecar-test", true).unwrap();
    boot.attach_remote_url(remote_bare.to_str().unwrap())
        .unwrap();
    boot.push_bootstrap_refs().unwrap();
    boot.add_task(make_task(task_id, now)).unwrap();

    let agent_dir = root.join("agent.decapod");
    let agent = SidecarStateRepo::clone_partial_from_remote(
        remote_bare.to_str().unwrap(),
        &agent_dir,
        true,
    )
    .unwrap();
    (remote_bare, boot, agent)
}

#[test]
fn provisional_lease_auto_cleaned_on_online_remote_cas_claim() {
    let root = TempDir::new().unwrap();
    let now = 1_800_000_000;
    let (remote_bare, _boot, mut agent) =
        setup_remote_and_sidecar(root.path(), "T-CLAIM-2801", now);

    // Go offline and claim provisionally.
    let unreachable = root.path().join("offline-remote.git");
    agent
        .attach_remote_url(unreachable.to_str().unwrap())
        .unwrap();
    let prov = agent
        .claim_task("T-CLAIM-2801", "agent-a", 600, &[], now)
        .unwrap();
    assert_eq!(prov.authority, LeaseAuthority::LocalProvisionalOffline);
    assert_eq!(agent.list_provisional_leases().unwrap().len(), 1);

    // Reconnect and claim authoritatively via remote CAS.
    agent
        .attach_remote_url(remote_bare.to_str().unwrap())
        .unwrap();
    let online = agent
        .claim_task("T-CLAIM-2801", "agent-a", 600, &[], now + 5)
        .unwrap();
    assert_eq!(online.authority, LeaseAuthority::RemoteCasAuthoritative);

    // Stale provisional ref must be atomically deleted on online claim.
    assert!(
        agent.list_provisional_leases().unwrap().is_empty(),
        "online RemoteCasAuthoritative claim must clean up local provisional lease ref"
    );
}

#[test]
fn provisional_lease_auto_cleaned_on_online_remote_cas_release() {
    let root = TempDir::new().unwrap();
    let now = 1_800_000_100;
    let (remote_bare, _boot, mut agent) =
        setup_remote_and_sidecar(root.path(), "T-RELEASE-2801", now);

    // Claim online first so remote holds an authoritative lease.
    let online = agent
        .claim_task("T-RELEASE-2801", "agent-a", 600, &[], now)
        .unwrap();
    assert_eq!(online.authority, LeaseAuthority::RemoteCasAuthoritative);

    // Simulate a subsequent offline provisional claim creating a local provisional ref.
    let unreachable = root.path().join("offline-remote.git");
    agent
        .attach_remote_url(unreachable.to_str().unwrap())
        .unwrap();
    let prov = agent
        .claim_task("T-RELEASE-2801", "agent-a", 600, &[], now + 2)
        .unwrap();
    assert_eq!(prov.authority, LeaseAuthority::LocalProvisionalOffline);
    assert_eq!(agent.list_provisional_leases().unwrap().len(), 1);

    // Reconnect and release via online remote CAS.
    agent
        .attach_remote_url(remote_bare.to_str().unwrap())
        .unwrap();
    agent
        .release_task_by_actor("T-RELEASE-2801", "agent-a", now + 5)
        .unwrap();

    // Stale provisional ref must be atomically deleted on online release.
    assert!(
        agent.list_provisional_leases().unwrap().is_empty(),
        "online RemoteCasAuthoritative release must clean up local provisional lease ref"
    );
}

#[test]
fn reconcile_provisional_leases_promotes_and_clears_provisional_ref() {
    let root = TempDir::new().unwrap();
    let now = 1_800_000_200;
    let (remote_bare, _boot, mut agent) =
        setup_remote_and_sidecar(root.path(), "T-RECONCILE-2801", now);

    // Go offline and claim provisionally.
    let unreachable = root.path().join("offline-remote.git");
    agent
        .attach_remote_url(unreachable.to_str().unwrap())
        .unwrap();
    let prov = agent
        .claim_task("T-RECONCILE-2801", "agent-a", 600, &[], now)
        .unwrap();
    assert_eq!(prov.authority, LeaseAuthority::LocalProvisionalOffline);
    assert_eq!(agent.list_provisional_leases().unwrap().len(), 1);

    // Reconnect and reconcile provisional leases.
    agent
        .attach_remote_url(remote_bare.to_str().unwrap())
        .unwrap();
    let report = agent.reconcile_provisional_leases(now + 10).unwrap();
    assert_eq!(report.promoted.len(), 1);
    assert_eq!(report.promoted[0].task_id, "T-RECONCILE-2801");
    assert_eq!(
        report.promoted[0].authority,
        LeaseAuthority::RemoteCasAuthoritative
    );
    assert!(report.conflicts.is_empty());
    assert!(
        agent.list_provisional_leases().unwrap().is_empty(),
        "reconcile_provisional_leases must delete promoted provisional ref"
    );
}
