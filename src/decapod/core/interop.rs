//! Evidence-backed governance interoperability profile (issues #870/#871).
//!
//! This module is the typed, versioned description of which Decapod governance
//! operations an external harness can actually use, plus a deterministic,
//! fail-closed compatibility negotiation. It is *descriptive only*: a
//! capability declaration is a claim, never an authorization. Verification
//! states must distinguish source coverage from observed execution. This
//! manifest has no authenticated execution-receipt input: source test names
//! never establish `verified` or `failed` conformance.

use serde::{Deserialize, Serialize};
pub mod native_boundary;
pub mod portable_observation;
use std::collections::BTreeSet;

/// Manifest schema version.
pub const INTEROP_MANIFEST_SCHEMA_VERSION: &str = "1.0.0";
/// Stable interoperability profile identifier.
pub const INTEROP_PROFILE_ID: &str = "decapod.interop";
/// Profile version implemented by this build.
pub const INTEROP_PROFILE_VERSION: &str = "v1";
/// All profile versions this build can negotiate.
pub const SUPPORTED_PROFILE_VERSIONS: &[&str] = &["v1"];
/// Extensions this build actually supports in negotiation.
pub const SUPPORTED_EXTENSIONS: &[&str] =
    &["receipts", "interlocks", "projections", "context-capsule"];

/// Conformance test identifiers known to the black-box harness.
///
/// These identify source coverage only. Registration is not evidence that a
/// test executed, passed, or applies to the current binary.
pub const KNOWN_CONFORMANCE_TESTS: &[&str] = &[
    "interop_conformance::discovery_and_negotiation",
    "interop_conformance::authorized_mutation",
    "interop_conformance::denied_mutation",
    "interop_conformance::approval_roundtrip",
    "interop_conformance::session_task_continuity",
    "interop_conformance::stale_evidence",
    "interop_conformance::cli_rpc_parity",
    "interop_conformance::malformed_adversarial",
];

/// Implementation status of a capability. Deliberately separate from the
/// verification state: an operation may be implemented but unverified.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImplementationStatus {
    Implemented,
    Partial,
    IntentionallyNotUsed,
    Planned,
}

impl ImplementationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ImplementationStatus::Implemented => "implemented",
            ImplementationStatus::Partial => "partial",
            ImplementationStatus::IntentionallyNotUsed => "intentionally_not_used",
            ImplementationStatus::Planned => "planned",
        }
    }
}

/// Verification (evidence) state of a capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationState {
    Verified,
    Failed,
    NotRun,
    Stale,
    Unknown,
}

impl VerificationState {
    pub fn as_str(self) -> &'static str {
        match self {
            VerificationState::Verified => "verified",
            VerificationState::Failed => "failed",
            VerificationState::NotRun => "not_run",
            VerificationState::Stale => "stale",
            VerificationState::Unknown => "unknown",
        }
    }
}

/// Evidence attached to a capability entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapabilityEvidence {
    /// Source coverage identifier, not proof of execution.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub conformance_test: String,
    pub state: VerificationState,
    /// Source coverage location (e.g. `tests/interop_conformance.rs::<case>`).
    /// A caller-controlled reference never authenticates a producer or result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_ref: Option<String>,
}

/// Concrete implementation mapping for a capability.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImplementationMapping {
    /// Registered operation name (must be in [`RPC_OPS`]) or a non-RPC surface.
    pub op: String,
    /// Owning module / seam.
    pub module: String,
    /// Supported entrypoints (e.g. `rpc-stdin`, `cli`).
    pub entrypoints: Vec<String>,
    /// Read-only vs mutating classification.
    pub read_only: bool,
    /// Whether a valid session is required before dispatch.
    pub session_required: bool,
}

/// One capability entry in the interoperability manifest.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InteropCapability {
    /// Stable machine-readable id, e.g. `rpc:agent.init` or `transport:mcp`.
    pub id: String,
    /// Surface family: `rpc`, `cli`, `transport`.
    pub surface: String,
    pub implementation_status: ImplementationStatus,
    /// Owning component (module path).
    pub owner_component: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub implementation: Option<ImplementationMapping>,
    pub evidence: CapabilityEvidence,
    /// Human-readable description (not machine-facing).
    pub description: String,
}

/// Deterministic layer declaration in the 4-layer authority hierarchy (#877).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthorityHierarchyEntry {
    pub rank: u8,
    pub layer: String,
    pub authoritative: bool,
    pub description: String,
}

/// Versioned, machine-readable interoperability manifest.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InteropManifest {
    pub schema_version: String,
    pub profile_id: String,
    pub profile_version: String,
    pub reference_implementation: String,
    pub implementation_version: String,
    /// Source-of-authority declaration: this manifest describes; it never
    /// authorizes.
    pub authority_declaration: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_hierarchy: Option<Vec<AuthorityHierarchyEntry>>,
    pub capabilities: Vec<InteropCapability>,
}

/// Per-op dispatch metadata used to build the manifest. `read_only` and
/// `session_required` mirror the RPC gate allowlists in `lib.rs`.
struct OpMeta {
    op: &'static str,
    read_only: bool,
    session_required: bool,
    description: &'static str,
}

// Keep routing registration and manifest metadata in the existing catalog.
// Registration permits routing only; the operation's own authority gates apply.
macro_rules! rpc_catalog {
    ($(OpMeta {
        op: $op:literal,
        read_only: $read_only:literal,
        session_required: $session_required:literal,
        description: $description:literal,
    }),* $(,)?) => {
        /// Registered RPC names, derived from the manifest's operation metadata.
        pub const RPC_OPS: &[&str] = &[$($op),*];
        const OP_META: &[OpMeta] = &[$(OpMeta {
            op: $op,
            read_only: $read_only,
            session_required: $session_required,
            description: $description,
        }),*];
    };
}

