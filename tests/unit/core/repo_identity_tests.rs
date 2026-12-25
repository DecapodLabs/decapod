// Moved from src/decapod/core/repo_identity.rs
use super::parse_github_repository;

#[test]
fn parses_supported_github_remote_forms() {
    for remote in [
        "git@github.com:DecapodLabs/decapod.git",
        "ssh://git@github.com/DecapodLabs/decapod.git",
        "https://github.com/DecapodLabs/decapod",
    ] {
        assert_eq!(
            parse_github_repository(remote).as_deref(),
            Some("DecapodLabs/decapod")
        );
    }
}

#[test]
fn rejects_non_github_and_ambiguous_remotes() {
    for remote in [
        "git@gitlab.com:DecapodLabs/decapod.git",
        "https://github.com/DecapodLabs/decapod/issues",
        "https://github.com/DecapodLabs/decapod/fork.git",
    ] {
        assert!(parse_github_repository(remote).is_none());
    }
}

#[test]
fn repository_identity_is_canonical_without_a_local_gate() {
    let identity =
        super::resolve_repository_identity_from_remote("git@github.com:DecapodLabs/decapod.git")
            .expect("repository identity");
    assert_eq!(identity.canonical_name, "DecapodLabs/decapod");
    assert_eq!(identity.owner, "DecapodLabs");
    assert_eq!(identity.repository, "decapod");
}

#[test]
fn repository_identity_preserves_fork_boundaries() {
    let identity = super::resolve_repository_identity_from_remote(
        "https://github.com/example/decapod-fork.git",
    )
    .expect("fork identity");
    assert_eq!(identity.canonical_name, "example/decapod-fork");
    assert_ne!(identity.canonical_name, super::DOGFOOD_REPOSITORY);
}

#[test]
fn resolves_forge_agnostic_gitlab_forgejo_gitea_and_self_hosted_remotes() {
    let gitlab_ssh =
        super::resolve_repository_identity_from_remote("git@gitlab.com:acme/platform/service.git")
            .expect("gitlab ssh");
    let gitlab_https = super::resolve_repository_identity_from_remote(
        "https://gitlab.com/acme/platform/service.git",
    )
    .expect("gitlab https");
    assert_eq!(
        gitlab_ssh.canonical_name,
        "gitlab.com/acme/platform/service"
    );
    assert_eq!(gitlab_ssh.owner, "acme/platform");
    assert_eq!(gitlab_ssh.repository, "service");
    assert_eq!(gitlab_ssh.canonical_name, gitlab_https.canonical_name);
    assert_eq!(
        gitlab_ssh.remote_identity_digest(),
        gitlab_https.remote_identity_digest()
    );

    let forgejo =
        super::resolve_repository_identity_from_remote("ssh://git@codeberg.org:2222/team/app.git")
            .expect("forgejo ssh");
    assert_eq!(forgejo.canonical_name, "codeberg.org/team/app");
    assert_eq!(forgejo.owner, "team");
    assert_eq!(forgejo.repository, "app");

    let gitea =
        super::resolve_repository_identity_from_remote("https://git.internal.example/org/kernel")
            .expect("self-hosted https");
    assert_eq!(gitea.canonical_name, "git.internal.example/org/kernel");
    assert!(gitea.remote_identity_digest().starts_with("sha256:"));

    // GitHub HTTPS and SSH share the exact same canonical remote_identity_digest.
    let gh_ssh =
        super::resolve_repository_identity_from_remote("git@github.com:DecapodLabs/decapod.git")
            .unwrap();
    let gh_https =
        super::resolve_repository_identity_from_remote("https://github.com/DecapodLabs/decapod")
            .unwrap();
    assert_eq!(
        gh_ssh.remote_identity_digest(),
        gh_https.remote_identity_digest()
    );

    // Embedded credentials and ambiguous GitHub non-repo URLs remain rejected.
    for bad in [
        "https://user:secret@gitlab.com/acme/service.git",
        "https://github.com/DecapodLabs/decapod/issues",
        "https://gitlab.com/acme/../escape.git",
        "not-a-remote",
    ] {
        assert!(
            super::resolve_repository_identity_from_remote(bad).is_err(),
            "expected `{bad}` to be rejected"
        );
    }
}
