# Workspace Isolation

Workspace isolation is Decapod's primary defense against the "dirty tree" problem and multi-agent environment corruption (see [Workspace Sandboxing](../concepts/workspaces.md)).

## Git Worktrees: The First Line of Defense

By default, `decapod workspace ensure` (see [CLI Reference](../reference/cli.md#workspace-ensure)) creates a **Git Worktree**. Unlike a standard clone, a worktree allows you to have multiple branches checked out simultaneously in different directories while sharing a single `.git` database.

- **Speed:** Creating a worktree is nearly instantaneous.
- **Integrity:** Each workspace is a clean slate. There are no residual build artifacts from other branches.

## Container & Confined Execution Boundaries

When working with multiple agents, untrusted content, or strict security requirements, git worktree separation alone is not an OS process sandbox. Decapod separates five boundary qualifications explicitly (`decapod action matrix`):

- **`observed_oci_isolation` (`[security] enforcement_profile = "oci_confined"`):** Kernel-launched rootless OCI container (`podman`/`docker`) with `--network=none`, `--cap-drop=ALL`, `--read-only`, `--security-opt=no-new-privileges`, canonical workspace mount, live runtime inspection, and a persisted `KernelExecutionWitness`.
- **`observed_host_mediated` (`[security] enforcement_profile = "host_mediated"`):** Kernel-admitted atomic workspace writes with independent SHA-256 readback and causal witness persistence. Explicitly does not claim OS/OCI sandboxing against unconfined host processes.
- **`cooperative_adapter_only` (`[security] enforcement_profile = "cooperative"`):** Compatibility mode or harness hooks editable by the executing principal; mandatory policies refuse silent downgrade to cooperative mode.
- **`simulated_profile`:** Caller-supplied policy/profile dry-runs (`authoritative = false`); can never yield `governed_ready = true`.
- **`unmediated_bypass`:** Direct host tools or raw `git` outside kernel mediation. A daemonless CLI cannot intercept arbitrary host processes; instead, Decapod refuses `governed_ready` and blocks `decapod validate` / `workspace publish` when required causal witnesses are absent or mismatched.

Note that local `POSIX rlimits` are classified as `unsupported` as a substitute for OS or container confinement.

## Managing the Workspace Pool

Use `decapod workspace status` and `decapod action status` to inspect workspace ownership, active security enforcement profile, durable flow taint, and witnessed vs unwitnessed changes.