rpc_catalog![
    OpMeta {
        op: "agent.init",
        read_only: true,
        session_required: false,
        description: "Agent bootstrap and source-inventory reconciliation",
    },
    OpMeta {
        op: "session.acquire",
        read_only: false,
        session_required: false,
        description: "Acquire a bounded agent session token without plaintext stdout/JSON leakage (#2216)",
    },
    OpMeta {
        op: "session.renew",
        read_only: false,
        session_required: true,
        description: "Renew an active authenticated agent session TTL and optionally rotate secret atomically (#2216)",
    },
    OpMeta {
        op: "workspace.status",
        read_only: true,
        session_required: false,
        description: "Workspace/branch/worktree status",
    },
    OpMeta {
        op: "workspace.ensure",
        read_only: false,
        session_required: false,
        description: "Create isolated governed worktree branch",
    },
    OpMeta {
        op: "workspace.attach",
        read_only: false,
        session_required: true,
        description: "Attach an externally provisioned Git worktree into Decapod authoring custody (#2270)",
    },
    OpMeta {
        op: "workspace.detach",
        read_only: false,
        session_required: true,
        description: "Detach Decapod custody from an externally provisioned worktree while preserving the checkout (#2270)",
    },
    OpMeta {
        op: "workspace.publish",
        read_only: false,
        session_required: true,
        description: "Publish workspace branch (gated by validation and awareness)",
    },
    OpMeta {
        op: "workspace.gc",
        read_only: false,
        session_required: false,
        description: "Inspect or reclaim verified merged workspaces and expired build scratch",
    },
    OpMeta {
        op: "workspace.storage",
        read_only: true,
        session_required: false,
        description: "Measure physical byte accounting, storage amplification, and category breakdown",
    },
    OpMeta {
        op: "workspace.reconcile",
        read_only: false,
        session_required: true,
        description: "Preview or recover managed spec projection and governance conflicts against the accepted base",
    },
    OpMeta {
        op: "todo.add",
        read_only: false,
        session_required: true,
        description: "Create a TODO task as the authenticated agent",
    },
    OpMeta {
        op: "todo.claim",
        read_only: false,
        session_required: true,
        description: "Claim a TODO exclusively as the authenticated agent",
    },
    OpMeta {
        op: "todo.done",
        read_only: false,
        session_required: true,
        description: "Complete a TODO task as the authenticated agent",
    },
    OpMeta {
        op: "todo.list",
        read_only: true,
        session_required: false,
        description: "List TODO tasks read-only",
    },
    OpMeta {
        op: "context.resolve",
        read_only: true,
        session_required: false,
        description: "Resolve governed context for intent",
    },
    OpMeta {
        op: "context.scope",
        read_only: true,
        session_required: false,
        description: "Alias of context.resolve",
    },
    OpMeta {
        op: "context.capsule.query",
        read_only: true,
        session_required: false,
        description: "Query context capsule",
    },
    OpMeta {
        op: "context.evidence.query",
        read_only: true,
        session_required: false,
        description: "Evaluate bounded, typed, read-only evidence-query selection plan with deterministic snapshot and cursor replay",
    },
    OpMeta {
        op: "context.bundle.export",
        read_only: true,
        session_required: true,
        description: "Export portable context bundle",
    },
    OpMeta {
        op: "context.bundle.import",
        read_only: false,
        session_required: true,
        description: "Import context bundle (stale bundles refused)",
    },
    OpMeta {
        op: "context.bindings",
        read_only: true,
        session_required: false,
        description: "List operation bindings",
    },
    OpMeta {
        op: "constitution.get",
        read_only: true,
        session_required: false,
        description: "Read embedded constitution section",
    },
    OpMeta {
        op: "constitution.links.query",
        read_only: true,
        session_required: true,
        description: "Query constitution links",
    },
    OpMeta {
        op: "constitution.links.navigate",
        read_only: true,
        session_required: true,
        description: "Navigate constitution links",
    },
    OpMeta {
        op: "constitution.migrate",
        read_only: false,
        session_required: true,
        description: "Migrate constitution store",
    },
    OpMeta {
        op: "agent.registry.query",
        read_only: true,
        session_required: true,
        description: "Query agent registry/sessions",
    },
    OpMeta {
        op: "specs.refresh",
        read_only: false,
        session_required: true,
        description: "Refresh governed spec fingerprints/manifests",
    },
    OpMeta {
        op: "intent.reconcile",
        read_only: true,
        session_required: false,
        description: "Inspect recorded intent, living-spec references and advisory change impact",
    },
    OpMeta {
        op: "intent.intake",
        read_only: false,
        session_required: true,
        description: "Validate and admit an external intent URI (decapod.intent.intake.v1) with fail-closed prompt-safety evaluation and optional task binding (#2464)",
    },
    OpMeta {
        op: "schema.get",
        read_only: true,
        session_required: false,
        description: "Read entity JSON schema",
    },
    OpMeta {
        op: "data.database.inspect",
        read_only: true,
        session_required: false,
        description: "Inspect repository-local storage with bounded snapshot reads and explicit coverage",
    },
    OpMeta {
        op: "health.inspect",
        read_only: true,
        session_required: false,
        description: "Inspect current proof-derived claim health read-only without refreshing cache or initializing tables (#2194)",
    },
    OpMeta {
        op: "health.list",
        read_only: true,
        session_required: false,
        description: "List a bounded, deterministic, filterable page of current proof-derived claim health read-only (#2194)",
    },
    OpMeta {
        op: "data.compact",
        read_only: false,
        session_required: true,
        description: "Run lossless measured compaction (and optional explicit page reclamation) on canonical decapod.db",
    },
    OpMeta {
        op: "data.database.capabilities",
        read_only: true,
        session_required: true,
        description: "Discover project-opted local agent database maintenance capabilities and policy reason codes",
    },
    OpMeta {
        op: "data.database.maintain.inspect",
        read_only: true,
        session_required: true,
        description: "Governed db.inspect inventory and non-destructive lock snapshot under canonical project opt-in",
    },
    OpMeta {
        op: "data.database.verify",
        read_only: true,
        session_required: true,
        description: "Governed db.verify read-only Dactyl SQLite integrity check under canonical project opt-in",
    },
    OpMeta {
        op: "data.database.backup",
        read_only: false,
        session_required: true,
        description: "Governed db.backup Dactyl online snapshot inside .decapod/backups/ under canonical project opt-in",
    },
    OpMeta {
        op: "data.database.recover",
        read_only: false,
        session_required: true,
        description: "Governed db.recover repair boundary reserved for repository owner authority (#1590)",
    },
    OpMeta {
        op: "data.database.lock.diagnose",
        read_only: true,
        session_required: true,
        description: "Governed db.lock.diagnose non-destructive sidecar lock contention probe",
    },
    OpMeta {
        op: "data.database.lock.retry",
        read_only: false,
        session_required: true,
        description: "Governed db.lock.retry bounded backoff/deadline retry of an authorized safe operation",
    },
    OpMeta {
        op: "data.database.lock.release_own",
        read_only: false,
        session_required: true,
        description: "Governed db.lock.release_own relinquish of an explicitly registered idle current-process lease",
    },
    OpMeta {
        op: "data.database.wal_checkpoint",
        read_only: false,
        session_required: true,
        description: "Governed db.wal.checkpoint bounded non-destructive SQLite PASSIVE WAL checkpoint",
    },
    OpMeta {
        op: "data.database.audit",
        read_only: true,
        session_required: true,
        description: "Read recent redacted append-only agent database maintenance audit records",
    },
    OpMeta {
        op: "store.upsert",
        read_only: false,
        session_required: false,
        description: "Upsert governed store entity",
    },
    OpMeta {
        op: "store.query",
        read_only: true,
        session_required: false,
        description: "Query governed store",
    },
    OpMeta {
        op: "validate.run",
        read_only: true,
        session_required: false,
        description: "Run/read authoritative validation; unsuccessful validation returns non-zero",
    },
    OpMeta {
        op: "scaffold.next_question",
        read_only: true,
        session_required: true,
        description: "Next scaffolding question",
    },
    OpMeta {
        op: "scaffold.apply_answer",
        read_only: false,
        session_required: true,
        description: "Apply scaffolding answer",
    },
    OpMeta {
        op: "scaffold.generate_artifacts",
        read_only: false,
        session_required: true,
        description: "Generate scaffold artifacts",
    },
    OpMeta {
        op: "standards.resolve",
        read_only: true,
        session_required: false,
        description: "Resolve applicable standards",
    },
    OpMeta {
        op: "mentor.obligations",
        read_only: true,
        session_required: true,
        description: "Query mentor obligations",
    },
    OpMeta {
        op: "assurance.evaluate",
        read_only: true,
        session_required: true,
        description: "Evaluate assurance harness",
    },
    OpMeta {
        op: "interop.manifest",
        read_only: true,
        session_required: false,
        description: "This manifest (read-only discovery)",
    },
    OpMeta {
        op: "interop.negotiate",
        read_only: true,
        session_required: false,
        description: "Compatibility negotiation (read-only, never grants authority)",
    },
    OpMeta {
        op: "interop.project",
        read_only: true,
        session_required: false,
        description: "Structured projection of a captured outcome (derived, non-authoritative)",
    },
    OpMeta {
        op: "interop.capability_contracts",
        read_only: true,
        session_required: false,
        description: "Composed service capability contract inspection and drift check (read-only, never grants authority)",
    },
    OpMeta {
        op: "interop.cloud_parity",
        read_only: true,
        session_required: false,
        description: "Versioned Local vs Cloud logical operation and evidence parity matrix inspection (read-only, never grants authority)",
    },
    OpMeta {
        op: "interop.envelope.verify",
        read_only: true,
        session_required: false,
        description: "Verify a 4-plane Governance Envelope v1 under local trust policy without importing authority (read-only)",
    },
    OpMeta {
        op: "interop.drift.check",
        read_only: true,
        session_required: false,
        description: "Two-way dispatcher-vs-manifest-vs-session-guard drift check (#871, read-only)",
    },
    OpMeta {
        op: "interop.registry.query",
        read_only: true,
        session_required: false,
        description: "Query offline capability registry entries and graph validation (#1715, read-only)",
    },
    OpMeta {
        op: "interop.skills.select",
        read_only: true,
        session_required: false,
        description: "Deterministically select admissible skills and compile bounded context bundle (#1716, read-only)",
    },
    OpMeta {
        op: "interop.rules.evaluate",
        read_only: true,
        session_required: false,
        description: "Evaluate typed coding-rule metadata, conflict precedence, and injection rejection (#1725, read-only)",
    },
    OpMeta {
        op: "interop.rules.taxonomy",
        read_only: true,
        session_required: false,
        description: "Export machine-readable 8-domain coding-rule taxonomy and gap analysis matrix (#1724, read-only)",
    },
    OpMeta {
        op: "interop.overlap.classify",
        read_only: true,
        session_required: false,
        description: "Classify concurrent task-scope overlap across 6 semantic states (#878, read-only)",
    },
    OpMeta {
        op: "constitution.overlay.status",
        read_only: true,
        session_required: false,
        description: "Inspect 4-layer constitution authority precedence and organization overlay trust/freshness status (read-only)",
    },
    OpMeta {
        op: "constitution.provider.status",
        read_only: true,
        session_required: false,
        description: "Inspect Kernel Minimum Orientation digest and optional versioned Constitution content provider status (read-only)",
    },
    OpMeta {
        op: "observe.specs",
        read_only: true,
        session_required: false,
        description: "Read-only repository-bounded specs, manifest, governance state, and intent-to-receipt traversal projection",
    },
    OpMeta {
        op: "observe.timeline",
        read_only: true,
        session_required: false,
        description: "Read-only multi-agent activity, custody, witnessed-vs-declared path, and proof timeline projection",
    },
    OpMeta {
        op: "observe.workspace",
        read_only: true,
        session_required: false,
        description: "Read-only consistent Git + SQLite live workspace inventory, workunit activity, and immutable source anchors",
    },
    OpMeta {
        op: "observe.validation_plan",
        read_only: true,
        session_required: false,
        description: "Read-only validation-plan applicability, requirement coverage, joint checks, and constraint relation consistency projection",
    },
    OpMeta {
        op: "observe.pr_manifest",
        read_only: true,
        session_required: false,
        description: "Read-only prospective PR manifest and verified publication correspondence projection",
    },
    OpMeta {
        op: "observe.context_provenance",
        read_only: true,
        session_required: false,
        description: "Read-only redacted provenance for agent context consultations linked to canonical intent lineage",
    },
    OpMeta {
        op: "observe.telemetry",
        read_only: true,
        session_required: false,
        description: "Read-only deterministic time-series execution telemetry projection over governance, trajectory, and trace events",
    },
    OpMeta {
        op: "observe.supervisory",
        read_only: true,
        session_required: false,
        description: "Read-only supervisory re-entry delta over material decisions, assumptions, obligations, proof applicability, and bounded actionable human dependencies (#2053, #2054)",
    },
    OpMeta {
        op: "observe.evidence_ref",
        read_only: true,
        session_required: false,
        description: "Read-only bounded logical evidence reference and historical accepted-branch revision resolution without granting authority or proof (#2127)",
    },
    OpMeta {
        op: "observe.discover",
        read_only: true,
        session_required: false,
        description: "Read-only zero-egress committed-tree repository discovery anchored to (repo_id, commit_sha, hash_alg, branch, tag) (#2458)",
    },
    OpMeta {
        op: "observe.causal_graph",
        read_only: true,
        session_required: false,
        description: "Read-only Commit-Throughline 22-entity 6-stratum Causal SDLC Evidence Graph projection (decapod.causal-graph.v1, #2446)",
    },
    OpMeta {
        op: "observe.ingest",
        read_only: false,
        session_required: true,
        description: "Local-first, zero-egress ingestion of bounded, secret-redacted non-authoritative external SDLC observations (#2446)",
    },
    OpMeta {
        op: "inquisition.impact",
        read_only: true,
        session_required: false,
        description: "Zero-write bounded multi-hop blast-radius inquisition with explicit unmapped-path and structural blind-spot reporting (#2447)",
    },
    OpMeta {
        op: "inquisition.coverage",
        read_only: true,
        session_required: false,
        description: "Zero-write 6-bucket epistemic coverage matrix with exact integer denominators and zero synthetic percentages (#2447)",
    },
    OpMeta {
        op: "inquisition.root_cause",
        read_only: true,
        session_required: false,
        description: "Zero-write domain-agnostic SDLC causal attribution with ranked competing hypotheses and CauseUnknown abstention (#2447)",
    },
    OpMeta {
        op: "inquisition.delivery_chain",
        read_only: true,
        session_required: false,
        description: "Zero-write 8-link end-to-end custody chain grading with deterministic first_broken_link pinning (#2447)",
    },
    OpMeta {
        op: "inquisition.handoff",
        read_only: true,
        session_required: false,
        description: "Zero-write, zero-transcript PortableContextBundle v2 handoff composition (#2447)",
    },
    OpMeta {
        op: "observe.group.convergence",
        read_only: true,
        session_required: false,
        description: "Read-only local-first cross-repo contract convergence and release-train stage evaluation (#2448)",
    },
    OpMeta {
        op: "observe.group.blast_radius",
        read_only: true,
        session_required: false,
        description: "Read-only bounded (<= 4 hops) transitive cross-repo impact projection (#2448)",
    },
    OpMeta {
        op: "observe.group.lineage",
        read_only: true,
        session_required: false,
        description: "Read-only bounded (<= 4 hops) upstream/downstream cross-repo dependency lineage (#2448)",
    },
    OpMeta {
        op: "group.verify_receipt",
        read_only: true,
        session_required: false,
        description: "Verify CrossRepoReceiptRef enforcing grants_downstream_readiness=false non-spoofing invariants (#2448)",
    },
    OpMeta {
        op: "observe.supply_chain",
        read_only: true,
        session_required: false,
        description: "Zero-egress static SBOM and bounded supply-chain observation unit emitter (#2451)",
    },
    OpMeta {
        op: "supply_chain.verify",
        read_only: true,
        session_required: false,
        description: "Verify SLSA/in-toto/Sigstore provenance envelopes under non-collapsing 7-state taxonomy (#2451)",
    },
    OpMeta {
        op: "supply_chain.bind_runtime",
        read_only: true,
        session_required: false,
        description: "Verify observed runtime workload digest against expected accepted release digest (#2451)",
    },
    OpMeta {
        op: "fleet.capsule_drift",
        read_only: true,
        session_required: false,
        description: "Emit ContextCapsuleDriftReceipt detecting base-commit, living-spec, policy, and interface drift (#2455)",
    },
    OpMeta {
        op: "fleet.handoff.verify",
        read_only: true,
        session_required: false,
        description: "Verify bounded (<= 256 KiB) zero-transcript decapod.handoff-envelope.v2 packets with Yielded lease fencing (#2455)",
    },
    OpMeta {
        op: "fleet.postmortem.propose",
        read_only: true,
        session_required: false,
        description: "Generate proposal-only decapod.postmortem.v1 linking incidents to counterexamples, spec diffs, and todos (#2455)",
    },
    OpMeta {
        op: "delivery.policy.evaluate",
        read_only: true,
        session_required: false,
        description: "Evaluate decapod.delivery.policy.v1 effective mode (observe_only | operator_governed_execute | autonomous_hook_delivery) with kill-switch (#2457)",
    },
    OpMeta {
        op: "delivery.executor.dispatch",
        read_only: true,
        session_required: false,
        description: "Admit and scrub a 5-verb BYO delivery executor invocation enforcing observe_only refusal, validate proof, and action admission (#2457)",
    },
    OpMeta {
        op: "delivery.readback.reconcile",
        read_only: true,
        session_required: false,
        description: "Reconcile independent executor readback failing closed to unknown_outcome on transport ambiguity (#2457)",
    },
    OpMeta {
        op: "delivery.receipt.verify",
        read_only: true,
        session_required: false,
        description: "Verify hash-chained decapod.delivery.receipt.v1 ledgers enforcing grants_readiness=false (#2457)",
    },
    OpMeta {
        op: "state.resolve",
        read_only: true,
        session_required: false,
        description: "Resolve current governed state and evidence applicability",
    },
    OpMeta {
        op: "state.diff",
        read_only: true,
        session_required: false,
        description: "Compare governed state projections",
    },
    OpMeta {
        op: "policy.grant.explain",
        read_only: true,
        session_required: false,
        description: "Explain deterministically computed effective operation grant inputs, scope, decision, and reasons",
    },
    OpMeta {
        op: "recovery.plan",
        read_only: true,
        session_required: false,
        description: "Compute deterministic minimal lawful recovery set for compound refusals without expanding authority (#2011)",
    },
    OpMeta {
        op: "counterexample.evaluate",
        read_only: true,
        session_required: false,
        description: "Evaluate a bounded executable counterexample artifact against exact candidate/base/policy bindings without self-authorizing completion (#2010)",
    },
    OpMeta {
        op: "action.admit",
        read_only: false,
        session_required: false,
        description: "Evaluate a versioned harness-independent pre-action admission request against kernel-derived policy/custody with durable daemonless replay protection in decapod.db (#2031)",
    },
    OpMeta {
        op: "action.execute_confined",
        read_only: false,
        session_required: false,
        description: "Execute a previously admitted action strictly through a kernel-controlled isolation boundary (rootless OCI container or atomic host-mediated workspace wrapper), verify live runtime flags, and persist a non-forgeable KernelExecutionWitness in decapod.db (#2031)",
    },
    OpMeta {
        op: "action.reconcile",
        read_only: false,
        session_required: false,
        description: "Reconcile a persisted kernel admission decision against live custody, mandatory kernel-persisted execution witness, independent kernel filesystem/Git readback, and atomic single-winner concurrency control (#2031)",
    },
    OpMeta {
        op: "action.matrix",
        read_only: true,
        session_required: false,
        description: "Return the versioned host enforcement conformance matrix separating observed isolation, host-mediated wrappers, cooperative hooks, simulated profiles, and unsupported boundaries (#2031, #1964)",
    },
    OpMeta {
        op: "action.status",
        read_only: true,
        session_required: false,
        description: "Return accepted security enforcement profile, durable flow taint, causal execution witnesses, and readiness blockers for the current workspace (#2145)",
    },
    OpMeta {
        op: "action.audit",
        read_only: true,
        session_required: false,
        description: "Evaluate the four-question Intent, Custody, Trajectory, and Proof composite invariant against current repository state (#2047, #2145)",
    },
    OpMeta {
        op: "secret.ref.list",
        read_only: true,
        session_required: false,
        description: "List validated zero-plaintext decapod.secret.ref.v1 references from a registry file (#2449)",
    },
    OpMeta {
        op: "secret.ref.inspect",
        read_only: true,
        session_required: false,
        description: "Inspect metadata of one validated zero-plaintext secret reference without exposing secret bytes (#2449)",
    },
    OpMeta {
        op: "secret.ref.drift",
        read_only: true,
        session_required: false,
        description: "Classify deterministic static-vs-target secret drift across all 7 drift classes (#2449)",
    },
    OpMeta {
        op: "ext.verify",
        read_only: true,
        session_required: false,
        description: "Run the adversarial Universal Extension SDK verifier against a decapod.extension-manifest.v1 manifest with optional artifact bytes (#2450, #2764)",
    },
    OpMeta {
        op: "ext.lint",
        read_only: true,
        session_required: false,
        description: "Run author-lint stage only against a decapod.extension-manifest.v1 manifest without runtime authority (#2765)",
    },
    OpMeta {
        op: "ext.admit",
        read_only: true,
        session_required: false,
        description: "Evaluate fail-closed marketplace runtime admission (decapod.marketplace-admission.v1) for a plugin manifest and artifact (#2764)",
    },
    OpMeta {
        op: "marketplace.search",
        read_only: true,
        session_required: false,
        description: "Search public Marketplace plugin listings from the configured endpoint (#2768)",
    },
    OpMeta {
        op: "marketplace.inspect",
        read_only: true,
        session_required: false,
        description: "Inspect a Marketplace listing's targets, carrier compatibility, and manifest (#2768)",
    },
    OpMeta {
        op: "marketplace.login",
        read_only: false,
        session_required: false,
        description: "Start or complete Marketplace browser/device authentication exchange (#2768)",
    },
    OpMeta {
        op: "marketplace.library",
        read_only: true,
        session_required: false,
        description: "List previously acquired Marketplace plugins for the active account (#2768)",
    },
    OpMeta {
        op: "marketplace.restore",
        read_only: false,
        session_required: false,
        description: "Restore previously acquired Marketplace plugins onto this device with fresh verification (#2768)",
    },
    OpMeta {
        op: "marketplace.install",
        read_only: false,
        session_required: false,
        description: "Verify and atomically install a Marketplace plugin outside the repository and sidecar (#2768)",
    },
    OpMeta {
        op: "marketplace.update",
        read_only: false,
        session_required: false,
        description: "Update installed Marketplace plugins with atomic staging rollback on failure (#2768)",
    },
    OpMeta {
        op: "marketplace.pin",
        read_only: false,
        session_required: false,
        description: "Pin or unpin an installed Marketplace plugin version (#2768)",
    },
    OpMeta {
        op: "marketplace.status",
        read_only: true,
        session_required: false,
        description: "Inspect outside-repo Marketplace store state, installed versions, pins, and receipts (#2768)",
    },
    OpMeta {
        op: "marketplace.rollback",
        read_only: false,
        session_required: false,
        description: "Atomically roll back a Marketplace plugin to its prior verified version (#2768)",
    },
    OpMeta {
        op: "marketplace.remove",
        read_only: false,
        session_required: false,
        description: "Remove an installed Marketplace plugin binary while preserving independent offline receipts (#2768)",
    },
    OpMeta {
        op: "marketplace.logout",
        read_only: false,
        session_required: false,
        description: "Clear local Marketplace account session credentials (#2768)",
    },
    OpMeta {
        op: "machines.status",
        read_only: true,
        session_required: false,
        description: "Inspect per-repository machine registration, cached Ed25519 offline lease, and site license status (#2775)",
    },
    OpMeta {
        op: "machines.list",
        read_only: true,
        session_required: false,
        description: "List registered machines from <project>.decapod refs/decapod/machines/* (#2775)",
    },
    OpMeta {
        op: "machines.retire",
        read_only: false,
        session_required: false,
        description: "Monotonically retire a registered machine slot in <project>.decapod (#2775)",
    },
    OpMeta {
        op: "crypto.cbom",
        read_only: true,
        session_required: false,
        description: "Run a zero-write deterministic repository Cryptographic Bill of Materials (decapod.cbom.v1) scan (#2454)",
    },
    OpMeta {
        op: "compliance.check",
        read_only: true,
        session_required: false,
        description: "Evaluate declarative compliance controls and compile an honest 5-state Merkle pack (#2454)",
    },
    OpMeta {
        op: "compliance.verify_pack",
        read_only: true,
        session_required: false,
        description: "Verify a decapod.compliance_pack.v1 Merkle root, inclusion proofs, and verdict honesty offline (#2454)",
    },
    OpMeta {
        op: "cloud.orgs",
        read_only: true,
        session_required: false,
        description: "List verified cloud organizations, org-admin role vs paid-seat status (#215), and paid repo counts",
    },
    OpMeta {
        op: "cloud.members",
        read_only: false,
        session_required: false,
        description: "Inspect and administer cloud organization members, seats, ownership transfers, and project settings",
    },
    OpMeta {
        op: "cloud.invites",
        read_only: false,
        session_required: false,
        description: "List, create, cancel, and accept cloud workspace invitations with secret redaction",
    },
    OpMeta {
        op: "cloud.identity",
        read_only: false,
        session_required: false,
        description: "Prepare, confirm, resolve quarantine, and revoke cloud OAuth provider identity links",
    },
    OpMeta {
        op: "cloud.billing",
        read_only: false,
        session_required: false,
        description: "Mint verified HTTPS billing portal sessions and inspect live usage and spend-cap limits via ResourceLimits",
    },
    OpMeta {
        op: "cloud.enroll",
        read_only: false,
        session_required: false,
        description: "Enroll a repository project into Darkmatter via AccountOperation::RepositoryEnroll",
    },
    OpMeta {
        op: "cloud.admins",
        read_only: false,
        session_required: false,
        description: "List, grant, and revoke orthogonal cloud organization administrators via AccountOperation::OrgAdmins",
    },
    OpMeta {
        op: "cloud.recovery",
        read_only: false,
        session_required: false,
        description: "Inspect, initiate, approve, and cancel cloud organization custody recovery via AccountOperation::OrgRecovery",
    },
    OpMeta {
        op: "cloud.policies",
        read_only: false,
        session_required: false,
        description: "List, inspect, apply, and delete cloud organization policy templates via AccountOperation::PolicyTemplates",
    },
    OpMeta {
        op: "cloud.upgrades",
        read_only: false,
        session_required: false,
        description: "Inspect, request, apply, and cancel cloud organization tenant upgrades via AccountOperation::OrgUpgrades",
    },
    OpMeta {
        op: "cloud.projection.publish",
        read_only: false,
        session_required: false,
        description: "Publish a bounded, schema-versioned revision-bound observation bundle through the admitted Cloud control seam with receipt persistence (#2405)",
    },
    OpMeta {
        op: "cloud.projection.status",
        read_only: true,
        session_required: false,
        description: "Inspect durable revision-bound observation publication obligations, observed source head, and last verified publication (#2405)",
    },
    OpMeta {
        op: "cloud.projection.recover",
        read_only: false,
        session_required: false,
        description: "Recover pending, failed, or unknown revision-bound observation publication obligations chronologically within configured bounds (#2405)",
    },
    OpMeta {
        op: "cloud.projection.readback",
        read_only: true,
        session_required: false,
        description: "Strictly read-only independent server readback of persisted revision-bound observations (#2405)",
    },
    OpMeta {
        op: "verify.lane.capabilities",
        read_only: true,
        session_required: false,
        description: "Offline capability discovery for optional pinned deterministic verification providers (Anneal/Tear) with zero network install or ordinary validate impact (#2380)",
    },
    OpMeta {
        op: "verify.lane.run",
        read_only: false,
        session_required: false,
        description: "Adjudicate and persist a bounded deterministic verification obligation into canonical decapod.db verification events under the 6-class non-collapsing assurance taxonomy (#2380)",
    },
    OpMeta {
        op: "verify.lane.inspect",
        read_only: true,
        session_required: false,
        description: "Inspect canonical deterministic verification-lane evidence records with digest integrity and optional dependency-invalidation applicability checks (#2380)",
    },
    OpMeta {
        op: "verify.lane.replay",
        read_only: true,
        session_required: false,
        description: "Verify deterministic replayability of persisted verification-lane evidence while separating reproducibility from behavioral correctness and never granting release readiness (#2380)",
    },
    OpMeta {
        op: "verify.envelope.evaluate",
        read_only: true,
        session_required: false,
        description: "Evaluate verification depth envelopes (flakiness, mutation/fuzz, hardware-pinned perf, 5-state chaos/DR) and content-addressed AI/ML artifact lineage gates read-only (#2452)",
    },
    OpMeta {
        op: "data_gov.evaluate",
        read_only: true,
        session_required: false,
        description: "Classify SQL/Protobuf/OpenAPI/JSON-Schema/GraphQL evolution diffs and audit metadata-only PII/egress policies with zero row sampling (#2453)",
    },
    OpMeta {
        op: "observe.resource_accounting",
        read_only: true,
        session_required: false,
        description: "Read-only vendor-neutral exact-integer commit-correlated resource metering, FOCUS 1.0 ingestion, and change-point regression analysis (#2453)",
    },
    OpMeta {
        op: "identity.authz.evaluate",
        read_only: true,
        session_required: false,
        description: "Validate Human/Non-Human principal contracts, compositional RBAC/ABAC/ReBAC policies, and zero-secret bidirectional OIDC/SAML/SPIFFE/X.509 federation claims read-only (#2456)",
    },
    OpMeta {
        op: "observe.scorecard",
        read_only: true,
        session_required: false,
        description: "Read-only evidence-backed engineering maturity scorecard evaluation against declarative production-readiness rubrics with exact integer ratios and grants_readiness=false (#2459)",
    },
    OpMeta {
        op: "inquisition.simulate",
        read_only: true,
        session_required: false,
        description: "Deterministic zero-write pre-merge counterfactual impact and what-if simulation kernel emitting non-authoritative decapod.simulation-report.v1 estimates (#2460)",
    },
    OpMeta {
        op: "maintenance.evaluate",
        read_only: true,
        session_required: false,
        description: "Evaluate policy-bounded autonomous maintenance program contracts and candidate proposals with exact-integer budgets, circuit breakers, and auto_merged=false invariants (#2461)",
    },
    OpMeta {
        op: "verify.lane.formal",
        read_only: true,
        session_required: false,
        description: "Verify decapod.formal-proof.v1 machine-checked proof artifacts (Kani/TLA+/Verus/Lean/property-symbolic) with 5-way outcome honesty and guarded-file drift invalidation (#2462)",
    },
    OpMeta {
        op: "attest.verify_upstream",
        read_only: true,
        session_required: false,
        description: "Offline cryptographic verification of federated post-quantum attestations and 30-year hash-chained archival custody seals (#2463)",
    },
    OpMeta {
        op: "auth.status",
        read_only: true,
        session_required: false,
        description: "Inspect enterprise workforce and non-human agent authentication posture read-only with zero writes, zero egress, and zero plaintext tokens (#2483)",
    },
    OpMeta {
        op: "auth.whoami",
        read_only: true,
        session_required: false,
        description: "Inspect canonical decapod.principal.v1 principal identity read-only with fail-closed expiry, revocation, and scope enforcement (#2483)",
    },
    OpMeta {
        op: "config.effective",
        read_only: true,
        session_required: false,
        description: "Inspect merged, strictly read-only effective runtime configuration (decapod.effective-config.v1) with non-secret slot references only (#2483)",
    },
    OpMeta {
        op: "config.external",
        read_only: true,
        session_required: false,
        description: "Resolve declared instance-owned external TOML configuration files without granting governance authority (decapod.external-config.v1, #2602)",
    },
    OpMeta {
        op: "config.preservation",
        read_only: true,
        session_required: false,
        description: "Expose the effective instance-owned path preservation set resolved from accepted local policy (decapod.upgrade.preservation.v1, #2601)",
    },
    OpMeta {
        op: "upgrade.plan",
        read_only: false,
        session_required: false,
        description: "Plan a governed template upgrade preserving accepted instance-owned paths without modifying the working tree (decapod.upgrade.plan.v1, #2601)",
    },
    OpMeta {
        op: "upgrade.verify",
        read_only: true,
        session_required: false,
        description: "Verify a candidate upgrade commit against accepted local preservation policy and upstream source (decapod.upgrade.verify.v1, #2601)",
    },
    OpMeta {
        op: "upgrade.apply",
        read_only: false,
        session_required: false,
        description: "Apply a verified upgrade candidate via fast-forward merge after re-checking base, cleanliness, and preservation invariants (decapod.upgrade.apply.v1, #2601)",
    },
    OpMeta {
        op: "todo.delegation.revoke",
        read_only: false,
        session_required: true,
        description: "Persist a task.delegation.revoke event in events::TODO and fail-close effective grants for the task lineage (#2681)",
    },
    OpMeta {
        op: "peer.request.propose",
        read_only: false,
        session_required: true,
        description: "Propose a bounded non-authoritative scoped peer request in events::TODO without creating custody or granting authority (#2681)",
    },
    OpMeta {
        op: "peer.request.withdraw",
        read_only: false,
        session_required: true,
        description: "Withdraw an open scoped peer request so peers fail closed on revoked scope (#2681)",
    },
    OpMeta {
        op: "peer.request.list",
        read_only: true,
        session_required: true,
        description: "Bounded read-only discovery of scoped peer requests persisted in events::TODO (#2681)",
    },
    OpMeta {
        op: "peer.gap.propose",
        read_only: false,
        session_required: true,
        description: "Record an independent peer gap/obligation proposal in events::TODO (#2681)",
    },
    OpMeta {
        op: "peer.gap.reconcile",
        read_only: true,
        session_required: true,
        description: "Deterministically reconcile concurrent peer gap proposals with provenance, deduplication, and explicit uncertainty (#2681)",
    },
    OpMeta {
        op: "peer.integration.evaluate",
        read_only: true,
        session_required: true,
        description: "Evaluate peer contributions against exact composed candidate (head_sha, tree_sha) and accepted behaviors (#2681)",
    },
    OpMeta {
        op: "peer.impossibility.record",
        read_only: false,
        session_required: true,
        description: "Evaluate and persist a peer impossibility claim (downgrading unsubstantiated claims to hypotheses and keeping substantiated blocked states unresolved, #2681)",
    },
    OpMeta {
        op: "peer.state.recover",
        read_only: true,
        session_required: true,
        description: "Recover bounded peer collaboration progress, withdrawn/revoked scopes, hypotheses, and explicit blocked obligations across cold session replacement (#2681)",
    },
];

