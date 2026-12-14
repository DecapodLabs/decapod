# Workspaces

Decapod workspaces are isolated execution environments that ensure agentic work is performed safely and reproducibly.

## The Isolation Hierarchy

Decapod provides three levels of isolation:

1.  **Branch Isolation:** Every task is performed on a dedicated git branch, preventing accidental mutations to `main`.
2.  **Filesystem Isolation:** Decapod uses **Git Worktrees** to create unique directory structures for every task. This allows multiple agents to work on the same repository concurrently without filesystem collisions.
3.  **Confined Execution & OCI Isolation:** By enabling `container_workspaces` and configuring `[security] enforcement_profile` (`host_mediated` or `oci_confined`) in `.decapod/config.toml`, Decapod pairs worktree isolation with kernel-mediated execution and causal execution witnesses (`decapod action write`, `decapod action exec`). Under `oci_confined`, confined actions run inside rootless OCI containers (`--network=none`, `--cap-drop=ALL`, `--read-only`, `--security-opt=no-new-privileges`) with live runtime inspection (`observed_oci_isolation`). Under `host_mediated`, workspace writes are kernel-witnessed (`observed_host_mediated`) without claiming OS or container sandboxing against unconfined host processes.

## Workspace Lifecycle

- **Acquisition:** Triggered by `decapod workspace ensure`. Decapod calculates the necessary isolation level based on project config.
- **Entry:** The agent `cd`s into the workspace and inspects orientation (`decapod infer orientation`, `decapod action status`). When accepted `[security]` policy requires mandatory mediation, authored changes must pass through `decapod action write` / `decapod action exec` (or `action.admit` -> `action.execute_confined` -> `action.reconcile`) so reconciled causal witnesses participate in `decapod validate`.
- **Promotion:** Once work is verified, `decapod workspace publish` bundles the changes for merging back into the root repository.
- **Eviction:** Completed or abandoned workspaces are automatically cleaned up to save disk space and maintain repository hygiene.

## Why it Matters

Without workspace isolation and causal execution witnesses, multi-agent systems are prone to environment drift, race conditions, and unverified self-reported mutations. Decapod separates branch/worktree separation, host-mediated writes, and rootless OCI container isolation explicitly so assurance claims match the actual boundary enforced (see [Security Guarantee Matrix](../../../security-assurance-matrix.md)).