/// Source coverage in the black-box suite, independent of whether it ran.
const COVERED_BY_DISCOVERY: &[&str] = &[
    "agent.init",
    "context.resolve",
    "schema.get",
    "interop.manifest",
    "interop.negotiate",
    "interop.project",
];
const COVERED_BY_MUTATION: &[&str] = &["store.upsert", "store.query"];
const COVERED_BY_CONTINUITY: &[&str] = &[
    "workspace.status",
    "context.bundle.export",
    "context.bundle.import",
];

fn evidence_for(op: &str) -> CapabilityEvidence {
    let test = if COVERED_BY_DISCOVERY.contains(&op) {
        "interop_conformance::discovery_and_negotiation"
    } else if COVERED_BY_MUTATION.contains(&op) {
        "interop_conformance::authorized_mutation"
    } else if COVERED_BY_CONTINUITY.contains(&op) {
        "interop_conformance::session_task_continuity"
    } else {
        return CapabilityEvidence {
            conformance_test: String::new(),
            state: VerificationState::NotRun,
            evidence_ref: None,
        };
    };
    CapabilityEvidence {
        conformance_test: test.to_string(),
        state: VerificationState::NotRun,
        evidence_ref: Some(format!("tests/interop_conformance.rs::{test}")),
    }
}

/// Build the built-in manifest, derived from [`RPC_OPS`] so implemented
/// operations cannot silently drift from the dispatch list.
pub fn builtin_manifest() -> InteropManifest {
    let mut capabilities = Vec::new();
    for meta in OP_META {
        capabilities.push(InteropCapability {
            id: format!("rpc:{}", meta.op),
            surface: "rpc".to_string(),
            implementation_status: ImplementationStatus::Implemented,
            owner_component: "src/decapod/lib.rs::rpc_handlers".to_string(),
            implementation: Some(ImplementationMapping {
                op: meta.op.to_string(),
                module: "src/decapod/lib.rs::rpc_handlers".to_string(),
                entrypoints: vec!["rpc-stdin".to_string(), "rpc-http-adapter".to_string()],
                read_only: meta.read_only,
                session_required: meta.session_required,
            }),
            evidence: evidence_for(meta.op),
            description: meta.description.to_string(),
        });
    }
    // CLI surface: implemented, but exercised through the CLI, not RPC.
    capabilities.push(InteropCapability {
        id: "cli:decapod".to_string(),
        surface: "cli".to_string(),
        implementation_status: ImplementationStatus::Implemented,
        owner_component: "src/decapod/cli.rs".to_string(),
        implementation: Some(ImplementationMapping {
            op: "cli".to_string(),
            module: "src/decapod/cli.rs".to_string(),
            entrypoints: vec!["cli".to_string()],
            read_only: false,
            session_required: true,
        }),
        evidence: CapabilityEvidence {
            conformance_test: "interop_conformance::cli_rpc_parity".to_string(),
            state: VerificationState::NotRun,
            evidence_ref: Some("tests/interop_conformance.rs::cli_rpc_parity".to_string()),
        },
        description: "Full clap CLI surface mirroring the governed operations".to_string(),
    });
    // Bounded transport adapters implemented in src/decapod/core/agent_interop.rs (#872/#873).
    // Evidence remains truthfully `not_run` until an observed conformance receipt is projected.
    capabilities.push(InteropCapability {
        id: "transport:mcp".to_string(),
        surface: "transport".to_string(),
        implementation_status: ImplementationStatus::Implemented,
        owner_component: "src/decapod/core/agent_interop/mcp.rs".to_string(),
        implementation: Some(ImplementationMapping {
            op: "mcp.serve".to_string(),
            module: "src/decapod/core/agent_interop/mcp.rs".to_string(),
            entrypoints: vec!["cli:decapod mcp serve".to_string(), "cli:decapod mcp schema".to_string()],
            read_only: false,
            session_required: false,
        }),
        evidence: CapabilityEvidence {
            conformance_test: "agent_interop_conformance::mcp_stdio_roundtrip_and_guards".to_string(),
            state: VerificationState::NotRun,
            evidence_ref: Some("tests/agent_interop_conformance.rs::mcp_stdio_roundtrip_and_guards".to_string()),
        },
        description: "Bounded local stdio MCP JSON-RPC 2.0 server adapter and schema/config exporter (issue #872)".to_string(),
    });
    capabilities.push(InteropCapability {
        id: "transport:a2a".to_string(),
        surface: "transport".to_string(),
        implementation_status: ImplementationStatus::Implemented,
        owner_component: "src/decapod/core/agent_interop/a2a.rs".to_string(),
        implementation: Some(ImplementationMapping {
            op: "a2a.card".to_string(),
            module: "src/decapod/core/agent_interop/a2a.rs".to_string(),
            entrypoints: vec![
                "cli:decapod a2a card".to_string(),
                "cli:decapod a2a handoff".to_string(),
                "cli:decapod a2a serve".to_string(),
                "cli:decapod a2a send".to_string(),
            ],
            read_only: true,
            session_required: false,
        }),
        evidence: CapabilityEvidence {
            conformance_test: "agent_interop_conformance::a2a_agent_card_and_handoff_validation"
                .to_string(),
            state: VerificationState::NotRun,
            evidence_ref: Some(
                "tests/agent_interop_conformance.rs::a2a_agent_card_and_handoff_validation"
                    .to_string(),
            ),
        },
        description:
            "Bounded A2A Agent Card and governed task/handoff envelope validator (issue #873)"
                .to_string(),
    });
    // Explicitly unsupported transports — never advertised as available.
    capabilities.push(InteropCapability {
        id: "transport:acp".to_string(),
        surface: "transport".to_string(),
        implementation_status: ImplementationStatus::IntentionallyNotUsed,
        owner_component: "none".to_string(),
        implementation: None,
        evidence: CapabilityEvidence {
            conformance_test: String::new(),
            state: VerificationState::NotRun,
            evidence_ref: None,
        },
        description: "ACP transport adapter (not implemented)".to_string(),
    });
    InteropManifest {
        schema_version: INTEROP_MANIFEST_SCHEMA_VERSION.to_string(),
        profile_id: INTEROP_PROFILE_ID.to_string(),
        profile_version: INTEROP_PROFILE_VERSION.to_string(),
        reference_implementation: "decapod".to_string(),
        implementation_version: env!("CARGO_PKG_VERSION").to_string(),
        authority_declaration: "Decapod's governed state, session, policy and validation mechanisms are the sole authority. This manifest is a descriptive claim; negotiation is not authorization; conformance results are evidence, not publication proof.".to_string(),
        authority_hierarchy: Some(vec![
            AuthorityHierarchyEntry {
                rank: 1,
                layer: crate::core::org_overlay::LAYER_BINARY_EMBEDDED.to_string(),
                authoritative: true,
                description: "Binary-embedded baseline constitution".to_string(),
            },
            AuthorityHierarchyEntry {
                rank: 2,
                layer: crate::core::org_overlay::LAYER_ORGANIZATION_OVERLAY.to_string(),
                authoritative: true,
                description: "Organization/team overlay selected via explicit config or verified imported bundle".to_string(),
            },
            AuthorityHierarchyEntry {
                rank: 3,
                layer: crate::core::org_overlay::LAYER_REPOSITORY_PROJECT_OVERRIDE.to_string(),
                authoritative: true,
                description: "Repository .decapod/OVERRIDE.md (refuses weakening non_overridable/extend_only org controls)".to_string(),
            },
            AuthorityHierarchyEntry {
                rank: 4,
                layer: crate::core::org_overlay::LAYER_TASK_CONTEXT_PROJECTION.to_string(),
                authoritative: false,
                description: "Task-scoped resolved context projection (never authoritative over Layers 1-3)".to_string(),
            },
        ]),
        capabilities,
    }
}

/// Typed manifest violation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestViolation {
    pub code: String,
    pub capability_id: String,
    pub detail: String,
}

fn violation(code: &str, id: &str, detail: impl Into<String>) -> ManifestViolation {
    ManifestViolation {
        code: code.to_string(),
        capability_id: id.to_string(),
        detail: detail.into(),
    }
}

fn valid_version(v: &str) -> bool {
    let mut parts = v.split('.');
    parts
        .next()
        .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && v.split('.').count() == 3
        && v.split('.')
            .skip(1)
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Validate declarations without promoting them to observed execution.
/// This surface has no authenticated conformance receipt reader, so even a
/// known test plus a credible reference cannot establish `verified`/`failed`.
/// An `implemented` entry requires an
/// implementation mapping whose op is registered; duplicates and malformed
/// declarations are rejected.
pub fn validate_manifest(m: &InteropManifest) -> Result<(), Vec<ManifestViolation>> {
    let mut violations = Vec::new();
    if !valid_version(&m.schema_version) {
        violations.push(violation("invalid_schema_version", "", &m.schema_version));
    }
    if m.profile_id != INTEROP_PROFILE_ID {
        violations.push(violation("invalid_profile_id", "", &m.profile_id));
    }
    if !SUPPORTED_PROFILE_VERSIONS.contains(&m.profile_version.as_str())
        && !m.profile_version.starts_with('v')
    {
        violations.push(violation("invalid_profile_version", "", &m.profile_version));
    }
    let mut seen = BTreeSet::new();
    for cap in &m.capabilities {
        if cap.id.trim().is_empty() {
            violations.push(violation("empty_id", "", "capability id is empty"));
            continue;
        }
        if !seen.insert(cap.id.clone()) {
            violations.push(violation(
                "duplicate_id",
                &cap.id,
                "duplicate capability id",
            ));
        }
        if cap.owner_component.trim().is_empty() {
            violations.push(violation(
                "missing_owner",
                &cap.id,
                "owner_component is empty",
            ));
        }
        match cap.implementation_status {
            ImplementationStatus::Implemented | ImplementationStatus::Partial => {
                match &cap.implementation {
                    None => violations.push(violation(
                        "missing_implementation_mapping",
                        &cap.id,
                        "implemented/partial capability has no implementation mapping",
                    )),
                    Some(mapping) => {
                        if cap.surface == "rpc" && !RPC_OPS.contains(&mapping.op.as_str()) {
                            violations.push(violation(
                                "unknown_implementation_op",
                                &cap.id,
                                format!("op '{}' is not a registered RPC op", mapping.op),
                            ));
                        }
                    }
                }
            }
            ImplementationStatus::Planned | ImplementationStatus::IntentionallyNotUsed => {
                if cap.implementation.is_some() {
                    violations.push(violation(
                        "contradictory_declaration",
                        &cap.id,
                        "planned/intentionally_not_used capability must not carry an implementation mapping",
                    ));
                }
            }
        }
        match cap.evidence.state {
            VerificationState::Verified | VerificationState::Failed => {
                violations.push(violation(
                    "unobserved_conformance",
                    &cap.id,
                    "manifest declarations cannot authenticate executed conformance; retain source coverage as not_run and obtain independently observed current proof",
                ));
                if !KNOWN_CONFORMANCE_TESTS.contains(&cap.evidence.conformance_test.as_str()) {
                    violations.push(violation(
                        "verification_without_admissible_evidence",
                        &cap.id,
                        format!(
                            "state {:?} references unknown conformance test '{}'",
                            cap.evidence.state, cap.evidence.conformance_test
                        ),
                    ));
                }
                if cap
                    .evidence
                    .evidence_ref
                    .as_deref()
                    .is_none_or(str::is_empty)
                {
                    violations.push(violation(
                        "verification_without_evidence_ref",
                        &cap.id,
                        "verified/failed requires evidence_ref",
                    ));
                }
            }
            _ => {}
        }
    }
    if violations.is_empty() {
        Ok(())
    } else {
        Err(violations)
    }
}

/// A named interoperability profile: a composition of existing operations.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub version: String,
    pub required_ops: Vec<String>,
    pub optional_ops: Vec<String>,
    pub description: String,
}

/// Profiles aligned with issue #871. A profile is fully implemented only when
/// every required op is implemented; `profile_status` computes that from the
/// manifest rather than trusting the declaration.
pub fn profiles() -> Vec<Profile> {
    vec![
        Profile {
            id: "read-only-orientation".to_string(),
            version: "v1".to_string(),
            required_ops: vec![
                "agent.init".to_string(),
                "context.resolve".to_string(),
                "schema.get".to_string(),
                "store.query".to_string(),
                "workspace.status".to_string(),
                "interop.manifest".to_string(),
                "interop.negotiate".to_string(),
                "interop.project".to_string(),
            ],
            optional_ops: vec![
                "context.capsule.query".to_string(),
                "context.evidence.query".to_string(),
                "context.bindings".to_string(),
                "constitution.get".to_string(),
                "agent.registry.query".to_string(),
            ],
            description: "Read-only orientation and discovery".to_string(),
        },
        Profile {
            id: "governed-task-execution".to_string(),
            version: "v1".to_string(),
            required_ops: vec![
                "agent.init".to_string(),
                "context.resolve".to_string(),
                "workspace.ensure".to_string(),
                "workspace.status".to_string(),
                "store.upsert".to_string(),
                "store.query".to_string(),
            ],
            optional_ops: vec![
                "workspace.attach".to_string(),
                "workspace.detach".to_string(),
                "context.bundle.export".to_string(),
                "context.bundle.import".to_string(),
            ],
            description: "Governed task execution in an isolated workspace".to_string(),
        },
        Profile {
            id: "handoff-continuity".to_string(),
            version: "v1".to_string(),
            required_ops: vec![
                "context.bundle.export".to_string(),
                "context.bundle.import".to_string(),
                "agent.registry.query".to_string(),
                "workspace.status".to_string(),
            ],
            optional_ops: vec!["context.resolve".to_string()],
            description: "Agent handoff via portable context bundles".to_string(),
        },
        Profile {
            id: "proof-aware-publication".to_string(),
            version: "v1".to_string(),
            required_ops: vec![
                "validate.run".to_string(),
                "workspace.publish".to_string(),
                "specs.refresh".to_string(),
            ],
            optional_ops: vec!["assurance.evaluate".to_string()],
            description: "Proof-gated publication of a workspace branch".to_string(),
        },
        Profile {
            id: "fleet-observation".to_string(),
            version: "v1".to_string(),
            required_ops: vec![
                "agent.registry.query".to_string(),
                "fleet.observe".to_string(),
            ],
            optional_ops: vec![],
            description: "Fleet-wide observation (partial: fleet.observe has no RPC op yet)"
                .to_string(),
        },
    ]
}

/// Computed support status of a profile against a manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileStatus {
    Implemented,
    Partial,
    Unsupported,
}

pub fn profile_status(
    manifest: &InteropManifest,
    profile: &Profile,
) -> (ProfileStatus, Vec<String>) {
    let missing: Vec<String> = profile
        .required_ops
        .iter()
        .filter(|op| {
            manifest
                .capabilities
                .iter()
                .find(|c| c.implementation.as_ref().is_some_and(|m| &m.op == *op))
                .is_none_or(|c| c.implementation_status != ImplementationStatus::Implemented)
        })
        .cloned()
        .collect();
    let status = if missing.is_empty() {
        ProfileStatus::Implemented
    } else if missing.len() == profile.required_ops.len() {
        ProfileStatus::Unsupported
    } else {
        ProfileStatus::Partial
    };
    (status, missing)
}

/// Negotiation request. Unknown fields are rejected so a client cannot smuggle
/// authority (`role`, `admin`, `allow`, ...) into negotiation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NegotiationRequest {
    #[serde(default)]
    pub required_ops: Vec<String>,
    #[serde(default)]
    pub optional_ops: Vec<String>,
    #[serde(default)]
    pub required_extensions: Vec<String>,
    #[serde(default)]
    pub optional_extensions: Vec<String>,
    #[serde(default)]
    pub requested_profile: Option<String>,
    #[serde(default)]
    pub profile_version: Option<String>,
}

/// Typed, deterministic negotiation refusal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum NegotiationRefusal {
    UnsupportedProfileVersion {
        requested: String,
        supported: Vec<String>,
    },
    UnknownProfile {
        profile: String,
    },
    InvalidCapabilityId {
        id: String,
    },
    UnsupportedRequiredOp {
        op: String,
    },
    UnsupportedRequiredExtension {
        extension: String,
    },
    MalformedRequest {
        detail: String,
    },
}

impl NegotiationRefusal {
    pub fn code(&self) -> &'static str {
        "negotiation_refused"
    }
}

/// Successful negotiation outcome. All lists are sorted so the result is
/// independent of the ordering of independent optional inputs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NegotiationOutcome {
    pub negotiated: bool,
    pub profile_id: String,
    pub profile_version: String,
    pub selected_profile: Option<String>,
    pub profile_status: Option<ProfileStatus>,
    pub missing_profile_ops: Vec<String>,
    pub supported_required_ops: Vec<String>,
    pub omitted_optional_ops: Vec<String>,
    pub omitted_optional_extensions: Vec<String>,
    /// Always present: negotiation never grants authority.
    pub authority_note: String,
}

fn is_known_capability_id(manifest: &InteropManifest, id: &str) -> bool {
    manifest.capabilities.iter().any(|c| c.id == id)
        || RPC_OPS.contains(&id)
        || id.starts_with("rpc:")
}

fn is_implemented(manifest: &InteropManifest, op: &str) -> bool {
    let id = if op.starts_with("rpc:") {
        op.to_string()
    } else {
        format!("rpc:{op}")
    };
    manifest
        .capabilities
        .iter()
        .find(|c| c.id == id)
        .is_some_and(|c| c.implementation_status == ImplementationStatus::Implemented)
}

/// Deterministic, fail-closed negotiation. Read-only: it never creates task
/// ownership, approves work, alters policy, or advances validation state.
pub fn negotiate(
    manifest: &InteropManifest,
    request: &NegotiationRequest,
) -> Result<NegotiationOutcome, NegotiationRefusal> {
    // Malformed: duplicates inside a single list.
    for (list, name) in [
        (&request.required_ops, "required_ops"),
        (&request.optional_ops, "optional_ops"),
        (&request.required_extensions, "required_extensions"),
        (&request.optional_extensions, "optional_extensions"),
    ] {
        let mut seen = BTreeSet::new();
        for item in list {
            if !seen.insert(item.clone()) {
                return Err(NegotiationRefusal::MalformedRequest {
                    detail: format!("duplicate entry '{item}' in {name}"),
                });
            }
        }
    }
    // Contradictory: same id required and optional.
    for op in &request.required_ops {
        if request.optional_ops.contains(op) {
            return Err(NegotiationRefusal::MalformedRequest {
                detail: format!("op '{op}' appears in both required_ops and optional_ops"),
            });
        }
    }
    for ext in &request.required_extensions {
        if request.optional_extensions.contains(ext) {
            return Err(NegotiationRefusal::MalformedRequest {
                detail: format!(
                    "extension '{ext}' appears in both required_extensions and optional_extensions"
                ),
            });
        }
    }

    let version = request
        .profile_version
        .clone()
        .unwrap_or_else(|| INTEROP_PROFILE_VERSION.to_string());
    if !SUPPORTED_PROFILE_VERSIONS.contains(&version.as_str()) {
        return Err(NegotiationRefusal::UnsupportedProfileVersion {
            requested: version,
            supported: SUPPORTED_PROFILE_VERSIONS
                .iter()
                .map(|s| s.to_string())
                .collect(),
        });
    }

    let mut selected_profile = None;
    let mut status_of_profile = None;
    let mut missing_profile_ops = Vec::new();
    if let Some(profile_id) = &request.requested_profile {
        let profile = profiles()
            .into_iter()
            .find(|p| &p.id == profile_id)
            .ok_or_else(|| NegotiationRefusal::UnknownProfile {
                profile: profile_id.clone(),
            })?;
        let (status, missing) = profile_status(manifest, &profile);
        selected_profile = Some(profile.id.clone());
        status_of_profile = Some(status);
        missing_profile_ops = missing;
    }

    // Required operations are mandatory: unknown ids and non-implemented ops
    // refuse before any work.
    let mut supported_required_ops = Vec::new();
    for op in &request.required_ops {
        if !is_known_capability_id(manifest, op) {
            return Err(NegotiationRefusal::InvalidCapabilityId { id: op.clone() });
        }
        if !is_implemented(manifest, op) {
            return Err(NegotiationRefusal::UnsupportedRequiredOp { op: op.clone() });
        }
        supported_required_ops.push(op.clone());
    }
    supported_required_ops.sort();

    for ext in &request.required_extensions {
        if !SUPPORTED_EXTENSIONS.contains(&ext.as_str()) {
            return Err(NegotiationRefusal::UnsupportedRequiredExtension {
                extension: ext.clone(),
            });
        }
    }

    // Unknown optional inputs degrade safely and are reported as omitted.
    let mut omitted_optional_ops: Vec<String> = request
        .optional_ops
        .iter()
        .filter(|op| !is_known_capability_id(manifest, op) || !is_implemented(manifest, op))
        .cloned()
        .collect();
    omitted_optional_ops.sort();
    omitted_optional_ops.dedup();
    let mut omitted_optional_extensions: Vec<String> = request
        .optional_extensions
        .iter()
        .filter(|ext| !SUPPORTED_EXTENSIONS.contains(&ext.as_str()))
        .cloned()
        .collect();
    omitted_optional_extensions.sort();
    omitted_optional_extensions.dedup();

    let negotiated = status_of_profile != Some(ProfileStatus::Unsupported)
        && missing_profile_ops.is_empty()
        && request
            .required_ops
            .iter()
            .all(|op| is_implemented(manifest, op));

    Ok(NegotiationOutcome {
        negotiated,
        profile_id: INTEROP_PROFILE_ID.to_string(),
        profile_version: version,
        selected_profile,
        profile_status: status_of_profile,
        missing_profile_ops,
        supported_required_ops,
        omitted_optional_ops,
        omitted_optional_extensions,
        authority_note: "Negotiation is compatibility discovery only; it grants no authority, creates no ownership, and changes no governed state.".to_string(),
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/core/interop_tests.rs"]
mod tests;
