# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.210.0](https://github.com/DecapodLabs/decapod/compare/v0.209.2...v0.210.0) - 2027-01-02

### Fixed

- *(validate,governance)* classify unfetched tags ([#2582](https://github.com/DecapodLabs/decapod/pull/2582)), add audited workstream consolidation ([#2830](https://github.com/DecapodLabs/decapod/pull/2830)), release local slot before remote CI wait ([#2948](https://github.com/DecapodLabs/decapod/pull/2948))

### Other

- stage PR-only verdict fixture, digest, and regression tests ([#2916](https://github.com/DecapodLabs/decapod/pull/2916))

## [0.209.2](https://github.com/DecapodLabs/decapod/compare/v0.209.1...v0.209.2) - 2027-01-02

### Added

- *(validation,governance)* inline CI lease heartbeat ([#2907](https://github.com/DecapodLabs/decapod/pull/2907)), merge spec heading audit ([#2909](https://github.com/DecapodLabs/decapod/pull/2909)), and normalization polish ([#2898](https://github.com/DecapodLabs/decapod/pull/2898))

### Fixed

- *(release)* require checksum sidecars on platform builds without depending on shasum
- *(release)* keep Linux parity probe output owned by the runner ([#2910](https://github.com/DecapodLabs/decapod/pull/2910))
- *(release)* keep releases in draft through verified archive uploads ([#2879](https://github.com/DecapodLabs/decapod/pull/2879))
- *(release)* run release parity container as host uid:gid to fix Linux EXIT cleanup ([#2910](https://github.com/DecapodLabs/decapod/pull/2910))
- *(workspace)* make observe_checkout() git worktree list timeout container/VirtioFS-aware with TIMEOUT_UNDER_LOAD + prune-merged hint ([#2908](https://github.com/DecapodLabs/decapod/pull/2908))

### Other

- *(merge)* fold peer PR #2920 (#2917 stale reflection explanation) preserving ancestry
- *(merge)* fold peer PR #2919 (#2879 draft-gated release) preserving ancestry
- *(merge)* fold peer PR #2918 (#2910 runner-owned parity probe output) preserving ancestry
- *(merge)* sync origin/master e7420da11 (v0.209.1) preserving #2910, #2908, #2907, #2909
- *(merge)* integrate #2907, #2909 and #2898 polish preserving ancestry
- *(governance)* bind release spec reviews to corrected fixture checks
- *(release)* compare historical fixtures against the reviewed predecessor host
- Explain stale reflection when no rounds remain ([#2917](https://github.com/DecapodLabs/decapod/pull/2917))
- *(merge)* sync origin/master 170fc43f (PR #2911) preserving #2910 and #2908
- *(merge)* integrate #2908 load-aware observe_checkout timeout preserving ancestry

## [0.209.1](https://github.com/DecapodLabs/decapod/compare/v0.209.0...v0.209.1) - 2027-01-01

### Other

- *(contributing)* coordinate concurrent pull requests and releases ([#2754](https://github.com/DecapodLabs/decapod/pull/2754))
- reconcile origin/master (3fba1527bbc9) managed spec projections and governance journal
- Reconcile native history with the accepted #2903 merge ([#2872](https://github.com/DecapodLabs/decapod/pull/2872))
- Create initial cloud refs once and preserve a competing opener’s progress ([#2872](https://github.com/DecapodLabs/decapod/pull/2872))
- Stage native Git cloud histories and check observed ref generations ([#2872](https://github.com/DecapodLabs/decapod/pull/2872))

## [0.209.0](https://github.com/DecapodLabs/decapod/compare/v0.208.0...v0.209.0) - 2027-01-01

### Added

- *(release,ci)* activate #2642 docker timeout and #2849 release CLI parity and admit #2879 draft-gated release controller
- *(kernel)* harden intent alignment, stagnation, scope freeze, independence, and sidecar verification history (#2661, #2589, #2588, #2578, #2868)
- *(marketplace)* extend agent-initiated authenticated checkout and durable recovery
- *(policy)* add zero-CLI pre-PR --github-issue contract-transition approval ([#2882](https://github.com/DecapodLabs/decapod/pull/2882)) and 48-byte PKCS#8 v1 tolerance ([#2867](https://github.com/DecapodLabs/decapod/pull/2867))
- *(governance)* scoped containment recovery ([#2880](https://github.com/DecapodLabs/decapod/pull/2880)) and exact selected-handoff pagination ([#2881](https://github.com/DecapodLabs/decapod/pull/2881))
- *(sidecar)* wire verification target/workunit lookups ([#2868](https://github.com/DecapodLabs/decapod/pull/2868)) and align memoria CLI ([#2843](https://github.com/DecapodLabs/decapod/pull/2843))
- *(kernel)* implement validation, custody, sidecar history, signer init, and docs hardening (#2866, #2867, #2868, #2869, #2870, #2871)

### Fixed

- load-aware preflight/git timeouts ([#2901](https://github.com/DecapodLabs/decapod/pull/2901)), canonical local target isolation ([#2682](https://github.com/DecapodLabs/decapod/pull/2682)), HTTP parity timeout ([#2642](https://github.com/DecapodLabs/decapod/pull/2642)), and error-recovery docs (#2882, #2871)
- *(peer-collaboration)* verify all intent-required results are present before discharging shared obligations ([#2895](https://github.com/DecapodLabs/decapod/pull/2895))
- *(merge)* restore assert closing delimiter in validation_history #2868 tests
- *(kernel)* close Round-4 glob, state-freshness, delegation, and conflict-budget findings (#2588, #2578, #2589)
- *(kernel)* close Round-3 adversarial verification findings and reconcile Living Specs (#2661, #2589, #2588, #2578, #2868)
- *(kernel)* close Round-2 adversarial boundary bypasses and reconcile Living Specs (#2661, #2589, #2588, #2578, #2868)
- *(tests)* satisfy clippy::cloned_ref_to_slice_refs in obligation_ledger_tests ([#2589](https://github.com/DecapodLabs/decapod/pull/2589))
- *(marketplace)* box telemetry_summary in CheckoutInitiationOutcome for clippy
- *(storage,entrypoints)* eliminate Plane 4 WAL corruption with forensic CLI recovery ([#2885](https://github.com/DecapodLabs/decapod/pull/2885)) and register 0.206.x entrypoint history ([#2883](https://github.com/DecapodLabs/decapod/pull/2883))
- *(research)* bind Omnigent qualification to public evidence ([#2862](https://github.com/DecapodLabs/decapod/pull/2862))
- *(handoff)* exact scoped task/obligation lookup, pagination, coverage, and intent binding ([#2881](https://github.com/DecapodLabs/decapod/pull/2881))
- *(sidecar)* satisfy clippy::nonminimal_bool and preserve lookup() historical retention
- *(cloud,todo)* emit darkmatter backend label for Memoria Cloud todo envelopes ([#2875](https://github.com/DecapodLabs/decapod/pull/2875))
- *(sidecar,tests)* force non-interactive git prompts ([#2874](https://github.com/DecapodLabs/decapod/pull/2874)) and fix Bazel decapod binary resolution in policy tests

### Other

- *(governance)* reconcile 11-branch consolidation verifier, specs, and reviews
- *(merge)* integrate #2901/#2682 load-aware preflight, canonical-local isolation, and error-recovery docs
- *(merge)* integrate #2868/#2843 sidecar verification parity and memoria CLI routing
- *(merge)* integrate PR #2897 agent-initiated authenticated checkout preserving ancestry
- *(merge)* integrate PR #2898 Formal Factory Ring-0 contracts and #2868 hardening
- *(merge)* integrate P0 #2885/#2883 witness recovery and 0.206.x entrypoint history
- *(merge)* sync with origin/master ([#2896](https://github.com/DecapodLabs/decapod/pull/2896)) and reconcile governance
- *(merge)* integrate origin/master (#2896 / #2881) into Formal Factory branch (#2661, #2589, #2588, #2578, #2868)
- merge origin/master ([#2896](https://github.com/DecapodLabs/decapod/pull/2896)) and reconcile specs
- Merge remote-tracking branch 'origin/master' into agent/agent-sidecar-2868-2843/bend_01mb4t8h76vv0bq4-sidecar-verify-memoria
- sync origin/master (41fe41061) with #2885 and #2883
- *(merge)* sync origin/master 41fe41061 (v0.208.0) and refresh v0.208.0 projections
- *(marketplace)* allow clippy::disallowed_types on loopback mock server helper
- *(merge)* sync with origin/master (v0.208.0), reconcile governance, and refresh projections
- sync origin/master v0.208.0 (9256cefe3) for #2885 and #2883
- Merge v0.208.0 and refresh Decapod release projections ([#2862](https://github.com/DecapodLabs/decapod/pull/2862))
- Merge remote-tracking branch 'origin/master' into agent/decapod-checkout/secu_01mb5evhrh71axm2-agent-checkout
- *(merge)* integrate origin/master (v0.208.0) into #2881 handoff branch
- *(merge)* sync origin/master 70a3a0a78 (PR #2893) and refresh v0.207.1 specs
- sync origin/master (70a3a0a78) with #2885 Plane 4 witness recovery and #2883 0.206.x entrypoint history
- *(merge)* sync origin/master 9f3387661 (PR #2887) and refresh v0.207.1 specs
- Merge accepted Marketplace workflows and preserve Omnigent qualification evidence ([#2862](https://github.com/DecapodLabs/decapod/pull/2862))
- *(merge)* integrate origin/master ([#2893](https://github.com/DecapodLabs/decapod/pull/2893)) into #2881 handoff branch
- *(continuity)* link fresh clones to the verified Omnigent evidence ([#2862](https://github.com/DecapodLabs/decapod/pull/2862))
- *(handoff)* sync docs_cli.rs handoff contract generator with command-contracts.md ([#2881](https://github.com/DecapodLabs/decapod/pull/2881))
- *(merge)* integrate origin/master ([#2887](https://github.com/DecapodLabs/decapod/pull/2887)) into #2881 handoff branch
- Merge remote-tracking branch 'origin/master' into agent/agent-sidecar-2868-2843/bend_01mb4t8h76vv0bq4-sidecar-verify-memoria
- *(merge)* sync origin/master 8c8bdf47b (v0.207.1) and refresh v0.207.1 projections
- *(merge)* sync origin/master b36fc4c78 (PR #2876 memoria-core 0.6.0) and refresh v0.207.0 specs
- *(governance)* merge origin/master (v0.207.0) and update Living Specs for #2866-#2871

## [0.208.0](https://github.com/DecapodLabs/decapod/compare/v0.207.1...v0.208.0) - 2026-12-31

### Fixed

- *(override)* allow trailing HTML comments after closed OVERRIDE.md fences ([#2832](https://github.com/DecapodLabs/decapod/pull/2832))
- *(constitution)* keep built-in offline Constitution and harden OVERRIDE.md custody (#2803, #2767, #2832)

### Other

- Merge the offline constitution update and preserve the Marketplace host contracts
- Isolate marketplace fixture sessions and echo the outer request ID
- Accept bounded plugin JSON on stdin and bind the operation in run receipts to the dispatched request

## [0.207.1](https://github.com/DecapodLabs/decapod/compare/v0.207.0...v0.207.1) - 2026-12-31

### Fixed

- *(deps)* cascade upgrade (memoria-core 0.5.6->0.6.0)

## [0.207.0](https://github.com/DecapodLabs/decapod/compare/v0.206.2...v0.207.0) - 2026-12-30

### Added

- *(validate,release)* add fast local pre-push preflight ([#2848](https://github.com/DecapodLabs/decapod/pull/2848)) and release archive CLI parity gate ([#2849](https://github.com/DecapodLabs/decapod/pull/2849))
- *(workspace,validate)* add prune-merged ([#2845](https://github.com/DecapodLabs/decapod/pull/2845)) and flock validate slot coordination ([#2846](https://github.com/DecapodLabs/decapod/pull/2846))
- *(rpc)* add reversible opt-in context.resolve display projections ([#2822](https://github.com/DecapodLabs/decapod/pull/2822))
- *(host)* SKILL.md preview ([#2765](https://github.com/DecapodLabs/decapod/pull/2765)), time-at-admission & single-flight ([#2768](https://github.com/DecapodLabs/decapod/pull/2768)), governed plugin host, refund & security hold isolation (#2816/#1141/#1144), and #1082 canonical route table
- cold archived-task lookup, closure accounting, exact advice trace, and A->B->A decision reversal (#2811, #2652, #2737, #2494)
- *(kernel)* slim kernel rip-out ([#2803](https://github.com/DecapodLabs/decapod/pull/2803)), Memoria constitution provider ([#2767](https://github.com/DecapodLabs/decapod/pull/2767)), and plugin SDK ([#2766](https://github.com/DecapodLabs/decapod/pull/2766))
- *(marketplace,plugins,machines)* deliver Decapod Wave 2A (#2764, #2765, #2768, #2769, #2775, #2782)
- *(action)* verify narrowly scoped prospective signed assignments

### Fixed

- *(consolidate)* reconcile cross-branch compile, Ring-0 #2494 lineage, config digest, and tests
- *(sidecar)* enforce completion replay idempotency and archived prerequisite verification
- *(security)* resolve sidecar witness DB path in load_local_security_evidence ([#2851](https://github.com/DecapodLabs/decapod/pull/2851))
- *(plugins)* require explicit [plugins].enabled for auto-routing when pins/overrides are preserved ([#2816](https://github.com/DecapodLabs/decapod/pull/2816))
- *(deps)* cascade upgrade (dactyl-db 0.30.2->0.30.3, memoria-core 0.5.3->0.5.6)
- *(tests)* update ecdysis eval_07/07b migration checkpoint assertions for #2773 witness-store consolidation ([#2833](https://github.com/DecapodLabs/decapod/pull/2833))
- *(kernel)* remove dead Command::Decide arm from #2839 merge ([#2803](https://github.com/DecapodLabs/decapod/pull/2803))
- *(governance,ci)* add PR claim for pre-build gate and 2 GiB Linux test hash budget
- *(ci)* restore Ring-0 govern watcher run in assets/tools/source_ci/health.sh
- *(validation)* bound multi-GiB snapshot Git timeouts ([#2817](https://github.com/DecapodLabs/decapod/pull/2817)), owner-authorized Layer B contract transitions ([#2818](https://github.com/DecapodLabs/decapod/pull/2818)), and Go verifier scoping ([#2821](https://github.com/DecapodLabs/decapod/pull/2821))
- *(clippy)* simplify boolean check and group sidecar proof disposition input
- *(kernel)* restore mandatory offline one-shot govern watcher run ([#2803](https://github.com/DecapodLabs/decapod/pull/2803))
- *(sidecar)* record version transitions on activate without SQLite and fail closed on corrupt migration artifacts
- *(todo,verify)* preserve completion/archival semantics and retain sidecar commit-bound proof (#2479, #2781)
- *(gatekeeper)* bound typed binding scans on large release inputs ([#2814](https://github.com/DecapodLabs/decapod/pull/2814))
- *(state,specs)* reconcile offline provisional leases ([#2801](https://github.com/DecapodLabs/decapod/pull/2801)) and improve STALE_SPEC_REVIEW diagnostics ([#2658](https://github.com/DecapodLabs/decapod/pull/2658))
- *(state)* create the first remote frontier and refresh completion queries ([#2800](https://github.com/DecapodLabs/decapod/pull/2800))
- *(sidecar)* disambiguate Wave 2A list_machine_descriptors from PR #2790 list_machines
- *(extensions)* distinguish manifest inspection, artifact integrity and plugin admission ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- *(validation)* bind tracked receipts to project prerequisites
- *(observe)* keep literal source paths and Git history records distinct
- *(action)* retain exact execution references in verified receipt mirrors
- *(todo)* scope observed trajectories to the active governance store
- *(observe)* align evidence-ref inventory and task-only adapter semantics
- *(observe)* bind source history and work claims to observed evidence

### Other

- *(agent)* regenerate config-schema.md via source-built decapod docs build
- *(govern)* finalize Living Specs, manifest, claims, and canonical spec reviews for 24-branch consolidation
- *(merge)* integrate #2856/#2857 research packages
- *(merge)* integrate PR #2835 Wave 2A marketplace and plugin foundation
- *(merge)* integrate #2848 local preflight and #2849 release CLI parity gate
- *(merge)* integrate marketplace plugin host and #2816 disable boundary fix
- *(merge)* integrate Tier 1 slim kernel and Memoria constitution provider
- *(merge)* integrate #2811 cold archive lookup, #2737 knowledge trace, and #2494 decision trace
- *(merge)* integrate #2596 same-generation heartbeat review preservation
- *(merge)* integrate #2572/#2658 advisory context and merge fingerprints
- *(merge)* integrate #2783 fix
- *(merge)* integrate P0 #2851 sidecar witness store path fix
- *(merge)* integrate #2845 workspace prune-merged and #2846 validate slot
- *(merge)* integrate PR #2831 custody and handoff boundaries
- *(merge)* integrate PR #2482 source provenance and checkpoint history
- *(merge)* integrate PR #2484 signed action instructions
- *(merge)* integrate PR #2807 cloud exact knowledge ref
- *(merge)* integrate PR #2808 offline provisional leases
- *(research)* update author research email to ahr@decapodlabs.ai ([#2857](https://github.com/DecapodLabs/decapod/pull/2857))
- *(research)* elevate DL-RES-002 to Authority Is Not Intelligence monograph (#2856, #2857)
- *(merge)* sync origin/master 4d7ee2d38 ([#2850](https://github.com/DecapodLabs/decapod/pull/2850)) and reconcile lockfiles and specs
- Merge origin/master (#2850, 4d7ee2d38) and reconcile reviewed_sources_digest
- *(research)* sync DL-RES-001 title and remove AI disclosure artifacts (#2856, #2857)
- *(merge)* integrate origin/master (4d7ee2d38, #2850) and reconcile governance/specs
- Merge remote-tracking branch 'origin/master' into agent/antigravity-dec-dx-2845-2846/feat_01mb1zcty394wkd2-workspace-prune-validate-slot
- *(govern)* refresh specs, reviews, and checkpoint after master merge 4d7ee2d38 ([#2822](https://github.com/DecapodLabs/decapod/pull/2822))
- Merge remote-tracking branch 'origin/master' into agent/antigravity-2851/bugs_01mb21brhs4hcj75-sidecar-witness-2851
- merge origin/master ([#2850](https://github.com/DecapodLabs/decapod/pull/2850)) and refresh specs
- *(governance)* merge origin/master 4d7ee2d38 and refresh specs
- Integrate current master (4d7ee2d38) and reconcile spec projections (#2668, #2828)
- Integrate current master (4d7ee2d38, #2850) and reconcile spec projections
- *(research)* qualify OpenResearch harness ([#2856](https://github.com/DecapodLabs/decapod/pull/2856)) and draft Omnigent empirical companion ([#2857](https://github.com/DecapodLabs/decapod/pull/2857))
- *(entrypoint)* align lease_state assertions with #2840 expired/released semantics
- *(entrypoint)* align lease_state assertions with PR #2840 work-claim projection ([#2822](https://github.com/DecapodLabs/decapod/pull/2822))
- merge origin/master ([#2840](https://github.com/DecapodLabs/decapod/pull/2840)) and reconcile specs
- Integrate current master (9485e27bd, #2840) and reconcile spec projections
- Merge origin/master (#2840, 9485e27bd) and refresh managed specs
- *(merge)* sync origin/master 9485e27bd ([#2840](https://github.com/DecapodLabs/decapod/pull/2840)) and reconcile living specs
- *(govern)* refresh specs, reviews, and checkpoint after master merge 9485e27bd ([#2822](https://github.com/DecapodLabs/decapod/pull/2822))
- Integrate current master (9485e27bd) and reconcile spec projections (#2668, #2828)
- *(governance)* merge origin/master 9485e27bd and refresh specs
- *(govern)* refresh specs, reviews, and checkpoint after master merge 4dc3c6e12 ([#2822](https://github.com/DecapodLabs/decapod/pull/2822))
- Merge origin/master (4dc3c6e12) and reconcile governance journal ([#2822](https://github.com/DecapodLabs/decapod/pull/2822))
- *(merge)* sync origin/master 4dc3c6e12 ([#2837](https://github.com/DecapodLabs/decapod/pull/2837)) and reconcile living specs
- Merge origin/master (#2837, 4dc3c6e12) and refresh managed specs
- merge origin/master ([#2837](https://github.com/DecapodLabs/decapod/pull/2837)) and reconcile specs
- Integrate current master (4dc3c6e12) and reconcile spec projections (#2668, #2828)
- *(merge)* integrate master ([#2837](https://github.com/DecapodLabs/decapod/pull/2837)) and reconcile governance
- *(governance)* merge origin/master 4dc3c6e12 and refresh specs
- *(marketplace,plugins)* apply cargo fmt for CI Lint (fmt)
- *(intent)* canonical intent-first definition, right to leave, and everyday prompt workflow (#2668, #2828)
- *(merge)* sync origin/master 05cd2b5d4 ([#2839](https://github.com/DecapodLabs/decapod/pull/2839)) and reconcile living specs
- Integrate current master (05cd2b5d4, #2839) and reconcile spec projections
- reconcile origin/master (05cd2b5d4dc7) managed spec projections and governance journal
- Merge origin/master (#2839, 05cd2b5d4) and refresh managed specs
- *(merge)* integrate master ([#2839](https://github.com/DecapodLabs/decapod/pull/2839)) and reconcile governance
- merge origin/master ([#2839](https://github.com/DecapodLabs/decapod/pull/2839)) and reconcile specs
- *(governance)* merge origin/master 05cd2b5d4 and refresh specs
- Preserve sidecar reviews on same-generation heartbeats ([#2596](https://github.com/DecapodLabs/decapod/pull/2596))
- *(native_proof)* align diagnostic unit test hash budget with 2 GiB suite tests
- *(govern)* refresh specs, reviews, and checkpoint after master merge ([#2822](https://github.com/DecapodLabs/decapod/pull/2822))
- Bound advisory context and stabilize reviewed merge fingerprints on the current controller (#2572 #2658)
- Merge origin/master (03b9168d0) and reconcile sidecar version-transition specs
- Integrate current master (03b9168d0) and reconcile spec projections
- Merge origin/master (#2823, 03b9168d0) and bind canonical spec reviews
- merge origin/master ([#2823](https://github.com/DecapodLabs/decapod/pull/2823)) and reconcile specs
- Merge remote-tracking branch 'origin/master' into agent/agy-fix-2801/bugs_01maxfmky3nbjbn7-provisional-lease-2801
- *(merge)* integrate master ([#2823](https://github.com/DecapodLabs/decapod/pull/2823)) and reconcile governance
- *(governance)* merge origin/master 03b9168d0 and re-review specs
- *(merge)* sync origin/master ([#2823](https://github.com/DecapodLabs/decapod/pull/2823)) and refresh specs ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- sync origin/master (#2823 / #2642 Docker timeout) and refresh v0.206.2 specs
- Integrate current master and reconcile reviewed obligations ([#2783](https://github.com/DecapodLabs/decapod/pull/2783))
- Integrate current master and reconcile reviewed obligations ([#2785](https://github.com/DecapodLabs/decapod/pull/2785))
- Merge origin/master (#2823, 03b9168d0) and refresh managed specs
- Integrate current master and reconcile reviewed obligations ([#2795](https://github.com/DecapodLabs/decapod/pull/2795))
- Integrate current master and reconcile reviewed obligations ([#2814](https://github.com/DecapodLabs/decapod/pull/2814))
- reconcile origin/master (03b9168d0929) managed spec projections and governance journal
- merge origin/master ([#2819](https://github.com/DecapodLabs/decapod/pull/2819)) and reconcile specs
- Merge remote-tracking branch 'origin/master' into agent/agy-fix-2801/bugs_01maxfmky3nbjbn7-provisional-lease-2801
- Merge origin/master (#2819, c5faa7c18) and bind canonical spec reviews
- *(governance)* merge origin/master c5faa7c18 and re-review specs
- *(merge)* integrate master ([#2800](https://github.com/DecapodLabs/decapod/pull/2800)) and reconcile governance
- Integrate current master and reconcile reviewed obligations ([#2783](https://github.com/DecapodLabs/decapod/pull/2783))
- Integrate current master and reconcile reviewed obligations ([#2785](https://github.com/DecapodLabs/decapod/pull/2785))
- reconcile origin/master (c5faa7c1867c) managed spec projections and governance journal
- sync origin/master (#2819 initial frontier fix) and refresh v0.206.2 specs
- *(merge)* sync origin/master ([#2819](https://github.com/DecapodLabs/decapod/pull/2819)) and refresh specs ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- Integrate current master and reconcile reviewed obligations ([#2795](https://github.com/DecapodLabs/decapod/pull/2795))
- Integrate current master and reconcile reviewed obligations ([#2642](https://github.com/DecapodLabs/decapod/pull/2642))
- Integrate current master and reconcile reviewed obligations ([#2814](https://github.com/DecapodLabs/decapod/pull/2814))
- sync origin/master (#2813 v0.206.2), refresh projections, and reconcile digest
- *(merge)* sync origin/master (#2813 v0.206.2) and refresh projections ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- reconcile origin/master (a94e084e0f04) managed spec projections and governance journal
- Integrate current master and reconcile reviewed obligations ([#2783](https://github.com/DecapodLabs/decapod/pull/2783))
- Integrate current master and reconcile reviewed obligations ([#2785](https://github.com/DecapodLabs/decapod/pull/2785))
- Integrate current master and reconcile reviewed obligations ([#2795](https://github.com/DecapodLabs/decapod/pull/2795))
- Integrate current master and reconcile reviewed obligations ([#2800](https://github.com/DecapodLabs/decapod/pull/2800))
- Integrate current master and reconcile reviewed obligations ([#2642](https://github.com/DecapodLabs/decapod/pull/2642))
- Merge remote-tracking branch 'origin/master' into agent/agy-fix-2801/bugs_01maxfmky3nbjbn7-provisional-lease-2801
- reconcile origin/master (a94e084e0f04) managed spec projections and governance journal
- *(governance)* merge origin/master 05d1a5efb and refresh v0.206.1 projections
- reconcile origin/master (05d1a5efb5e9) managed spec projections and governance journal
- Keep the upstream single-attempt journal test and sorted exact membership check ([#2805](https://github.com/DecapodLabs/decapod/pull/2805))
- Merge remote-tracking branch 'origin/master' into agent/agy-fix-2801/bugs_01maxfmky3nbjbn7-provisional-lease-2801
- *(merge)* sync origin/master ([#2806](https://github.com/DecapodLabs/decapod/pull/2806)) and refresh specs ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- Integrate current master and reconcile reviewed obligations ([#2783](https://github.com/DecapodLabs/decapod/pull/2783))
- Integrate current master and reconcile reviewed obligations ([#2785](https://github.com/DecapodLabs/decapod/pull/2785))
- Integrate current master and reconcile reviewed obligations ([#2795](https://github.com/DecapodLabs/decapod/pull/2795))
- Integrate current master and reconcile reviewed obligations ([#2800](https://github.com/DecapodLabs/decapod/pull/2800))
- Integrate current master and reconcile reviewed obligations ([#2642](https://github.com/DecapodLabs/decapod/pull/2642))
- Merge remote-tracking branch 'origin/master' into agent/agy-fix-2801/bugs_01maxfmky3nbjbn7-provisional-lease-2801
- sync origin/master (#2806 / #2805 journal lock fix) and refresh v0.206.1 specs
- Integrate the signed journal contention repair from #2805 ([#2642](https://github.com/DecapodLabs/decapod/pull/2642))
- Admit the reviewed Docker lifecycle timeout before workflow activation ([#2642](https://github.com/DecapodLabs/decapod/pull/2642))
- sync origin/master (#2810 v0.206.1), refresh projections, and reconcile digest
- *(merge)* sync origin/master (#2810 v0.206.1) and refresh projections ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- Integrate the signed journal contention repair from #2805 ([#2795](https://github.com/DecapodLabs/decapod/pull/2795))
- Integrate current master and reconcile reviewed obligations ([#2783](https://github.com/DecapodLabs/decapod/pull/2783))
- Integrate current master and reconcile reviewed obligations ([#2785](https://github.com/DecapodLabs/decapod/pull/2785))
- Integrate current master and reconcile reviewed obligations ([#2795](https://github.com/DecapodLabs/decapod/pull/2795))
- Integrate current master and reconcile reviewed obligations ([#2800](https://github.com/DecapodLabs/decapod/pull/2800))
- reconcile origin/master (91d283d099aa) managed spec projections and governance journal
- Integrate current master and reconcile reviewed obligations ([#2800](https://github.com/DecapodLabs/decapod/pull/2800))
- Merge accepted sidecar conflict readback and preserve prerequisite proof checks
- Integrate the signed journal contention repair from #2805 ([#2785](https://github.com/DecapodLabs/decapod/pull/2785))
- Integrate current master and reconcile reviewed obligations ([#2783](https://github.com/DecapodLabs/decapod/pull/2783))
- Integrate current master and reconcile reviewed obligations ([#2785](https://github.com/DecapodLabs/decapod/pull/2785))
- Integrate current master and reconcile reviewed obligations ([#2795](https://github.com/DecapodLabs/decapod/pull/2795))
- sync origin/master (#2809 sidecar claim fix) and refresh v0.206.0 specs
- *(merge)* sync origin/master ([#2809](https://github.com/DecapodLabs/decapod/pull/2809)) and refresh specs ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- Integrate the signed journal contention repair from #2805 ([#2783](https://github.com/DecapodLabs/decapod/pull/2783))
- Integrate the signed journal contention repair from #2805 ([#2800](https://github.com/DecapodLabs/decapod/pull/2800))
- sync origin/master (#2796 v0.206.0), refresh projections, and bind checkpoint + spec reviews
- *(merge)* sync origin/master (#2796 v0.206.0) and refresh projections ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- Integrate current master and reconcile reviewed obligations ([#2795](https://github.com/DecapodLabs/decapod/pull/2795))
- Integrate current master and reconcile reviewed obligations ([#2783](https://github.com/DecapodLabs/decapod/pull/2783))
- Integrate current master and reconcile reviewed obligations ([#2785](https://github.com/DecapodLabs/decapod/pull/2785))
- Integrate current master and reconcile reviewed obligations ([#2800](https://github.com/DecapodLabs/decapod/pull/2800))
- reconcile origin/master (a72d9e2e5cad) managed spec projections and governance journal
- *(governance)* merge origin/master ee4e3c823 and refresh v0.205.0 projections
- Prove policy and release prerequisites and verify exact concurrent attachments
- Merge accepted sidecar consolidation and preserve frontier and custody contracts
- Integrate current master and reconcile reviewed obligations ([#2783](https://github.com/DecapodLabs/decapod/pull/2783))
- Integrate current master and reconcile reviewed obligations ([#2785](https://github.com/DecapodLabs/decapod/pull/2785))
- Integrate current master and reconcile reviewed obligations ([#2795](https://github.com/DecapodLabs/decapod/pull/2795))
- sync origin/master (#2790 local sidecar) and bind checkpoint + spec reviews
- *(merge)* sync origin/master ([#2790](https://github.com/DecapodLabs/decapod/pull/2790)) and refresh specs ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- Read the task and its dependencies together and distinguish unobserved prerequisites
- Require independent evidence for dependency readiness and live custody for resume
- Read one Git worktree inventory during custody recovery
- Expose the workspace reserve and verify local policy and release inputs before use
- *(merge)* sync origin/master ([#2791](https://github.com/DecapodLabs/decapod/pull/2791)) and refresh specs ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- Merge current validation prerequisites and refresh setup and lease contracts
- Integrate current master and reconcile reviewed obligations ([#2783](https://github.com/DecapodLabs/decapod/pull/2783))
- Integrate current master and reconcile reviewed obligations ([#2785](https://github.com/DecapodLabs/decapod/pull/2785))
- Integrate current master and reconcile reviewed obligations ([#2795](https://github.com/DecapodLabs/decapod/pull/2795))
- Require a lease successor and preview local setup without overwriting backups
- Resolve remote knowledge refs without changing repository authority ([#2795](https://github.com/DecapodLabs/decapod/pull/2795))
- Integrate current master and reconcile reviewed obligations ([#2783](https://github.com/DecapodLabs/decapod/pull/2783))
- Integrate current master and reconcile reviewed obligations ([#2785](https://github.com/DecapodLabs/decapod/pull/2785))
- *(merge)* sync origin/master (#2789 v0.205.0) and refresh specs ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- reconcile origin/master (8ffea344cca1) managed spec projections and governance journal
- *(specs)* refresh codebase attestation fingerprints after fmt
- *(merge)* sync origin/master ([#2794](https://github.com/DecapodLabs/decapod/pull/2794)) and refresh specs ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- reconcile origin/master (b13b7243c372) managed spec projections and governance journal
- tighten public documentation boundaries and add selective-disclosure tests
- *(merge)* sync origin/master ([#2793](https://github.com/DecapodLabs/decapod/pull/2793)) and refresh specs ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- *(merge)* sync origin/master ([#2792](https://github.com/DecapodLabs/decapod/pull/2792)) and refresh v0.204.2 projections ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- *(merge)* sync origin/master v0.204.2 and reconcile proof digest ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- *(merge)* sync origin/master ([#2786](https://github.com/DecapodLabs/decapod/pull/2786)) and reconcile specs ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- Integrate sidecar stability changes from #2786 and reconcile verified policy history
- Integrate sidecar stability changes from #2786 and reconcile verified policy history
- Pin the accepted local branch in isolated Git policy views ([#2785](https://github.com/DecapodLabs/decapod/pull/2785))
- Allow agents to merge validated PRs unless accepted policy requires human review ([#2783](https://github.com/DecapodLabs/decapod/pull/2783))
- *(merge)* sync origin/master v0.204.1 and reconcile proof digest ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- *(merge)* sync origin/master and reconcile specs ([#2764](https://github.com/DecapodLabs/decapod/pull/2764))
- Bind sidecar prerequisites to observed tasks and reject missing readiness ([#2479](https://github.com/DecapodLabs/decapod/pull/2479))
- reconcile governed specifications with accepted OverlayFS retirement
- reconcile governed specifications with accepted OverlayFS retirement
- reconcile governed specifications with accepted enterprise authentication
- reconcile governed specifications with accepted enterprise authentication
- *(claim)* compare linked-session custody with persisted lease transitions
- *(governance)* align the generated workspace pin with 0.194.0
- *(governance)* review signed operation evidence after integrating 0.194.0
- refresh source-history qualification against the accepted release
- Merge accepted 0.194.0 metadata into signed action evidence
- Merge master into signed action evidence and reconcile the specification updates
- reconcile source evidence with the accepted observation registry and task adapter
- *(governance)* align release projections and reviews with v0.193.3
- reconcile origin/master (17a517289188) managed spec projections and governance journal
- *(governance)* bind spec reviews to the merged comparison
- *(governance)* reconcile historical observations with accepted release readiness
- *(validation)* record scoped observations and refresh test attestation
- *(work-claim)* reuse the mutable verification fixture

## [0.206.2](https://github.com/DecapodLabs/decapod/compare/v0.206.1...v0.206.2) - 2026-12-28

### Fixed

- *(workspace)* avoid redundant Git discovery during standalone journal writes ([#2805](https://github.com/DecapodLabs/decapod/pull/2805))
- *(todo)* report the observed holder on sidecar claim conflict ([#2799](https://github.com/DecapodLabs/decapod/pull/2799))

### Other

- Integrate the signed journal contention repair from #2805 ([#2799](https://github.com/DecapodLabs/decapod/pull/2799))
- Integrate current master and reconcile reviewed obligations ([#2799](https://github.com/DecapodLabs/decapod/pull/2799))
- Integrate current master and reconcile reviewed obligations ([#2799](https://github.com/DecapodLabs/decapod/pull/2799))
- Integrate current master and reconcile reviewed obligations ([#2799](https://github.com/DecapodLabs/decapod/pull/2799))

## [0.206.1](https://github.com/DecapodLabs/decapod/compare/v0.206.0...v0.206.1) - 2026-12-28

### Fixed

- *(sidecar)* populate assigned_to on todo.claim conflict and align remote CAS tracking

### Other

- reconcile origin/master (v0.206.0 a72d9e2e5) and refresh v0.206.0 projections
- reconcile origin/master ([#2790](https://github.com/DecapodLabs/decapod/pull/2790)) and refresh v0.205.0 specs
- reconcile origin/master ([#2791](https://github.com/DecapodLabs/decapod/pull/2791)) and refresh v0.205.0 specs

## [0.206.0](https://github.com/DecapodLabs/decapod/compare/v0.205.0...v0.206.0) - 2026-12-28

### Added

- *(sidecar,security)* converge local sidecar host store, non-rewind sync, state finalize, and security hardening ([#2773](https://github.com/DecapodLabs/decapod/pull/2773))

### Fixed

- *(sidecar)* initialize sync_interval_secs in SidecarStateRepo::open_cloud
- *(test)* satisfy clippy::cloned_ref_to_slice_refs in dx_validation_2758_2763
- *(ci)* inline pre-push hook for Bazel and repair 4 CI regressions
- *(validate)* resolve #2758-#2763 DX issues and enforce local pre-PR validation

### Other

- Merge remote-tracking branch 'origin/master' into agent/agy-arch-2773/code_01mattkn4vxhjjxw-local-sidecar-2773-v2
- sync origin/master (8ffea344c, v0.205.0) and refresh v0.205.0 projections
- Merge remote-tracking branch 'origin/master' into agent/agy-arch-2773/code_01mattkn4vxhjjxw-local-sidecar-2773-v2
- sync origin/master (b13b7243c, #2794) and refresh living specs
- Merge remote-tracking branch 'origin/master' into agent/agy-arch-2773/code_01mattkn4vxhjjxw-local-sidecar-2773-v2
- sync origin/master (541712643, #2793) and refresh living specs
- Merge remote-tracking branch 'origin/master' into agent/agy-arch-2773/code_01mattkn4vxhjjxw-local-sidecar-2773-v2
- Merge remote-tracking branch 'origin/master' into agent/agy-arch-2773/code_01mattkn4vxhjjxw-local-sidecar-2773-v2
- sync origin/master (b166fd1d2, #2792) and refresh living specs
- Merge remote-tracking branch 'origin/master' into agent/agy-arch-2773/code_01mattkn4vxhjjxw-local-sidecar-2773-v2
- sync origin/master (144df59a6, #2729) and rebind living specs
- *(docs,test)* scrub non-public issue references from public specs and tests
- sync origin/master (34da9d80e, #2784) and rebind living specs
- sync origin/master (642fe469d, v0.204.2) and refresh v0.204.2 projections
- sync origin/master (309e07356, #2786) and rebind living specs
- sync origin/master (dad61577d, v0.204.1)
- sync origin/master (b79eb28c7) and rebind living specs
- *(governance)* sync generated config-schema and record PR claims

## [0.205.0](https://github.com/DecapodLabs/decapod/compare/v0.204.2...v0.205.0) - 2026-12-27

### Added

- *(cloud)* invert crate graph via memoria-core 0.5.0 and unify Darkmatter onto Memoria Cloud ([#2725](https://github.com/DecapodLabs/decapod/pull/2725))
- *(memoria)* embed decapod memoria CLI, expose version/capabilities, and pin memoria-core = "=0.3.0"

### Fixed

- *(deps)* cascade upgrade (dactyl-db 0.30.0->0.30.2, memoria-core 0.5.0->0.5.3)
- *(gatekeeper)* recognize inverted memoria_core::data_handler SQL sinks
- *(native-proof)* materialize and verify measured PATH in execute_commands ([#2776](https://github.com/DecapodLabs/decapod/pull/2776))
- *(docs)* align docs_cli db_maintenance contract with #2720 command-contracts

### Other

- sync origin/master ([#2792](https://github.com/DecapodLabs/decapod/pull/2792)) and refresh specs for #2776
- reconcile origin/master (#2729 embedded decapod memoria CLI)
- sync origin/master ([#2729](https://github.com/DecapodLabs/decapod/pull/2729)) and refresh specs for #2776
- reconcile origin/master (#2786, v0.204.2, #2784) and refresh v0.204.2 projections
- *(merge)* sync origin/master (34da9d80e / PR #2784 cascade v2) with memoria-core 0.5.0
- sync origin/master ([#2784](https://github.com/DecapodLabs/decapod/pull/2784)) and refresh specs/reviews for #2776
- *(merge)* sync origin/master (642fe469d / v0.204.2) with memoria-core 0.5.0
- sync origin/master (#2787 v0.204.2) into Step-2 v2 cascade activation
- *(merge)* sync origin/master (309e07356 / PR #2786 sidecar cutover) with memoria-core 0.5.0
- sync origin/master ([#2786](https://github.com/DecapodLabs/decapod/pull/2786)) into Step-2 v2 cascade activation
- *(release)* activate v2 cross-repo release cascade workflows
- *(merge)* sync origin/master (dad61577d / v0.204.1) and refresh v0.204.1 projections
- reconcile origin/master (#2741 v2 cascade upgrader) with #2725 Part 2 crate-graph inversion
- *(merge)* sync origin/master (b79eb28c7 / PR #2741) and reconcile digest
- *(merge)* sync origin/master (ca18cbc71 / v0.204.0) and refresh v0.204.0 projections
- *(merge)* sync origin/master (edbfeff8f / PR #2742 local-memoria) with memoria-core 0.4.0
- *(merge)* sync origin/master (6d6193074 / v0.203.5) and pin memoria-core = "=0.4.0"
- *(merge)* sync origin/master (55ef4d914 / PR #2730) and wire Command::Version
- *(merge)* sync origin/master (668912ada / v0.203.2) and refresh projections
- *(merge)* sync origin/master (c1f8537ae / PR #2726) and refresh v0.203.1 projections

## [0.204.2](https://github.com/DecapodLabs/decapod/compare/v0.204.1...v0.204.2) - 2026-12-27

### Fixed

- *(sidecar)* guard partial-remote prune & non-rewind frontier ancestry and clean ARCHITECTURE.md ([#2772](https://github.com/DecapodLabs/decapod/pull/2772))
- *(sidecar)* prevent empty-remote prune wipe & N+1 fleet fetch storm, and pin #2736 [state] config

### Other

- sync origin/master (#2777 v0.204.1) and refresh specs for #2736/#2772
- sync origin/master ([#2741](https://github.com/DecapodLabs/decapod/pull/2741)) and refresh specs for #2736/#2772

## [0.204.1](https://github.com/DecapodLabs/decapod/compare/v0.204.0...v0.204.1) - 2026-12-26

### Fixed

- *(release)* enforce memoria->dactyl cascade upgrader and admit v2 cascade workflows

### Other

- sync origin/master (#2743 v0.204.0) and reconcile reviewed_sources_digest
- reconcile origin/master ([#2742](https://github.com/DecapodLabs/decapod/pull/2742)) into Step-2 cascade activation
- *(release)* activate Step-2 cross-repo release cascade workflows

## [0.204.0](https://github.com/DecapodLabs/decapod/compare/v0.203.5...v0.204.0) - 2026-12-26

### Added

- *(backend)* converge local backend onto Memoria sidecar ([#2725](https://github.com/DecapodLabs/decapod/pull/2725))

## [0.203.5](https://github.com/DecapodLabs/decapod/compare/v0.203.4...v0.203.5) - 2026-12-26

### Other

- *(cascade)* incorporate origin/master bff33ef61 (v0.203.4) and refresh digest
- *(cascade)* incorporate origin/master (5a21b4f8c7) and scope PR to Step-1 controller admission
- *(release)* wire cross-repo cascade emitter and downstream dependency auto-updater

## [0.203.4](https://github.com/DecapodLabs/decapod/compare/v0.203.3...v0.203.4) - 2026-12-26

### Fixed

- *(govern,proof)* harden Dual-Root verifier scoping, suite-runner test closure, verifier rollback gating, and promotion separation ([#2587](https://github.com/DecapodLabs/decapod/pull/2587))

## [0.203.3](https://github.com/DecapodLabs/decapod/compare/v0.203.2...v0.203.3) - 2026-12-25

### Fixed

- *(docs)* align docs_cli.rs command-contracts generator with #2720 text
- *(cloud,docs)* align Darkmatter Pro CLI enrollment URLs and scrub dead routes
- *(cli,container,docs)* support --version/-V/version ([#2702](https://github.com/DecapodLabs/decapod/pull/2702)), fix local container candidate recovery & AND-list exit propagation ([#2706](https://github.com/DecapodLabs/decapod/pull/2706)), and order Homebrew before Cargo in quickstart

### Other

- incorporate origin/master (55ef4d914 / PR #2730) and refresh managed projections
- incorporate origin/master (668912ada / v0.203.2) and refresh managed projections
- incorporate origin/master (668912ada / v0.203.2) and refresh managed projections
- incorporate origin/master (c1f8537ae / PR #2726) and bind full-scope task
- incorporate origin/master (c1f8537ae / PR #2726) and refresh managed specs
- incorporate origin/master (1283cb4ba / v0.203.1) and refresh managed projections
- incorporate origin/master (1283cb4ba / PR #2724 v0.203.1) and refresh projections
- incorporate origin/master (926327670 / PR #2707) and refresh managed specs
- incorporate origin/master (926327670 / PR #2707) and refresh projections
- incorporate origin/master (2e11ec9f9 / PR #2723 v0.203.0) and refresh projections
- incorporate origin/master (2e11ec9f9 / v0.203.0), refresh managed projections, and bind canonical reviews
- incorporate origin/master (eccc37bb4 / PR #2711), refresh specs, and bind canonical reviews
- incorporate origin/master (eccc37bb4 / PR #2711) and refresh projections
- incorporate origin/master (ebaa5ddbf / PR #2719 v0.202.0) and refresh projections
- incorporate origin/master (ebaa5ddbf / v0.202.0), refresh specs, and bind canonical reviews
- incorporate origin/master (83b7502e2 / PR #2721) and refresh projections
- incorporate origin/master (83b7502e2 / PR #2721), refresh specs, and bind canonical reviews

## [0.203.2](https://github.com/DecapodLabs/decapod/compare/v0.203.1...v0.203.2) - 2026-12-25

### Fixed

- *(test)* use fresh agent ID for root session negative control in #2720
- *(test)* scope #2720 test sessions and record spec reviews
- *(db)* resolve local operator data db recover bootstrap deadlock and governed archive parent mismatch ([#2720](https://github.com/DecapodLabs/decapod/pull/2720))

### Other

- *(merge)* sync origin/master (1283cb4ba / v0.203.1) and refresh v0.203.1 projections
- *(merge)* sync origin/master (926327670) and refresh v0.203.0 projections
- incorporate origin/master (2e11ec9f9 / v0.203.0)
- incorporate origin/master (eccc37bb4 / PR #2711) and refresh v0.202.0 projections
- incorporate origin/master (ebaa5ddbf / v0.202.0) and refresh projections
- incorporate origin/master (83b7502e2 / PR #2721) and refresh projections

## [0.203.1](https://github.com/DecapodLabs/decapod/compare/v0.203.0...v0.203.1) - 2026-12-25

### Added

- *(onboarding,docs)* one-command Homebrew install, agent-first onboarding ([#2710](https://github.com/DecapodLabs/decapod/pull/2710)), product field guide, and decapod onboarding CLI

### Fixed

- *(docs-sync)* pass session password via stdin in docs_autosync_governed.sh

### Other

- *(merge)* sync origin/master (2e11ec9f9 / v0.203.0) and refresh projections
- *(merge)* sync origin/master (eccc37bb4 / PR #2711)
- *(merge)* sync origin/master (ebaa5ddbf / v0.202.0) and refresh projections
- *(merge)* sync origin/master (83b7502e2 / PR #2721)
- *(merge)* sync origin/master (024c69f84 / PR #2713)
- *(merge)* sync origin/master (e82b70d02 / PR #2718)
- *(merge)* sync origin/master (48387cc3d / v0.201.2) and refresh projections
- *(merge)* sync origin/master (216ec140b / PR #2714)
- sync origin/master (31895f41c / PR #2684)
- sync origin/master (3c1ec2637 / PR #2689 v0.201.0)
- sync origin/master (d4d77368f / PR #2698)
- sync origin/master (4e3459f3c / PR #2699)
- make Homebrew the primary installation method across README and docs

## [0.203.0](https://github.com/DecapodLabs/decapod/compare/v0.202.0...v0.203.0) - 2026-12-25

### Added

- *(eval)* deterministic failure families and exact occurrence preservation ([#2696](https://github.com/DecapodLabs/decapod/pull/2696))
- *(eval)* qualify #2696 regression scenario fixtures, replay honesty, holdout isolation, and advisory graders

### Other

- sync origin/master (ebaa5ddbf / PR #2719 v0.202.0) and refresh projections ([#2696](https://github.com/DecapodLabs/decapod/pull/2696))
- sync origin/master (83b7502e2 / PR #2721) and reconcile specs ([#2696](https://github.com/DecapodLabs/decapod/pull/2696))
- sync origin/master (024c69f84 / v0.201.2 + PR #2713) and reconcile specs ([#2696](https://github.com/DecapodLabs/decapod/pull/2696))
- sync origin/master (f2ca05362 / PR #2709 v0.201.1) and refresh projections
- sync origin/master (31895f41c / PR #2684)
- sync origin/master (3c1ec2637 / PR #2689 v0.201.0)
- sync origin/master (d4d77368f / PR #2698)
- sync origin/master (4e3459f3c / PR #2699)

## [0.202.0](https://github.com/DecapodLabs/decapod/compare/v0.201.2...v0.202.0) - 2026-12-25

### Added

- *(assurance,docs)* add #2703 crypto/mutation replay harness, #2704 empirical report, and editorial/brand doctrine
- *(admission)* add detached cryptographic admission receipt verification and offline CLI

### Fixed

- *(session)* handle DECAPOD_SESSION_PASSWORD without stdout echo and re-bind spec reviews
- *(session)* bind explicit DECAPOD_SESSION_PASSWORD on fresh acquire and re-bind spec reviews
- *(ci,specs)* bind canonical spec reviews and password-stdin session in docs_autosync

### Other

- incorporate origin/master (024c69f84 / PR #2713) and refresh projections
- incorporate origin/master (e82b70d02 / PR #2718)
- incorporate origin/master (e82b70d02 / PR #2718) and refresh projections
- incorporate origin/master (48387cc3d / PR #2714 + #2715 v0.201.2)
- merge origin/master 48387cc3d (v0.201.2) and refresh projections
- *(decapod)* refresh managed projections and spec reviews for v0.201.2
- merge origin/master 216ec140b ([#2714](https://github.com/DecapodLabs/decapod/pull/2714)) and re-bind canonical spec reviews
- *(specs)* refresh repo signal fingerprint after test fix
- *(governance)* merge origin/master (f2ca05362, v0.201.1) and reconcile specs
- merge origin/master f2ca05362 (v0.201.1) and re-bind canonical spec reviews
- merge origin/master f2ca05362 (v0.201.1) and refresh projections
- use lowercase brew install decapodlabs/tap/decapod for docs portal test parity
- merge origin/master 31895f41c ([#2684](https://github.com/DecapodLabs/decapod/pull/2684)) and re-bind canonical spec reviews
- merge origin/master 3c1ec2637 (v0.201.0) and re-bind canonical spec reviews
- keep decapod.BUILD.bzl untouched and resolve repo root via CARGO_MANIFEST_DIR
- merge origin/master d4d77368f and re-bind canonical spec reviews
- reconcile #2700 sponsorship, #2672 docs parity, and external-review readiness

## [0.201.2](https://github.com/DecapodLabs/decapod/compare/v0.201.1...v0.201.2) - 2026-12-24

### Added

- *(release)* add permanent 6-channel convergence gates and exact-version CI installer ([#2675](https://github.com/DecapodLabs/decapod/pull/2675))

### Fixed

- *(release)* add curl TLS 1.3 fallback for verify_release_convergence.py on macOS LibreSSL

### Other

- incorporate origin/master (f2ca05362 / PR #2709 v0.201.1)
- sync origin/master (31895f41c / PR #2684)
- sync origin/master (3c1ec2637 / PR #2689 v0.201.0)
- sync origin/master (d4d77368f / PR #2698)
- sync origin/master (4e3459f3c / PR #2699)

## [0.201.1](https://github.com/DecapodLabs/decapod/compare/v0.201.0...v0.201.1) - 2026-12-24

### Added

- *(admission)* qualify signed PR batches and guard exact aggregate evidence (#2636, #2637, #2638)

### Other

- Merge #2689 and reconcile batch evidence
- Merge #2698 and reconcile batch evidence
- Merge #2699 and reconcile batch evidence
- Merge #2690 and reconcile batch evidence
- Merge #2695 and reconcile batch evidence
- Merge #2692 and reconcile batch evidence
- Merge #2685 and reconcile batch evidence
- Merge #2687 and reconcile batch evidence
- Merge #2683 and reconcile batch evidence
- Merge #2670 and reconcile batch evidence
- Merge #2665 and reconcile batch evidence
- Merge #2669 and reconcile batch evidence
- Merge #2667 and reconcile batch evidence
- Merge #2659 and reconcile batch evidence
- Merge #2666 and reconcile batch evidence
- Merge release #2664 and record the guarded publication trial
- Merge #2663 and reconcile signed admission evidence on current master
- *(admission)* race workers on current master and fence custody on recovery
- Merge release #2640 and refresh batch admission evidence
- Merge accepted #2644 and reconcile batch evidence against current master

## [0.201.0](https://github.com/DecapodLabs/decapod/compare/v0.200.0...v0.201.0) - 2026-12-23

### Added

- Validate a committed local container candidate with `auto container run --local-only --candidate` when the accepted policy denies database backup. The runner checks the claimed branch and evaluates policy against the accepted base (#2685).
- Support collaboration between independent principals without a central manager (#2687).

### Changed

- Run state-backed tasks against the Git sidecar and use the published memoria-core 0.2.0 package (#2692).
- Enforce delegated task limits during action admission. Descriptive metadata cannot grant authority (#2695).

### Fixed

- Keep state-backed knowledge and policy operations on the Git sidecar and strengthen migration checks (#2698).

- Recognize temporary container store snapshots during validation and bound the outer timeout using the proof budget (#2699).

- Report incompatible container snapshot requirements during initialization and return a failing exit status when preparation is blocked. Keep the task and worktree available for recovery (#2683, #2685).

## [0.200.0](https://github.com/DecapodLabs/decapod/compare/v0.199.0...v0.200.0) - 2026-12-22

### Added

- *(cli)* wire init --backend state bootstrap and changelog_reader crates.io update check
- *(docs)* implement embedded binary changelog_reader (decapod docs changelog)
- *(entrypoints)* wire changelog_reader and crates.io update check into agent templates
- *(build)* embed gzipped recent CHANGELOG.md releases in compiled binary
- *(dactyl)* fail closed on BackendRoute::State in Dactyl relational dispatch
- *(maintenance)* handle BackendType::State in db_maintenance labels and reports
- *(library)* report state backend label in LibraryProjectDiscovery
- *(cloud)* handle BackendType::State in cloud parity inspection
- *(migrate)* update [repo].backend to state on cutover and restore local on rollback
- *(state)* map [repo].backend (local | darkmatter | state) cleanly to StateBackendKind
- *(backend)* add BackendRoute::State for sibling <repo>.decapod and host-local witnesses
- *(cli)* add first-class [repo] backend = "state" alongside local and darkmatter
- *(cli)* dispatch decapod state subcommands and initialize state config default (#2650, #2652)
- *(cli)* add [state] config schema and decapod state commands (#2650, #2652, #2660)
- *(core)* export witness_store, state_backend, sidecar_state, and state_migrate modules
- *(state)* add streaming pre-v1 decapod.db migrator, verifier, and rollback (#2650, #2660)
- *(state)* implement <repo>.decapod sidecar engine powered by memoria-core v0.2.0 (#2647, #2649)
- *(state)* add typed backend traits and [state] <repo>.decapod config model (#2648, #2652)
- *(security)* back action_admission custody with isolated Plane 4 HostWitnessStore ([#2648](https://github.com/DecapodLabs/decapod/pull/2648))
- *(security)* isolate Plane 4 host-local HostWitnessStore from request_dedupe ([#2648](https://github.com/DecapodLabs/decapod/pull/2648))
- *(pool)* upgrade StoragePool to RwLock for concurrent reads and post-crash replay ([#2648](https://github.com/DecapodLabs/decapod/pull/2648))
- *(broker)* eliminate default SQLite write amplification on read-only ops ([#2648](https://github.com/DecapodLabs/decapod/pull/2648))

### Fixed

- *(policy)* guard missing risk_zones table in zone_policy_from_todo
- *(broker)* enforce storage format compatibility before DDL in zero-bloat *.init path
- *(assets)* preserve version-detection invariant and bootstrap order with changelog_reader
- *(init)* align source discovery per-file cap with 4 MiB source_policy bound
- *(migrate)* simplify constant knowledge query limit for clippy
- *(sidecar)* remove redundant unit let-binding for clippy

### Other

- *(merge)* sync origin/master ([#2669](https://github.com/DecapodLabs/decapod/pull/2669)) and refresh v0.199.0 specs
- *(sync)* merge origin/master (v0.199.0) and refresh release projections
- *(specs)* refresh generated v0.199.0 attestations in README.md
- *(merge)* sync origin/master (v0.199.0) into state-backend branch
- *(sync)* merge origin/master ([#2659](https://github.com/DecapodLabs/decapod/pull/2659)) and refresh living specs
- *(merge)* sync origin/master ([#2659](https://github.com/DecapodLabs/decapod/pull/2659)) and refresh v0.198.3 specs
- *(agent)* regenerate config-schema.md after merging PR #2666
- *(merge)* sync origin/master ([#2666](https://github.com/DecapodLabs/decapod/pull/2666)) and refresh v0.198.3 specs
- *(sync)* merge origin/master ([#2666](https://github.com/DecapodLabs/decapod/pull/2666)) and refresh living specs
- *(specs)* refresh generated attestations in README.md
- *(decapod)* refresh v0.198.3 projection in .decapod/managed/specs/README.md ([#2618](https://github.com/DecapodLabs/decapod/pull/2618))
- *(specs)* refresh generated v0.198.3 attestations in README.md
- *(merge)* sync origin/master (v0.198.3) into state-backend branch
- *(agent)* regenerate config-schema.md for [repo] backend = state
- *(agent)* regenerate command-contracts.md for state and changelog_reader
- *(migrate)* O(N) keyset streaming, SQL bloat aggregation, and *.init reclamation for >512 MiB DBs
- *(sidecar)* share GitBatchReader, batch frontier migration, and guard local bare remote pushes
- *(witness)* keyset-paginate WITHOUT ROWID request_dedupe migration in batched transactions
- *(broker)* suppress default SQLite audit bloat for idempotent *.init schema ensures
- *(governance)* record v1/ecdysis trajectory evidence, refresh specs, and bind reviews
- *(cli)* wrap dry_run_migration call in lib.rs for rustfmt
- *(core)* sort sidecar_state module declaration in core/mod.rs
- *(specs)* refresh managed projections and bind spec reviews
- *(deps)* lock memoria-core v0.2.0 in Cargo.lock on v1/ecdysis ([#2647](https://github.com/DecapodLabs/decapod/pull/2647))
- *(deps)* depend on pure-Rust memoria-core v0.2.0 crate on v1/ecdysis ([#2647](https://github.com/DecapodLabs/decapod/pull/2647))
- *(specs)* refresh attestation in .decapod/managed/specs/README.md after merging #2644 ([#2618](https://github.com/DecapodLabs/decapod/pull/2618))
- *(decapod)* refresh v0.198.1 projection in .decapod/managed/specs/README.md (#2618, #2619)

## [0.199.0](https://github.com/DecapodLabs/decapod/compare/v0.198.3...v0.199.0) - 2026-12-22

### Fixed

- *(readiness)* admit the build-only docs workflow before portal cutover ([#2653](https://github.com/DecapodLabs/decapod/pull/2653))
- *(recovery)* enforce serialized page limits and distinguish unobserved token usage
- *(validation)* isolate measured executables on shared search paths ([#2645](https://github.com/DecapodLabs/decapod/pull/2645))
- *(infer)* retain explicit workflow context for release assignments
- *(recovery)* preserve observed phases and reject stale evidence after policy changes

### Other

- Merge accepted proof inventory from #2666 and preserve recovery specs
- Merge origin/master for Decapod 0.198.3 and align managed release projections
- Merge accepted documentation proof and regenerate 0.198.3 release projections
- Merge origin/master after #2663 and preserve measured PATH specifications
- *(validation)* distinguish changed helper bytes from excluded siblings ([#2645](https://github.com/DecapodLabs/decapod/pull/2645))
- separate docs workflow proposal from measured tool lookup ([#2645](https://github.com/DecapodLabs/decapod/pull/2645))
- Merge released 0.198.2 and refresh managed workspace projections
- Merge origin/master after #2640 and refresh measured lookup evidence
- *(validation)* borrow each search configuration independently ([#2645](https://github.com/DecapodLabs/decapod/pull/2645))
- *(validation)* reject successful checks that remove measured links ([#2645](https://github.com/DecapodLabs/decapod/pull/2645))
- Merge origin/master obligation recovery and preserve handoff regressions
- Merge origin/master after #2644 and refresh measured lookup evidence

## [0.198.3](https://github.com/DecapodLabs/decapod/compare/v0.198.2...v0.198.3) - 2026-12-22

### Fixed

- *(#2653,#2654)* align docs_sync.yml build job id in src/decapod/core/validation_runtime/snapshot/source_import.rs
- *(#2653,#2654)* align docs_sync.yml build job id in src/decapod/core/validation_runtime/snapshot/automatic_tests.rs
- *(#2653,#2654)* align docs_sync.yml build job id in src/decapod/core/readiness_profile.rs
- *(#2653,#2654)* align docs_sync.yml build job id in assets/tools/source_ci_profile.rs
- *(#2653,#2654)* update src/decapod/core/validation_runtime/snapshot/automatic_tests.rs
- *(#2653,#2654)* update src/decapod/core/snapshot_provider/github_artifacts.rs
- *(#2653,#2654)* update src/decapod/core/readiness_profile.rs
- *(#2653,#2654)* update src/decapod/core/validation_runtime/snapshot/source_import.rs
- *(#2653,#2654)* update assets/tools/source_ci_profile.rs

### Other

- *(specs)* refresh v0.198.2 projection in .decapod/managed/specs/README.md (#2653, #2654)
- *(specs)* refresh projection in .decapod/managed/specs/README.md (#2653, #2654)

## [0.198.2](https://github.com/DecapodLabs/decapod/compare/v0.198.1...v0.198.2) - 2026-12-21

### Added

- *(core)* export cross_repo_recovery module ([#2619](https://github.com/DecapodLabs/decapod/pull/2619))
- *(cross_repo_recovery)* add read-only multi-repo & historical-SHA recovery with optional Memoria advisory boundary ([#2619](https://github.com/DecapodLabs/decapod/pull/2619))
- *(retrieval_attribution)* add #2579 context-pressure obligation-recovery parity & full token/page delivery accounting
- *(obligation_ledger)* add bounded revision-anchored obligation recovery pagination and action-time authority admission ([#2631](https://github.com/DecapodLabs/decapod/pull/2631))

### Other

- *(specs)* refresh managed projections after PR #2634 sync
- *(specs)* refresh attestation in .decapod/managed/specs/README.md after v0.198.1 ([#2618](https://github.com/DecapodLabs/decapod/pull/2618))
- *(specs)* refresh managed projections after master sync
- *(specs)* refresh spec attestations after merging origin/master
- *(specs)* refresh spec attestations after rustfmt
- *(fmt)* format src/decapod/core/obligation_ledger.rs
- *(fmt)* format src/decapod/core/cross_repo_recovery.rs
- *(specs)* refresh generated spec attestations and manifest
- *(portal)* update .decapod/managed/specs/README.md ([#2618](https://github.com/DecapodLabs/decapod/pull/2618))

## [0.198.1](https://github.com/DecapodLabs/decapod/compare/v0.198.0...v0.198.1) - 2026-12-21

### Added

- *(repository_profile)* admit non-weakening host-toolchain path refresh when accepted binary is absent ([#2633](https://github.com/DecapodLabs/decapod/pull/2633))
- *(validation_runtime)* expose installed_file and path_is_inside_checkout for #2633

### Other

- *(specs)* refresh v0.198.0 projection in README.md

## [0.198.0](https://github.com/DecapodLabs/decapod/compare/v0.197.0...v0.198.0) - 2026-12-21

### Added

- *(memoria)* replace legacy project knowledge with repository-owned .decapod/memoria/ (#2622-#2627)
- *(governance)* implement #2612 #2613 #2614 #2615 Freehand governance primitives and #2591 composed fleet lifecycle regression
- *(recovery)* implement #2611 container coverage and #2616 pushed-work recovery

### Other

- Merge remote-tracking branch 'origin/master' into agent/antigravity-decapod-2622/code_01mabr12r51r9yv7-memoria-repo-store
- Merge remote-tracking branch 'origin/master' into agent/antigravity-decapod-freehand/feat_01mab68r0c4v3172-freehand-v2
- Merge remote-tracking branch 'origin/master' into agent/antigravity-decapod-recovery/feat_01mab69ctsa7a7nm-recovery-2611-2616
- Merge remote-tracking branch 'origin/master' into agent/antigravity-decapod-freehand/feat_01mab68r0c4v3172-freehand-v2
- Merge remote-tracking branch 'origin/master' into agent/antigravity-decapod-freehand/feat_01mab68r0c4v3172-freehand-v2
- Merge remote-tracking branch 'origin/master' into agent/antigravity-decapod-recovery/feat_01mab69ctsa7a7nm-recovery-2611-2616

## [0.197.0](https://github.com/DecapodLabs/decapod/compare/v0.196.4...v0.197.0) - 2026-12-21

### Added

- *(validation,specs)* support portable toolchain symlinks/platform env ([#2597](https://github.com/DecapodLabs/decapod/pull/2597)) and deterministic repo_signal_fingerprint ([#2598](https://github.com/DecapodLabs/decapod/pull/2598))
- *(knowledge)* add Memoria migration bridge ([#2608](https://github.com/DecapodLabs/decapod/pull/2608)), ambient learning parity ([#2609](https://github.com/DecapodLabs/decapod/pull/2609)), and outcome measurement ([#2610](https://github.com/DecapodLabs/decapod/pull/2610))
- *(governance,interop)* implement #2477 governance history replay and #2606 portable signed observation adapter
- *(config)* add optional [agent.routing] schema and validation ([#2567](https://github.com/DecapodLabs/decapod/pull/2567))

### Fixed

- *(specs)* include unignored untracked sources via git ls-files --exclude-standard ([#2598](https://github.com/DecapodLabs/decapod/pull/2598))
- *(knowledge)* satisfy clippy lints in ambient_learning and memoria_bridge

### Other

- Merge remote-tracking branch 'origin/master' into agent/antigravity-decapod-960-toolchain/feat-01mab18xqmm979tm
- *(validation,governance)* satisfy clippy::type_complexity and bind canonical spec reviews
- Merge remote-tracking branch 'origin/master' into agent/antigravity-decapod-960-toolchain/feat-01mab18xqmm979tm
- *(merge)* reconcile with origin/master ([#2607](https://github.com/DecapodLabs/decapod/pull/2607)) and refresh specs
- *(merge)* reconcile origin/master (v0.196.4) and refresh projections ([#2567](https://github.com/DecapodLabs/decapod/pull/2567))
- *(merge)* reconcile origin/master ([#2603](https://github.com/DecapodLabs/decapod/pull/2603)) and rebind spec reviews ([#2567](https://github.com/DecapodLabs/decapod/pull/2567))
- *(merge)* reconcile origin/master (v0.196.3) and rebind spec reviews ([#2567](https://github.com/DecapodLabs/decapod/pull/2567))
- *(merge)* reconcile origin/master f1b874ad0 (v0.196.0) and refresh projections
- *(specs)* refresh v0.196.0 manifest and Dockerfile projections ([#2567](https://github.com/DecapodLabs/decapod/pull/2567))

## [0.196.4](https://github.com/DecapodLabs/decapod/compare/v0.196.3...v0.196.4) - 2026-12-20

### Added

- *(config,upgrade)* preserve instance-owned paths ([#2601](https://github.com/DecapodLabs/decapod/pull/2601)) and resolve external TOML configs ([#2602](https://github.com/DecapodLabs/decapod/pull/2602))

### Other

- *(agent)* sync command-contracts.md and config-schema.md for #2601 and #2602

## [0.196.3](https://github.com/DecapodLabs/decapod/compare/v0.196.2...v0.196.3) - 2026-12-20

### Fixed

- *(readiness)* reject inline shell no-ops in absent legacy runner migration ([#2594](https://github.com/DecapodLabs/decapod/pull/2594))
- *(readiness,policy)* fix clippy/fmt and bind canonical spec reviews ([#2594](https://github.com/DecapodLabs/decapod/pull/2594))
- *(readiness,policy)* unblock agent proof repair and absent legacy runner migration ([#2594](https://github.com/DecapodLabs/decapod/pull/2594))

## [0.196.2](https://github.com/DecapodLabs/decapod/compare/v0.196.1...v0.196.2) - 2026-12-19

### Other

- synchronize with origin/master (v0.196.1 #2573)

## [0.196.1](https://github.com/DecapodLabs/decapod/compare/v0.196.0...v0.196.1) - 2026-12-19

### Fixed

- *(verify)* allow cross-agent historical reconciliation for done unowned sibling TODOs ([#2574](https://github.com/DecapodLabs/decapod/pull/2574))

### Other

- *(specs)* refresh manifest and bind canonical spec reviews ([#2574](https://github.com/DecapodLabs/decapod/pull/2574))
- *(musl)* activate Step-2 40m musl-publication timeout ([#2487](https://github.com/DecapodLabs/decapod/pull/2487))

## [0.196.0](https://github.com/DecapodLabs/decapod/compare/v0.195.0...v0.196.0) - 2026-12-18

### Added

- *(release)* add derived release candidate four-platform archive parity verifier ([#1399](https://github.com/DecapodLabs/decapod/pull/1399))
- *(validate)* add exact current-branch readiness proof and four-question admission verifier ([#1052](https://github.com/DecapodLabs/decapod/pull/1052))
- *(validate)* add Buildkite-vs-native full-suite parity and CI-only selector verifier ([#779](https://github.com/DecapodLabs/decapod/pull/779))
- *(activation)* add authenticated Claude Code activation pilot protocol and compact evidence verifier ([#1888](https://github.com/DecapodLabs/decapod/pull/1888))
- *(custody)* add container-custody proof verifier for Supabase and Gatekeeper regressions ([#1379](https://github.com/DecapodLabs/decapod/pull/1379))
- *(cloud)* add Dactyl pilot fresh Cloud sign-in, session reuse, and mixed-worktree routing verifier ([#1859](https://github.com/DecapodLabs/decapod/pull/1859))
- *(cloud)* add protected hosted Supabase service and connection-mode contract verifier ([#1378](https://github.com/DecapodLabs/decapod/pull/1378))
- *(cloud)* add source-bound Cloud routing 1:1 parity matrix and Supabase conformance verifier ([#1369](https://github.com/DecapodLabs/decapod/pull/1369))
- *(activation)* add cross-host governed context activation reference adapter and adversarial matrix ([#880](https://github.com/DecapodLabs/decapod/pull/880))
- *(cloud)* add credential-gated Cloud E2E smoke check and zero-SQLite guarantee verifier ([#2037](https://github.com/DecapodLabs/decapod/pull/2037))
- *(cloud)* add multi-org tenancy isolation, two-client paginated readback, and outage parity proof ([#1895](https://github.com/DecapodLabs/decapod/pull/1895))
- *(cloud)* add zero-setup authorized contributor clone-and-prompt discovery and resumption ([#1896](https://github.com/DecapodLabs/decapod/pull/1896))
- *(harness)* add versioned discovery matrix, conflict-safe manifest packaging, and host-switch continuity ([#875](https://github.com/DecapodLabs/decapod/pull/875))
- *(storage)* add measured before/after growth, latency, and resilience proofs for lossless compaction ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(security)* add protected remote delivery anti-bypass qualification and disposable bare-Git proof ([#2044](https://github.com/DecapodLabs/decapod/pull/2044))
- *(cloud)* add backend selection continuity and provenance-bound idempotent cutover replay ([#2176](https://github.com/DecapodLabs/decapod/pull/2176))
- *(cloud)* add admin-approved non-interactive SSH challenge-response and seat-scoped session auth ([#2497](https://github.com/DecapodLabs/decapod/pull/2497))
- *(todo)* guide conflicting task claims toward complementary work ([#2048](https://github.com/DecapodLabs/decapod/pull/2048))
- *(cloud)* bind DPoP proofs to full payload, session, and Dactyl transport ([#2041](https://github.com/DecapodLabs/decapod/pull/2041))
- *(ci)* admit Step-1 musl-publication 40m timeout digest ([#2487](https://github.com/DecapodLabs/decapod/pull/2487))

### Fixed

- *(cloud)* preserve #2499 strict DPoP cold-start enrollment alongside #2041 anti-downgrade
- *(tests)* keep existing cloud_tenancy_parity_1895 intact and place #1895 convergence proofs in additive target
- *(ci)* require full GitHub Actions verdict before source merge and preserve metadata-only classification ([#2248](https://github.com/DecapodLabs/decapod/pull/2248))
- *(validate)* classify GitHub workflow rerun HTTP status errors ([#2069](https://github.com/DecapodLabs/decapod/pull/2069))
- *(cloud)* preserve typed resource_occupied and invalid_resource_scope refusals through cloud todo claim ([#2067](https://github.com/DecapodLabs/decapod/pull/2067))
- *(validate)* recover unacquired hosted macOS runner capacity cancellations ([#2069](https://github.com/DecapodLabs/decapod/pull/2069))

### Other

- *(todo)* bound exclusive claim-conflict candidate scan to prevent lock starvation
- *(governance)* rebind canonical spec reviews against origin/master v0.195.0 (31083de1d)
- reconcile origin/master (v0.195.0, 31083de1d) and refresh managed projections
- *(governance)* rebind canonical spec reviews against origin/master 2d7c89260 ([#2501](https://github.com/DecapodLabs/decapod/pull/2501))
- reconcile origin/master (#2501, 2d7c89260) into consolidated PR #2531
- *(governance)* rebind canonical spec reviews for consolidated PR with #2525
- reconcile origin/master (#2510, 76357c16a) and rebind canonical spec reviews with #2525
- include PR #2525 (#2069, #2041, #2487) into consolidated master PR preserving commit history
- *(governance)* refresh v0.194.2 projections and rebind canonical spec reviews
- reconcile origin/master (v0.194.2, 39eb5e312) into collapsed 20-PR branch
- *(governance)* rebind canonical spec reviews after origin/master ([#2528](https://github.com/DecapodLabs/decapod/pull/2528)) merge
- *(merge)* reconcile origin/master (#2528, 0abd212d9) into collapsed 20-PR candidate
- *(collapse)* unify living specs, refresh projections, and bind spec reviews across 20 PRs
- Merge #1859: feat(cloud) Dactyl pilot sign-in routing and tenancy isolation verifier ([#1859](https://github.com/DecapodLabs/decapod/pull/1859))
- Merge PR #2527: feat(release) derived release candidate four-platform archive parity verifier ([#1399](https://github.com/DecapodLabs/decapod/pull/1399))
- Merge PR #2524: feat(harness) Claude Code activation pilot verifier and redacted telemetry guard ([#1888](https://github.com/DecapodLabs/decapod/pull/1888))
- Merge PR #2520: feat(cloud) containerized workspace custody and relay-scope isolation verifier ([#1379](https://github.com/DecapodLabs/decapod/pull/1379))
- Merge PR #2519: feat(validate) exact current-branch readiness proof and four-question admission ([#1052](https://github.com/DecapodLabs/decapod/pull/1052))
- Merge PR #2518: feat(validate) Buildkite-vs-native full-suite parity and CI-only selector verifier ([#779](https://github.com/DecapodLabs/decapod/pull/779))
- Merge PR #2517: feat(harness) host-activation matrix and honest unsupported-enforcement verifier ([#880](https://github.com/DecapodLabs/decapod/pull/880))
- Merge PR #2516: feat(storage) compaction growth bounds, migration parity, and lossless replay ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- Merge PR #2514: feat(cloud) protected hosted Supabase service and connection-mode verifier ([#1378](https://github.com/DecapodLabs/decapod/pull/1378))
- Merge PR #2513: feat(cloud) source-bound Cloud routing 1:1 parity matrix and Supabase conformance ([#1369](https://github.com/DecapodLabs/decapod/pull/1369))
- Merge PR #2512: feat(cloud) credential-gated Cloud E2E smoke check and zero-SQLite verifier ([#2037](https://github.com/DecapodLabs/decapod/pull/2037))
- Merge PR #2511: feat(cloud) tenancy parity convergence proofs ([#1895](https://github.com/DecapodLabs/decapod/pull/1895))
- Merge PR #2509: feat(cloud) zero-setup authorized contributor clone-and-prompt discovery ([#1896](https://github.com/DecapodLabs/decapod/pull/1896))
- Merge PR #2508: feat(security) protected remote delivery anti-bypass qualification ([#2044](https://github.com/DecapodLabs/decapod/pull/2044))
- Merge PR #2507: feat(cloud) backend selection continuity and provenance-bound idempotent cutover ([#2176](https://github.com/DecapodLabs/decapod/pull/2176))
- Merge PR #2506: fix(ci) require full GitHub Actions verdict before source merge ([#2248](https://github.com/DecapodLabs/decapod/pull/2248))
- Merge PR #2505: feat(harness) versioned discovery matrix, conflict-safe manifest packaging & host-switch ([#875](https://github.com/DecapodLabs/decapod/pull/875))
- Merge PR #2515: feat(todo) actionable claim-conflict UX diagnostics and lease recovery ([#2048](https://github.com/DecapodLabs/decapod/pull/2048))
- Merge PR #2504: fix(cloud) preserve typed resource contention through released cloud todo claim ([#2067](https://github.com/DecapodLabs/decapod/pull/2067))
- Merge PR #2502: feat(cloud) non-interactive SSH challenge-response and seat-scoped token auth ([#2497](https://github.com/DecapodLabs/decapod/pull/2497))
- *(governance)* bind canonical spec reviews for stacked #2069+#2041+#2487 PR
- *(merge)* stack #2487 Step-1 musl-publication 40m timeout admission
- *(merge)* stack #2041 full-payload session-bound Ed25519 DPoP signer
- *(merge)* stack #2069 unacquired hosted macOS runner capacity retry
- *(release-projections)* initialize stacked branch projections for v0.194.1
- *(governance)* bind canonical spec reviews to #2069 HTTP status commit
- *(governance)* rebind canonical spec reviews after #2069 HTTP status commit
- *(decapod)* refresh managed Dockerfile pin to v0.194.1
- *(governance)* rebind canonical spec reviews after v0.194.1 merge ([#2069](https://github.com/DecapodLabs/decapod/pull/2069))
- *(governance)* rebind canonical spec reviews after 20085bec8 merge ([#2487](https://github.com/DecapodLabs/decapod/pull/2487))
- *(merge)* reconcile origin/master 20085bec8 (v0.194.1) and refresh projections ([#2069](https://github.com/DecapodLabs/decapod/pull/2069))
- *(merge)* reconcile origin/master 20085bec8 (v0.194.1) and refresh projections ([#2487](https://github.com/DecapodLabs/decapod/pull/2487))
- *(governance)* refresh v0.194.1 projections and rebind spec reviews ([#2041](https://github.com/DecapodLabs/decapod/pull/2041))
- reconcile origin/master (20085bec8a6f) managed spec projections and governance journal
- *(governance)* rebind canonical spec reviews after #2491 merge ([#2069](https://github.com/DecapodLabs/decapod/pull/2069))
- *(merge)* reconcile origin/master 3cba60ee4 ([#2491](https://github.com/DecapodLabs/decapod/pull/2491)) into #2069
- *(governance)* rebind canonical spec reviews after origin/master merge ([#2041](https://github.com/DecapodLabs/decapod/pull/2041))
- reconcile origin/master (3cba60ee4c97) managed spec projections and governance journal
- *(governance)* rebind canonical spec reviews after 3cba60ee4 merge ([#2487](https://github.com/DecapodLabs/decapod/pull/2487))
- *(merge)* reconcile origin/master 3cba60ee4 ([#2487](https://github.com/DecapodLabs/decapod/pull/2487))
- *(merge)* reconcile origin/master 7dcfa7dd0 and rebind spec reviews ([#2069](https://github.com/DecapodLabs/decapod/pull/2069))
- *(governance)* rebind canonical spec reviews after 7dcfa7dd0 merge ([#2487](https://github.com/DecapodLabs/decapod/pull/2487))
- *(merge)* reconcile origin/master 7dcfa7dd0 ([#2487](https://github.com/DecapodLabs/decapod/pull/2487))
- *(governance)* rebind canonical spec reviews for post-merge candidate ([#2487](https://github.com/DecapodLabs/decapod/pull/2487))
- *(merge)* reconcile origin/master c55a780cc and rebind spec reviews ([#2487](https://github.com/DecapodLabs/decapod/pull/2487))
- *(specs)* refresh v0.194.0 managed projections and rebind spec reviews

## [0.195.0](https://github.com/DecapodLabs/decapod/compare/v0.194.2...v0.195.0) - 2026-12-18

### Added

- *(kernel,plugins,security)* integrate proof invalidation, knowledge/eval hardening, decision trace, semantic inventory, and handoff/revocation coverage (#2492, #2493, #2494, #2495, #2277, #2145, #2483)

### Other

- *(governance)* rebind canonical spec reviews against post-merge base 76357c16a
- *(merge)* reconcile origin/master 76357c16a (v0.194.2) and refresh specs for PR #2501
- *(specs)* refresh managed manifest and Dockerfile pins to v0.194.2
- *(merge)* reconcile origin/master 39eb5e312 and refresh specs for PR #2510
- *(governance)* record CI 50081310538 macOS cancellation for fresh validation
- *(decapod)* refresh managed Dockerfile.decapod pin to v0.194.1
- *(specs)* refresh managed Dockerfile pin to v0.194.1 and rebind spec reviews
- *(merge)* reconcile origin/master (v0.194.1) and refresh specs for PR #2496 recovery
- explain how coding agents build and reuse project knowledge

## [0.194.2](https://github.com/DecapodLabs/decapod/compare/v0.194.1...v0.194.2) - 2026-12-18

### Fixed

- *(test)* satisfy clippy field_reassign_with_default in cloud_client tests ([#2499](https://github.com/DecapodLabs/decapod/pull/2499))
- *(cloud)* attach DPoP request proof signer on strict-proof account operations ([#2499](https://github.com/DecapodLabs/decapod/pull/2499))

## [0.194.1](https://github.com/DecapodLabs/decapod/compare/v0.194.0...v0.194.1) - 2026-12-17

### Added

- *(auth,config)* add enterprise auth and read-only effective config ([#2483](https://github.com/DecapodLabs/decapod/pull/2483))

### Fixed

- *(test)* set DECAPOD_CLAIM_AUTORUN=0 in crash_durability_1934 fixture
- *(bazel)* serialize core_tests via RUST_TEST_THREADS=1 and refresh specs cleanly
- *(bazel)* set core_tests crate_root, migration fixture data, and CWD-safe binary lookup
- *(workspace-gc)* verify Linux OverlayFS kernel mount IDs during scratch retirement ([#2396](https://github.com/DecapodLabs/decapod/pull/2396))

### Other

- *(governance)* rebind canonical spec reviews after #2490 merge ([#1672](https://github.com/DecapodLabs/decapod/pull/1672))
- *(merge)* reconcile origin/master ([#2490](https://github.com/DecapodLabs/decapod/pull/2490)) into #1672 core/cli sharding PR
- *(governance)* rebind canonical spec reviews against post-merge diff ([#1672](https://github.com/DecapodLabs/decapod/pull/1672))
- *(governance)* rebind canonical spec reviews after merge ([#2396](https://github.com/DecapodLabs/decapod/pull/2396))
- *(merge)* reconcile origin/master c55a780cc and rebind spec reviews ([#2396](https://github.com/DecapodLabs/decapod/pull/2396))
- *(merge)* reconcile origin/master ([#2488](https://github.com/DecapodLabs/decapod/pull/2488)) into #1672 core/cli sharding candidate
- *(specs)* refresh managed projections and spec reviews under decapod v0.194.0
- *(profile)* add core_tests/datastore_contract selector coverage and rebalance core/cli shards ([#1672](https://github.com/DecapodLabs/decapod/pull/1672))

## [0.194.0](https://github.com/DecapodLabs/decapod/compare/v0.193.3...v0.194.0) - 2026-12-16

### Added

- *(core)* verification envelopes ([#2452](https://github.com/DecapodLabs/decapod/pull/2452)), data/metering ([#2453](https://github.com/DecapodLabs/decapod/pull/2453)), principal authz ([#2456](https://github.com/DecapodLabs/decapod/pull/2456)), and scorecards ([#2459](https://github.com/DecapodLabs/decapod/pull/2459))
- *(core)* implement Wave 6 roadmap pillars (#2460, #2461, #2462, #2463)
- *(kernel)* implement federation groups ([#2448](https://github.com/DecapodLabs/decapod/pull/2448)), supply-chain provenance ([#2451](https://github.com/DecapodLabs/decapod/pull/2451)), fleet workforce ([#2455](https://github.com/DecapodLabs/decapod/pull/2455)), and tri-mode delivery ([#2457](https://github.com/DecapodLabs/decapod/pull/2457))
- *(security,extensions,compliance)* add secret registry ([#2449](https://github.com/DecapodLabs/decapod/pull/2449)), infra/ext SDK ([#2450](https://github.com/DecapodLabs/decapod/pull/2450)), and PQC CBOM/compliance packs ([#2454](https://github.com/DecapodLabs/decapod/pull/2454))
- *(inquisition)* implement causal SDLC graph ([#2446](https://github.com/DecapodLabs/decapod/pull/2446)) and 5 native zero-write inquisitions ([#2447](https://github.com/DecapodLabs/decapod/pull/2447))
- *(core)* Horizon-1 remote todo parity, zero-config discovery, and intent intake (#2445, #2458, #2464)

### Fixed

- *(mcp)* raise DEFAULT_MAX_RESPONSE_BYTES to 256 KiB for combined interop manifest
- *(train2)* align Wave 1/2/6 integration wiring and reconstruct combined living specs
- *(dactyl_todo)* satisfy gatekeeper sql_context with raw SQL literals and direct sink
- *(eval)* preserve judge timeouts, complete denominators, and linked-worktree eval gates ([#2415](https://github.com/DecapodLabs/decapod/pull/2415))

### Other

- *(governance)* rebind canonical spec reviews for final Train 2 candidate
- *(specs)* refresh generated spec projections after build profile update
- *(config)* reconcile reviewed_sources_digest for .cargo/config.toml update
- *(build)* use line-tables-only debuginfo in dev/test profiles for faster CI builds
- *(governance)* rebind canonical spec reviews for Train 2 with dactyl-db 0.29.0
- *(specs)* refresh generated spec projections for dactyl-db 0.29.0
- *(specs)* document dactyl-db =0.29.0 upgrade in ARCHITECTURE.md
- *(config)* reconcile reviewed_sources_digest for dactyl-db 0.29.0
- *(deps)* pin dactyl-db =0.29.0 and crates.io SHA-256 in release_dependency_policy
- *(bazel)* sync MODULE.bazel.lock for dactyl-db 0.29.0
- *(deps)* lock dactyl-db 0.29.0 from crates.io in Cargo.lock
- *(deps)* bump dactyl-db to =0.29.0 in Cargo.toml
- *(governance)* rebind canonical spec reviews for final Train 2 candidate
- *(specs)* refresh generated spec projections after MCP response cap fix
- *(governance)* record Train 2 claim and bind all 4 canonical spec reviews
- *(release-projections)* refresh Train 2 managed projections for decapod v0.193.3
- *(specs)* document release.yml V3 QEMU activation in OPERATIONS.md
- *(release)* verify QEMU arm64 setup before aarch64 Debian 12 smoke test ([#2159](https://github.com/DecapodLabs/decapod/pull/2159))
- *(release)* align release_pinned_preparation fixture with release.yml V3 QEMU setup
- *(config)* reconcile reviewed_sources_digest for release.yml V3 activation
- *(release)* set up QEMU arm64 before aarch64-unknown-linux-gnu Debian 12 smoke test ([#2159](https://github.com/DecapodLabs/decapod/pull/2159))
- Merge origin/master (v0.193.3) into Train 2 consolidation branch
- *(agent)* regenerate command-contracts.md for combined 7-PR Train 2 surface
- Merge PR #2473: feat(core) counterfactual simulation, maintenance, formal proof & PQ seal (#2460, #2461, #2462, #2463)
- Merge PR #2472: feat(core) verification envelopes, data/metering, authz & scorecards (#2452, #2453, #2456, #2459)
- Merge PR #2471: feat(kernel) federation groups, supply-chain, fleet & tri-mode delivery (#2448, #2451, #2455, #2457)
- Merge PR #2467: feat(security,extensions,compliance) secrets, infra SDK & PQC (#2449, #2450, #2454)
- Merge PR #2468: feat(inquisition) causal SDLC graph & 5 zero-write inquisitions (#2446, #2447)
- Merge PR #2469: feat(core) Horizon-1 parity, discovery & intent intake (#2445, #2458, #2464)
- Merge PR #2426: fix(eval) preserve judge timeouts & linked-worktree eval gates ([#2415](https://github.com/DecapodLabs/decapod/pull/2415))
- *(release-projections)* initialize train2 branch projections for v0.193.2
- *(governance)* rebind Wave 6 canonical spec reviews for v0.193.2
- *(reconcile)* merge origin/master (v0.193.2) and refresh projections for Wave 6
- *(governance)* rebind Wave 5 canonical spec reviews for v0.193.2
- *(reconcile)* merge origin/master (v0.193.2) and refresh projections for Wave 5
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (b50a8fdf2, v0.193.2)
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (b50a8fdf2, v0.193.2)
- reconcile origin/master (b50a8fdf2, v0.193.2) into Wave 2 ([#2468](https://github.com/DecapodLabs/decapod/pull/2468))
- reconcile origin/master (b50a8fdf2, v0.193.2) into Wave 1 ([#2469](https://github.com/DecapodLabs/decapod/pull/2469))
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (b50a8fdf2, v0.193.2)
- reconcile origin/master (b50a8fdf2, v0.193.2) into Wave 3 ([#2467](https://github.com/DecapodLabs/decapod/pull/2467))
- *(governance)* rebind Wave 4 canonical spec reviews for v0.193.2
- *(reconcile)* merge origin/master (v0.193.2) and refresh projections for Wave 4
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (b50a8fdf2, v0.193.2)
- reconcile origin/master (b50a8fdf2, v0.193.2) into #2415 ([#2426](https://github.com/DecapodLabs/decapod/pull/2426))
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (7b806557b, v0.193.1)
- reconcile origin/master (7b806557b, v0.193.1) into #2415 ([#2426](https://github.com/DecapodLabs/decapod/pull/2426))
- *(release-pin)* refresh managed projections and Dockerfile pin to decapod v0.193.1
- *(governance)* re-bind canonical spec reviews for decapod 0.193.1
- *(specs)* refresh managed manifest and Dockerfile pin for decapod 0.193.1
- *(specs)* refresh managed Dockerfile pin and spec projections for decapod v0.193.1
- *(governance)* re-bind canonical spec reviews after reconciling origin/master v0.193.1
- reconcile origin/master (7b806557b89a) managed spec projections and governance journal
- *(governance)* refresh specs and re-bind canonical spec reviews post-merge
- merge origin/master 7b806557b (v0.193.1)
- *(governance)* re-bind canonical spec reviews against origin/master 7b806557b
- *(merge)* integrate accepted origin/master (7b806557b, v0.193.1)
- *(governance)* re-bind canonical spec reviews for causal graph & inquisition candidate
- merge origin/master (PR #2465) and refresh governance projections
- *(merge)* integrate accepted origin/master (e24e42c67) into causal graph & inquisition branch
- *(governance)* refresh release projections to Decapod 0.193.0 for #2415 ([#2426](https://github.com/DecapodLabs/decapod/pull/2426))
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (30a1cf26b)
- reconcile origin/master (30a1cf26b, v0.193.0) into #2415 ([#2426](https://github.com/DecapodLabs/decapod/pull/2426))
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a433d8c8d)
- reconcile origin/master (a433d8c8d) into #2415 ([#2426](https://github.com/DecapodLabs/decapod/pull/2426))
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into #2415 ([#2426](https://github.com/DecapodLabs/decapod/pull/2426))

## [0.193.3](https://github.com/DecapodLabs/decapod/compare/v0.193.2...v0.193.3) - 2026-12-16

### Added

- *(readiness)* admit release.yml V3 digest with QEMU setup for aarch64 smoke test ([#2159](https://github.com/DecapodLabs/decapod/pull/2159))

### Other

- *(governance)* record claim and bind canonical spec reviews for release.yml V3 admission
- *(specs)* refresh generated spec projections for release.yml V3 admission
- *(specs)* document release.yml V3 QEMU admission in OPERATIONS.md ([#2159](https://github.com/DecapodLabs/decapod/pull/2159))
- *(readiness)* verify GLIBC_FLOOR_RELEASE_WORKFLOW_DIGEST_V3 admission ([#2159](https://github.com/DecapodLabs/decapod/pull/2159))
- *(release-projections)* refresh managed projections for decapod v0.193.2

## [0.193.2](https://github.com/DecapodLabs/decapod/compare/v0.193.1...v0.193.2) - 2026-12-16

### Other

- *(governance)* rebind canonical spec reviews for final Step-2 Wave 2 candidate
- *(specs)* refresh generated spec projections after Wave-2 test alignment
- *(release)* align release_pinned_preparation fixture artifact jobs with #2159
- *(ci)* recognize ATTEMPT_SCOPED_WORKFLOW_DIGEST_V2 as ConsumerProof::Separate
- *(governance)* record Step-2 Wave 2 falsifiable claim and rebind spec reviews
- *(governance)* bind canonical spec reviews for final Step-2 Wave 2 candidate
- *(specs)* refresh generated spec projections for Step-2 Wave 2
- *(specs)* document Step-2 Wave 2 workflow activations (#2159, #2314, #2064, #2071)
- *(release)* verify ubuntu-22.04 pinning and GLIBC_2.36 Debian 12 smoke test ([#2159](https://github.com/DecapodLabs/decapod/pull/2159))
- *(ci)* verify --retry-all-errors ([#2064](https://github.com/DecapodLabs/decapod/pull/2064)) and Bash 3.2 base regex guard ([#2314](https://github.com/DecapodLabs/decapod/pull/2314))
- *(ci)* verify attempt-scoped integration artifact names ([#2071](https://github.com/DecapodLabs/decapod/pull/2071))
- *(config)* reconcile reviewed_sources_digest for Step-2 Wave 2 workflows
- add --retry-all-errors and attempt-scoped integration artifacts (#2064, #2071)
- *(carrier)* guard non-commit base regex check for stock macOS Bash 3.2 ([#2314](https://github.com/DecapodLabs/decapod/pull/2314))
- *(release)* pin GNU Linux cargo-dist runners to ubuntu-22.04 and enforce GLIBC_2.36 floor ([#2159](https://github.com/DecapodLabs/decapod/pull/2159))
- *(release-projections)* refresh managed projections for decapod v0.193.1

## [0.193.1](https://github.com/DecapodLabs/decapod/compare/v0.193.0...v0.193.1) - 2026-12-15

### Added

- *(ci)* admit Wave-2 reviewed workflow/carrier digests (#2159, #2314, #2064, #2071)

### Other

- *(governance)* rebind canonical spec reviews for final Step-2 Wave 1 candidate
- *(specs)* refresh generated spec projections after Step-2 Wave 1 test fixes
- *(ci)* anchor compile recipe extraction on Compile shared source-CI profile step
- *(release)* accept multi-item needs list containing release-owner for #2258
- *(ci)* align NO_CHANGE env assertion with #2080 constitution-sync workflow
- *(readiness)* seed separate-consumer baseline in Wave-2 CI digest test
- *(release-pin)* pin .decapod/managed/Dockerfile.decapod to decapod v0.193.0
- *(governance)* re-bind canonical spec reviews for decapod v0.193.0
- *(governance)* bind canonical spec reviews for Step-2 Wave 1
- *(specs)* refresh managed projections and Dockerfile pin for decapod v0.193.0
- *(config)* update reviewed_sources_digest for Step-2 Wave 1 workflow activations
- *(specs)* document Step-2 Wave 1 workflow activations and Wave-2 admissions in OPERATIONS.md
- *(#2241)* align bazel_repository_cache_test split boundary with Rustup retry step
- *(#2258)* update source_ci_profile_policy for split native image build and merge jobs
- *(#2258)* update release_workflow_policy for native amd64/arm64 build and merge jobs
- *(ci)* align readiness_profile tests for native release-images.yml and Wave-2 admissions
- *(#2258)* build and publish release container images natively for amd64 and arm64
- *(#2241)* activate bounded Rustup transient download recovery in source-ci-profile action
- *(#2080)* verify release-branch replacement push parents in constitution-sync.yml
- *(#2073)* activate report-only governed docs_autosync.yml recovery workflow
- *(governance)* initialize Step-2 Wave 1 journal for CI/Release workflow activations

## [0.193.0](https://github.com/DecapodLabs/decapod/compare/v0.192.0...v0.193.0) - 2026-12-15

### Added

- *(#1367)* re-export cold-replacement continuation API from crate root
- *(#2159)* export core::gnu_libc_floor module
- *(#2159)* add GNU Linux glibc compatibility floor contract and verifier
- *(ci)* admit reviewed attempt-scoped and bounded-retry ci.yml digest (#2064, #2071)
- *(ci)* define ATTEMPT_SCOPED_WORKFLOW_DIGEST in source_ci_profile.rs (#2064, #2071)
- *(ci)* admit reviewed Bash 3.2 source-ci-profile carrier digest in readiness controller ([#2314](https://github.com/DecapodLabs/decapod/pull/2314))
- *(workspace-gc)* recover exact-head standalone PR association and preserve ledger-owned active claims ([#2034](https://github.com/DecapodLabs/decapod/pull/2034))
- *(observe)* apply #2394 source-led provenance tracing to .decapod/managed/specs/INTERFACES.md
- *(observe)* apply #2394 source-led provenance tracing to .decapod/managed/specs/ARCHITECTURE.md
- *(observe)* apply #2394 source-led provenance tracing to tests/observability_projections.rs
- *(observe)* apply #2394 source-led provenance tracing to src/decapod/lib.rs
- *(observe)* apply #2394 source-led provenance tracing to src/decapod/cli.rs
- *(observe)* apply #2394 source-led provenance tracing to src/decapod/core/observability_projections.rs
- *(observe)* apply #2394 source-led provenance tracing to src/decapod/core/observability_projections/server.rs
- *(observe)* apply #2394 source-led provenance tracing to src/decapod/core/observability_projections/evidence_ref.rs
- *(observe)* apply #2394 source-led provenance tracing to src/decapod/core/observability_projections/source_provenance.rs
- *(verification)* add composed-contract seam exploration, buggy unfenced fixture, and exact replay token checks to Tear pilot ([#2382](https://github.com/DecapodLabs/decapod/pull/2382))
- *(interop)* add read-only project lifecycle discovery and host governance entry ([#2144](https://github.com/DecapodLabs/decapod/pull/2144))
- *(plan)* add session-native cold-replacement continuation recovery ([#1367](https://github.com/DecapodLabs/decapod/pull/1367))
- *(observe)* classify autonomous progress vs genuine external prerequisites without approval routing ([#2054](https://github.com/DecapodLabs/decapod/pull/2054))
- *(context)* add bounded source-bound architectural micrographs and handoff lineage ([#2040](https://github.com/DecapodLabs/decapod/pull/2040))
- *(aptitude)* govern correction-derived team conventions with host-parity resolution ([#2045](https://github.com/DecapodLabs/decapod/pull/2045))
- *(decide)* add material delegated decision accounting and handoff supersession lineage ([#2053](https://github.com/DecapodLabs/decapod/pull/2053))
- *(knowledge)* add reusable evidence-backed engineering lessons and verification recipes ([#2401](https://github.com/DecapodLabs/decapod/pull/2401))
- *(constitution)* strengthen falsifiable outcome-first doctrine and targeted retrieval fixtures ([#2400](https://github.com/DecapodLabs/decapod/pull/2400))

### Fixed

- *(onboarding)* deduplicate Darkmatter setup review copy for clean PTY wrap
- *(#2144)* parse config.toml via toml::from_str and check repo.backend
- *(decide)* allow explicit same-question supersession in record_material_decision ([#2053](https://github.com/DecapodLabs/decapod/pull/2053))
- *(aptitude)* iterate by_prop.values() to satisfy clippy::for_kv_map ([#2045](https://github.com/DecapodLabs/decapod/pull/2045))
- *(workspace)* preserve same-owner authoring continuity after reclaim ([#2390](https://github.com/DecapodLabs/decapod/pull/2390))
- *(validation)* carry same-owner reclaim continuity in validation history ([#2390](https://github.com/DecapodLabs/decapod/pull/2390))
- *(todo)* preserve same-owner historical reclaim metadata across lease expiry ([#2390](https://github.com/DecapodLabs/decapod/pull/2390))
- *(custody)* admit same-owner reclaim after lease expiry in task_journal ([#2390](https://github.com/DecapodLabs/decapod/pull/2390))

### Other

- *(governance)* re-bind canonical spec reviews after docs and onboarding sync
- *(specs)* refresh managed projections after docs and onboarding sync
- *(agent)* sync config-schema.md for consolidated 28-PR merge train
- *(governance)* bind canonical spec reviews for consolidated 28-PR merge train
- *(specs)* refresh managed projections for consolidated 28-PR merge train
- *(specs)* consolidate authored living-spec updates from PRs #2409-#2442
- consolidate PR #2434 (#2159 GNU Linux GLIBC_2.36 floor and Step-1 release admission)
- consolidate PR #2433 (#2258 Step-1 native amd64/arm64 release-images controller admission)
- consolidate PR #2432 (#2064/#2071 Step-1 attempt-scoped CI admission)
- consolidate PR #2431 (#2314 Step-1 Bash 3.2 controller admission)
- consolidate PR #2416 (#2080 Step-1 constitution-sync controller admission)
- consolidate PR #2414 (#2241 Step-1 rustup controller admission)
- consolidate PR #2413 (#2073 Step-1 docs_autosync controller admission)
- consolidate PR #2442 (#2035 coordinated workspace admission lease)
- consolidate PR #2440 (#2168 hosted workspace retirement fence)
- consolidate PR #2439 (#1989 cloud sign-in priority)
- consolidate PR #2430 (#2034 exact-head workspace GC)
- consolidate PR #2428 (#2393 canonical darkmatter URLs)
- consolidate PR #2411 (#2397 canonical darkmatter selector)
- consolidate PR #2441 (#2035 worker disk volume reserve)
- consolidate PR #2438 (#2214 embedding guidance)
- consolidate PR #2437 (#2144 host lifecycle discovery)
- consolidate PR #2436 (#1367 cold continuation)
- consolidate PR #2435 (#2130/#2121 daemonless interop)
- consolidate PR #2429 (#2394 source provenance)
- consolidate PR #2427 (#2053 material decision accounting)
- consolidate PR #2425 (#2040 bounded micrographs)
- consolidate PR #2424 (#2382 tear composed seam)
- consolidate PR #2422 (#2054 autonomous progress blockers)
- consolidate PR #2420 (#2401 reusable lessons)
- consolidate PR #2419 (#2136/#1400 validate cloud check)
- consolidate PR #2417 (#2045 correction conventions)
- consolidate PR #2410 (#2046 calibrated advisory assessment)
- consolidate PR #2409 (#2400 falsifiable engineering doctrine)
- *(governance)* initialize consolidated merge-train journal for PRs #2409-#2442
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2442
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2441
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2440
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2439
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2438
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2437
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2436
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2435
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2434
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2433
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2432
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2431
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2430
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2429
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2428
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2427
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2425
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2424
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2422
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2420
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2419
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2417
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2416
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2414
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2413
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2411
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2410
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a6bb6d397)
- *(specs)* refresh managed projections after reconciling origin/master (a6bb6d397)
- reconcile origin/master (a6bb6d397) into pr2409
- *(#2073)* align canonical spec review dispositions for PR #2413
- *(#2033)* align canonical spec review dispositions for PR #2412
- *(#2397)* align canonical spec review dispositions for PR #2411
- *(#2400)* record unchanged-with-reason dispositions for fingerprint-only specs
- *(#2046)* align canonical spec review dispositions for PR #2410
- *(#2400)* align canonical spec review dispositions for PR #2409
- *(#2035)* align canonical spec review dispositions
- *(#2035)* align canonical spec review dispositions
- *(#2168)* record unchanged-with-reason spec review dispositions
- *(#1989)* record unchanged-with-reason spec review dispositions
- *(#2144)* re-bind canonical spec reviews
- *(#2144)* refresh managed spec projections
- *(#2144)* restore test dir permissions via PermissionsExt::from_mode(0o755)
- *(#1367)* re-bind canonical spec reviews
- *(#1367)* refresh managed spec projections
- *(#2130)* re-bind canonical spec reviews
- *(#2130)* refresh managed spec projections
- *(#2121)* assert cold client B owns claimed task in todo list JSON
- *(#2159)* re-bind canonical spec reviews
- *(#2159)* refresh managed spec projections
- *(#2159)* sort pub mod gnu_libc_floor in core/mod.rs per rustfmt
- *(#2159)* re-bind canonical spec reviews
- *(#2159)* refresh managed spec projections
- *(#2159)* format assert_eq! in readiness_profile tests per rustfmt
- *(#2159)* wrap long line in gnu_libc_floor.rs per rustfmt
- *(#2258)* re-bind canonical spec reviews
- *(#2258)* refresh managed spec projections
- *(#2258)* format assert_eq! in readiness_profile tests per rustfmt
- *(#2064)* re-bind canonical spec reviews
- *(#2064)* refresh managed spec projections
- *(#2064)* format ATTEMPT_SCOPED_WORKFLOW_DIGEST tuple per rustfmt
- *(#2064)* re-bind canonical spec reviews
- *(#2064)* refresh managed spec projections
- *(#2064)* reference readiness_profile::ATTEMPT_SCOPED_WORKFLOW_DIGEST
- *(#2064)* host ATTEMPT_SCOPED_WORKFLOW_DIGEST in readiness_profile.rs
- *(#2064)* keep pinned source_ci_profile.rs unchanged for Step-1 admission
- *(#2314)* bind trajectory run-2314-bash32-carrier to task bugs_01m9tp9eemp6m3ek
- *(#2064)* bind trajectory run-2064-2071-ci-admission to task bugs_01m9tpnbmsw7q551
- *(#2034)* bind trajectory run-2034-exact-head to task bugs_01m9tenw3r18fnrt
- *(#2159)* bind canonical spec reviews
- *(#2159)* refresh managed spec projections
- *(#2159)* document GNU Linux glibc compatibility floor in OPERATIONS.md
- *(#2159)* cover glibc-floor release.yml digest admission
- *(#2159)* admit glibc-floor release.yml digest in readiness_profile
- *(#2258)* bind canonical spec reviews
- *(#2258)* refresh managed spec projections
- *(#2258)* document native amd64/arm64 release-images.yml admission in OPERATIONS.md
- *(#2258)* cover native amd64/arm64 release-images.yml digest admission
- *(#2258)* admit native amd64/arm64 release-images.yml digest in readiness_profile
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into issue-2035-admission
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into issue-1989
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into issue-2168
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into issue-2035-reserve
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into issue-2214
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into issue-2064-2071
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into issue-2314
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into issue-2034
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into issue-2144
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into issue-1367
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into issue-2130
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into issue-2394
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into issue-2382
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into issue-2393
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into issue-2040
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into pr2416-2080
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into pr2414-2241
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into pr2413-2073
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into pr2412-2033
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into pr2411-2397
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into pr2410-2046
- *(governance)* re-bind canonical spec reviews after reconciling origin/master ([#2400](https://github.com/DecapodLabs/decapod/pull/2400))
- *(specs)* refresh managed projections after reconciling origin/master ([#2400](https://github.com/DecapodLabs/decapod/pull/2400))
- *(specs)* remove diff3 marker in ARCHITECTURE.md after reconciling origin/master ([#2400](https://github.com/DecapodLabs/decapod/pull/2400))
- reconcile origin/master (a4cc20a35) into pr2409-2400
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into issue-2053
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into pr2422-2054
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into pr2420-2401
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into pr2419-2136
- *(governance)* re-bind canonical spec reviews after reconciling origin/master (a4cc20a35)
- *(specs)* refresh managed projections after reconciling origin/master (a4cc20a35)
- reconcile origin/master (a4cc20a35) into pr2417-2045
- *(governance)* re-bind canonical spec reviews for #2394
- *(specs)* refresh managed projections after test helper fix ([#2394](https://github.com/DecapodLabs/decapod/pull/2394))
- *(observe)* use existing git/bin helpers and decide schema in #2394 integration test
- *(governance)* record trajectory, claim, and spec reviews for #2064/#2071
- *(specs)* refresh managed projections for #2064/#2071
- *(release)* pin Dockerfile.decapod to 0.192.0 (#2064, #2071)
- *(specs)* document #2064/#2071 ci.yml Step-1 admission in OPERATIONS.md
- *(ci)* verify attempt-scoped and bounded-retry ci.yml admission preserves check plan (#2064, #2071)
- *(governance)* record trajectory, claim, and spec reviews for #2314
- *(specs)* refresh managed projections for #2314
- *(release)* pin Dockerfile.decapod to 0.192.0 ([#2314](https://github.com/DecapodLabs/decapod/pull/2314))
- *(specs)* document #2314 Bash 3.2 carrier Step-1 admission in OPERATIONS.md
- *(ci)* verify path-bound Bash 3.2 source-ci-profile carrier admission ([#2314](https://github.com/DecapodLabs/decapod/pull/2314))
- *(governance)* re-bind canonical spec reviews for #2053
- *(specs)* refresh managed projections after supersession fix ([#2053](https://github.com/DecapodLabs/decapod/pull/2053))
- *(governance)* record trajectory, claim, and spec reviews for #2034
- *(specs)* refresh managed projections for #2034
- *(release)* pin Dockerfile.decapod to 0.192.0 ([#2034](https://github.com/DecapodLabs/decapod/pull/2034))
- *(specs)* document exact-head workspace GC fixture in VALIDATION.md ([#2034](https://github.com/DecapodLabs/decapod/pull/2034))
- *(specs)* document exact-head standalone PR recovery in OPERATIONS.md ([#2034](https://github.com/DecapodLabs/decapod/pull/2034))
- *(workspace-gc)* verify exact-head standalone PR recovery and ledger-owned active-claim preservation ([#2034](https://github.com/DecapodLabs/decapod/pull/2034))
- *(governance)* re-bind canonical spec reviews for #2401
- *(specs)* refresh managed projections after provenance fix ([#2401](https://github.com/DecapodLabs/decapod/pull/2401))
- *(knowledge)* use valid hex commit provenance strings in #2401 test
- *(governance)* re-bind canonical spec reviews for #2136/#1400
- *(specs)* refresh managed projections for #2136/#1400
- *(specs)* document #2136/#1400 local validation latency reduction in VALIDATION.md
- *(specs)* add authored #2136/#1400 is_cloud_backend reuse section to ARCHITECTURE.md
- *(governance)* record #2394 claim, trajectory, and canonical spec reviews
- *(governance)* re-bind canonical spec reviews after 0.192.0 pin ([#2144](https://github.com/DecapodLabs/decapod/pull/2144))
- *(governance)* re-bind canonical spec reviews after 0.192.0 pin ([#1367](https://github.com/DecapodLabs/decapod/pull/1367))
- *(specs)* refresh managed projections for #2394
- *(specs)* pin managed Dockerfile.decapod to 0.192.0 ([#2394](https://github.com/DecapodLabs/decapod/pull/2394))
- *(governance)* re-bind canonical spec reviews after 0.192.0 pin (#2130-2121)
- *(governance)* re-bind canonical spec reviews after 0.192.0 pin ([#2040](https://github.com/DecapodLabs/decapod/pull/2040))
- *(governance)* re-bind canonical spec reviews after 0.192.0 pin ([#2054](https://github.com/DecapodLabs/decapod/pull/2054))
- *(governance)* record #2382 claim, trajectory, and canonical spec reviews
- *(specs)* refresh managed projections for #2382
- *(specs)* pin managed Dockerfile.decapod to 0.192.0 ([#2382](https://github.com/DecapodLabs/decapod/pull/2382))
- *(specs)* document composed-contract Tear seam architecture in ARCHITECTURE.md ([#2382](https://github.com/DecapodLabs/decapod/pull/2382))
- *(specs)* document Tear composed-contract seam verification in VALIDATION.md ([#2382](https://github.com/DecapodLabs/decapod/pull/2382))
- *(verification)* verify Tear composed-contract seam counterexample and exact replay token ([#2382](https://github.com/DecapodLabs/decapod/pull/2382))
- *(governance)* re-bind canonical spec reviews for #2053
- *(specs)* refresh managed projections after test actor fix ([#2053](https://github.com/DecapodLabs/decapod/pull/2053))
- *(decide)* use verified actors for federation-backed handoff decision test ([#2053](https://github.com/DecapodLabs/decapod/pull/2053))
- *(governance)* record #2393 claim, trajectory, and canonical spec reviews
- *(specs)* refresh managed projections for #2393
- *(specs)* pin managed Dockerfile.decapod to 0.192.0 ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update .decapod/managed/specs/INTERFACES.md for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update tests/unit/core/propodus_tests.rs for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update tests/unit/core/cloud_project_tests.rs for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update tests/doc_alignment.rs for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update tests/common/cloud_managed_scenarios.rs for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update tests/cloud_dpop_e2e_1878.rs for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update tests/cloud_admin_boundary.rs for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update docs/trust-and-egress-inventory.md for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update docs/book/theme/index.hbs for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update docs/book/src/workflows/multi-agent.md for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update docs/book/src/reference/propodus.md for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update docs/book/src/reference/cloud-projects.md for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update docs/book/src/quickstart.md for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update docs/book/src/introduction.md for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update docs/book/src/index.md for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update docs/book/src/concepts/faq.md for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update src/decapod/lib.rs for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update src/decapod/onboarding.rs for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update src/decapod/core/cloud_admin.rs for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update src/decapod/core/cloud_mfa.rs for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(cloud)* update src/decapod/core/cloud_client.rs for canonical Darkmatter destination URL ([#2393](https://github.com/DecapodLabs/decapod/pull/2393))
- *(governance)* re-bind canonical spec reviews for #2401
- *(specs)* refresh managed projections after test fix ([#2401](https://github.com/DecapodLabs/decapod/pull/2401))
- *(governance)* re-bind canonical spec reviews for #2045
- *(knowledge)* qualify crate::db::initialize_knowledge_db in reusable lessons test ([#2401](https://github.com/DecapodLabs/decapod/pull/2401))
- *(specs)* refresh managed projections after clippy fix ([#2045](https://github.com/DecapodLabs/decapod/pull/2045))
- *(governance)* record #2390 claim, trajectory, and canonical spec reviews
- *(specs)* refresh managed projections for #2390
- *(specs)* pin managed Dockerfile.decapod to 0.192.0 ([#2390](https://github.com/DecapodLabs/decapod/pull/2390))
- *(specs)* document same-owner reclaim after lease expiry in ARCHITECTURE.md ([#2390](https://github.com/DecapodLabs/decapod/pull/2390))
- *(verify)* cover same-owner reclaim historical completion with complete_prepared_task_for_test ([#2390](https://github.com/DecapodLabs/decapod/pull/2390))
- *(custody)* cover same-owner reclaim after lease expiry and negative controls ([#2390](https://github.com/DecapodLabs/decapod/pull/2390))
- *(governance)* record #2136/#1400 claim, trajectory, and canonical spec reviews
- *(specs)* refresh managed projections for #2136/#1400
- *(specs)* pin managed Dockerfile.decapod to 0.192.0 (#2136, #1400)
- *(specs)* document validate_all is_cloud_backend reuse (#2136, #1400)
- *(validate)* reuse precomputed is_cloud_backend across local validation gates (#2136, #1400)
- *(governance)* bind reviewed specifications for #2035-admission against 584888b5c
- *(merge)* reconcile accepted origin/master 584888b5c for #2035-admission
- *(governance)* bind reviewed specifications for #1989 against 584888b5c
- *(merge)* reconcile accepted origin/master 584888b5c for #1989
- *(governance)* bind reviewed specifications for #2168 against 584888b5c
- *(merge)* reconcile accepted origin/master 584888b5c for #2168
- *(governance)* bind reviewed specifications for #2035-reserve against 584888b5c
- *(merge)* reconcile accepted origin/master 584888b5c for #2035-reserve
- *(governance)* bind reviewed specifications for #2214 against 584888b5c
- *(specs)* pin managed Dockerfile.decapod to 0.192.0 ([#2144](https://github.com/DecapodLabs/decapod/pull/2144))
- *(specs)* pin managed Dockerfile.decapod to 0.192.0 ([#1367](https://github.com/DecapodLabs/decapod/pull/1367))
- *(merge)* reconcile accepted origin/master 584888b5c for #2214
- *(specs)* pin managed Dockerfile.decapod to 0.192.0 (#2130-2121)
- *(specs)* pin managed Dockerfile.decapod to 0.192.0 ([#2054](https://github.com/DecapodLabs/decapod/pull/2054))
- *(specs)* pin managed Dockerfile.decapod to 0.192.0 ([#2040](https://github.com/DecapodLabs/decapod/pull/2040))
- *(specs)* pin managed Dockerfile.decapod to 0.192.0 ([#2045](https://github.com/DecapodLabs/decapod/pull/2045))
- *(governance)* record #2144 claim, trajectory, and canonical spec reviews
- *(governance)* record #1367 claim, trajectory, and canonical spec reviews
- *(governance)* record #2130-2121 claim, trajectory, and canonical spec reviews
- *(governance)* record #2054 claim, trajectory, and canonical spec reviews
- *(governance)* record #2040 claim, trajectory, and canonical spec reviews
- *(governance)* record #2045 claim, trajectory, and canonical spec reviews
- *(governance)* record #2053 claim, trajectory, and canonical spec reviews
- *(governance)* record #2401 claim, trajectory, and canonical spec reviews
- *(specs)* refresh managed projections for #2144
- *(specs)* document read-only host project lifecycle discovery ([#2144](https://github.com/DecapodLabs/decapod/pull/2144))
- *(interop)* verify six-state read-only host lifecycle discovery and fail-closed entry ([#2144](https://github.com/DecapodLabs/decapod/pull/2144))
- *(specs)* refresh managed projections for #1367
- *(specs)* document session-native cold-replacement continuation recovery ([#1367](https://github.com/DecapodLabs/decapod/pull/1367))
- *(plan)* verify cold-replacement continuation recovery, stale proofs, and external blockers ([#1367](https://github.com/DecapodLabs/decapod/pull/1367))
- *(specs)* refresh managed projections for #2130/#2121
- *(specs)* document provider-independent daemonless and independent-client conformance (#2130, #2121)
- *(interop)* prove provider-independent daemonless lifecycle and independent client handoff (#2130, #2121)
- *(specs)* refresh managed projections for #2054
- *(specs)* document autonomous progress vs genuine external prerequisites ([#2054](https://github.com/DecapodLabs/decapod/pull/2054))
- *(specs)* refresh managed projections for #2040
- *(specs)* document bounded source-bound architectural micrographs ([#2040](https://github.com/DecapodLabs/decapod/pull/2040))
- *(specs)* refresh managed projections for #2045
- *(specs)* document correction-derived team conventions and host-parity guidance ([#2045](https://github.com/DecapodLabs/decapod/pull/2045))
- *(specs)* refresh managed projections for #2053 material decision accounting
- *(specs)* document material delegated decision accounting in ARCHITECTURE.md ([#2053](https://github.com/DecapodLabs/decapod/pull/2053))
- *(governance)* initialize #2053 material decision accounting workspace
- *(specs)* refresh managed projections for #2401 reusable lessons
- *(specs)* document reusable engineering lessons and verification recipes in ARCHITECTURE.md ([#2401](https://github.com/DecapodLabs/decapod/pull/2401))
- *(knowledge)* cover reusable lessons, external advisory, controls, and promotion guard ([#2401](https://github.com/DecapodLabs/decapod/pull/2401))
- *(governance)* initialize #2401 reusable lessons workspace
- *(governance)* bind reviewed specifications for #2080 against 584888b5c
- *(merge)* reconcile accepted master 584888b5c for #2080
- *(governance)* bind reviewed specifications for #2241 against 584888b5c
- *(merge)* reconcile accepted master 584888b5c for #2241
- *(governance)* bind reviewed specifications for #2073 against 584888b5c
- *(merge)* reconcile accepted master 584888b5c for #2073
- *(governance)* bind reviewed specifications for #2033 against 584888b5c
- *(merge)* reconcile accepted master 584888b5c for #2033
- *(governance)* bind reviewed specifications for #2397 against 584888b5c
- *(merge)* reconcile accepted master 584888b5c for #2397
- *(governance)* bind reviewed specifications for #2046 against 584888b5c
- *(merge)* reconcile accepted master 584888b5c for #2046
- *(governance)* bind reviewed specifications for #2400 after 0.192.0 Dockerfile pin
- *(specs)* refresh 0.192.0 Dockerfile pin for #2400
- *(governance)* bind reviewed specifications for #2400 against 584888b5c
- *(merge)* reconcile accepted master 584888b5c for #2400
- *(governance)* bind reviewed specifications for #2400 against e88cb2057
- *(merge)* reconcile accepted master e88cb2057 for #2400
- *(governance)* bind reviewed specifications for #2400
- *(merge)* reconcile accepted master d9035d4c2 for #2400
- *(governance)* record falsifiable PR claim for #2400
- *(specs)* refresh manifest config_input_hash after config digest reconciliation ([#2400](https://github.com/DecapodLabs/decapod/pull/2400))
- *(config)* reconcile reviewed_sources_digest for v0.189.0 ([#2400](https://github.com/DecapodLabs/decapod/pull/2400))
- *(governance)* restore v0.189.0 managed Dockerfile pin and refresh specs ([#2400](https://github.com/DecapodLabs/decapod/pull/2400))
- Accept darkmatter as the canonical hosted backend and retain cloud compatibility
- Accept darkmatter as the canonical hosted backend and retain cloud compatibility
- Refresh .manifest.json for exact hosted retirement
- Refresh VALIDATION.md for exact hosted retirement
- Refresh SEMANTICS.md for exact hosted retirement
- Refresh SECURITY.md for exact hosted retirement
- Refresh README.md for exact hosted retirement
- Refresh OPERATIONS.md for exact hosted retirement
- Refresh INTERFACES.md for exact hosted retirement
- Refresh INTENT.md for exact hosted retirement
- Refresh ARCHITECTURE.md for exact hosted retirement
- Refresh Dockerfile.decapod for exact hosted retirement
- Record exact Cloud retirement fence verification
- Measure the checkout reclaimed by an exact custody fence
- Bind hosted retirement to the current custody in VALIDATION.md
- Bind hosted retirement to the current custody in OPERATIONS.md
- Bind hosted retirement to the current custody in cloud_workspace.rs
- Bind hosted retirement to the current custody in workspace_gc.rs
- Reproduce Cloud retirement of an unmatched custody fence
- Record managed Rust worker disk reserve scope
- Refresh .manifest.json for managed Rust worker reserve
- Refresh VALIDATION.md for managed Rust worker reserve
- Refresh SEMANTICS.md for managed Rust worker reserve
- Refresh SECURITY.md for managed Rust worker reserve
- Refresh README.md for managed Rust worker reserve
- Refresh OPERATIONS.md for managed Rust worker reserve
- Refresh INTERFACES.md for managed Rust worker reserve
- Refresh INTENT.md for managed Rust worker reserve
- Refresh ARCHITECTURE.md for managed Rust worker reserve
- Record managed worker volume reserve verification
- Accept the fixture reserve independently of Rust recipes
- Read the accepted worker policy through validation Git
- Enforce managed Rust worker disk reserve in VALIDATION.md
- Enforce managed Rust worker disk reserve in OPERATIONS.md
- Enforce managed Rust worker disk reserve in tests.rs
- Enforce managed Rust worker disk reserve in rust_worker.rs
- Enforce managed Rust worker disk reserve in workspace_capacity.rs
- Enforce managed Rust worker disk reserve in native_proof.rs
- Enforce managed Rust worker disk reserve in bounded_process.rs
- Record managed Rust worker disk reserve scope
- Refresh .manifest.json for coordinated workspace admission
- Refresh VALIDATION.md for coordinated workspace admission
- Refresh SEMANTICS.md for coordinated workspace admission
- Refresh SECURITY.md for coordinated workspace admission
- Refresh README.md for coordinated workspace admission
- Refresh OPERATIONS.md for coordinated workspace admission
- Refresh INTERFACES.md for coordinated workspace admission
- Refresh INTENT.md for coordinated workspace admission
- Refresh ARCHITECTURE.md for coordinated workspace admission
- Record verified linked and standalone allocation behavior
- Compare checkout inventory before and after denied clone admission
- Describe coordinated workspace admission in VALIDATION.md
- Describe coordinated workspace admission in OPERATIONS.md
- Coordinate new workspace admission in container_tests.rs
- Coordinate new workspace admission in workspace_tests.rs
- Coordinate new workspace admission in container.rs
- Coordinate new workspace admission in workspace.rs
- Coordinate new workspace admission in workspace_lifecycle.rs
- Record the concurrent workspace admission scope
- Bind the independently tested workspace diagnostic claim
- Bind the Cloud workspace review to the exact source
- Refresh the Cloud workspace diagnostic evidence in VALIDATION.md
- Refresh the Cloud workspace diagnostic evidence in SEMANTICS.md
- Refresh the Cloud workspace diagnostic evidence in SECURITY.md
- Refresh the Cloud workspace diagnostic evidence in README.md
- Refresh the Cloud workspace diagnostic evidence in OPERATIONS.md
- Refresh the Cloud workspace diagnostic evidence in INTERFACES.md
- Refresh the Cloud workspace diagnostic evidence in INTENT.md
- Refresh the Cloud workspace diagnostic evidence in ARCHITECTURE.md
- Refresh the Cloud workspace diagnostic evidence in .manifest.json
- Document Cloud sign-in priority in INTERFACES
- Document Cloud sign-in priority in ARCHITECTURE
- Document Cloud sign-in priority in INTENT
- Show Cloud sign-in before task custody actions
- Test sign-in priority in a signed-out Cloud workspace
- Refresh .manifest.json for v0.181.9
- Refresh VALIDATION.md for v0.181.9
- Refresh SEMANTICS.md for v0.181.9
- Refresh SECURITY.md for v0.181.9
- Refresh README.md for v0.181.9
- Refresh OPERATIONS.md for v0.181.9
- Refresh INTERFACES.md for v0.181.9
- Refresh INTENT.md for v0.181.9
- Refresh ARCHITECTURE.md for v0.181.9
- Refresh Dockerfile.decapod for v0.181.9
- Record verified Rust host guidance and specification review
- Document reviewed linked Rust host compatibility boundary
- Document pinned Rust host deployment and compatible rollback ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- Record the approved pinned Rust host guidance plan
- Refresh .manifest.json after the signed TOML materiality release
- Refresh VALIDATION.md after the signed TOML materiality release
- Refresh SEMANTICS.md after the signed TOML materiality release
- Refresh SECURITY.md after the signed TOML materiality release
- Refresh README.md after the signed TOML materiality release
- Refresh OPERATIONS.md after the signed TOML materiality release
- Refresh INTERFACES.md after the signed TOML materiality release
- Refresh INTENT.md after the signed TOML materiality release
- Refresh ARCHITECTURE.md after the signed TOML materiality release
- Refresh Dockerfile.decapod after the signed TOML materiality release
- Record verified Rustup controller evidence
- Restore the reviewed Rustup controller specification
- Record current-base review for the Rustup controller prerequisite
- Integrate signed master after the signed TOML materiality release
- Refresh .manifest.json for the Rustup controller
- Refresh VALIDATION.md for the Rustup controller
- Refresh SEMANTICS.md for the Rustup controller
- Refresh SECURITY.md for the Rustup controller
- Refresh README.md for the Rustup controller
- Refresh OPERATIONS.md for the Rustup controller
- Refresh INTERFACES.md for the Rustup controller
- Refresh INTENT.md for the Rustup controller
- Refresh ARCHITECTURE.md for the Rustup controller
- Refresh Dockerfile.decapod for the Rustup controller
- Record the verified Rustup controller scope and catalog
- Document the release order for the reviewed Rustup retry
- Verify the reviewed Rustup carrier remains scoped to its path
- Admit the reviewed GitHub Actions Rustup carrier digest
- Scope the controller prerequisite for shared Rustup retries
- Refresh .manifest.json for v0.174.1
- Refresh VALIDATION.md for v0.174.1
- Refresh SEMANTICS.md for v0.174.1
- Refresh SECURITY.md for v0.174.1
- Refresh README.md for v0.174.1
- Refresh OPERATIONS.md for v0.174.1
- Refresh INTERFACES.md for v0.174.1
- Refresh INTENT.md for v0.174.1
- Refresh ARCHITECTURE.md for v0.174.1
- Refresh Dockerfile.decapod for v0.174.1
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.173.3
- Refresh VALIDATION.md for v0.173.3
- Refresh SEMANTICS.md for v0.173.3
- Refresh SECURITY.md for v0.173.3
- Refresh README.md for v0.173.3
- Refresh OPERATIONS.md for v0.173.3
- Refresh INTERFACES.md for v0.173.3
- Refresh INTENT.md for v0.173.3
- Refresh ARCHITECTURE.md for v0.173.3
- Refresh Dockerfile.decapod for v0.173.3
- Verify the scheduled docs admission is exact and path scoped
- Admit the reviewed scheduled docs recovery workflow
- Integrate current signed master
- Refresh the managed spec manifest
- Refresh the VALIDATION.md projection
- Refresh the SEMANTICS.md projection
- Refresh the SECURITY.md projection
- Refresh the README.md projection
- Refresh the OPERATIONS.md projection
- Define the MCP tool discovery extension
- Describe MCP discovery registry and cursor identity
- Specify bounded task-scoped MCP schema discovery
- Document the MCP tool list byte limit
- Document exact MCP schema discovery
- Verify MCP discovery limits and session scope over stdio
- Pass the MCP byte budget to the stdio server
- Page MCP tools and serve exact schema selections
- Expose the MCP tool list byte budget
- Refresh the managed spec manifest
- Refresh the VALIDATION.md projection
- Refresh the SEMANTICS.md projection
- Refresh the SECURITY.md projection
- Refresh the README.md projection
- Refresh the OPERATIONS.md projection
- Document the scheduled docs drift report
- Record the scheduled docs controller prerequisite
- Specify scheduled docs drift recovery outcomes
- Verify the exact scheduled docs workflow digest and path
- Admit the prospective scheduled docs recovery workflow
- Refresh the managed spec manifest
- Refresh the VALIDATION.md projection
- Refresh the SEMANTICS.md projection
- Refresh the SECURITY.md projection
- Refresh the README.md projection
- Refresh the OPERATIONS.md projection
- Document Constitution Sync replacement subjects and outputs
- Describe the independently reviewed release replacement workflow
- Capture intent for release replacement verification
- Verify Constitution Sync digest path and check catalog
- Admit the reviewed Constitution Sync workflow digest
- Prove release replacement and ordinary fast-forward verification
- Stage exact Constitution Sync release replacement workflow
- Record the advisory Laya specification review
- Refresh the generated VALIDATION.md projection
- Refresh the generated SEMANTICS.md projection
- Refresh the generated SECURITY.md projection
- Refresh the generated README.md projection
- Refresh the generated OPERATIONS.md projection
- Refresh the generated INTERFACES.md projection
- Refresh the generated INTENT.md projection
- Refresh the generated ARCHITECTURE.md projection
- Refresh the generated .manifest.json projection
- Document the advisory Laya mode and typed dispositions
- Describe independent proof rechecks after Laya execution
- Record the intent of advisory post-proof assessment
- Explain advisory assessment in the project config reference
- Document the advisory Laya configuration and receipts
- Verify advisory outage, omission, and required policy controls
- Preserve advisory mode across project configuration refresh
- Verify retained advisory assessment history
- Preserve current proof when the advisory worker cannot run
- Record advisory Laya unavailability and omission explicitly
- Separate advisory assessment from required proof decisions

## [0.192.0](https://github.com/DecapodLabs/decapod/compare/v0.191.0...v0.192.0) - 2026-12-14

### Added

- *(cloud)* add admitted observation publication seam, obligation ledger, and recovery lifecycle ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(observe)* preserve temporal facets, lineage, and history markers on timeline ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(replay)* bind (repository, stream, seq, event_id) evolution lineage and historical guards ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(rpc)* wire ContextResolveParams.as_of into knowledge::resolve_context ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(rpc)* add optional as_of timestamp to ContextResolveParams ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(cloud_context)* populate honest temporal facets on hosted context records ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(knowledge)* preserve separated temporal facets, revocation, and evolution lineage ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(federation)* add bounded historical node and keyset event queries ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(federation)* add revoke_node_at and record_node_temporal_metadata ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(rpc)* dispatch context.evidence.query and wire evidence_plan into context.resolve ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(observe)* classify context.evidence.query consultation provenance ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(interop)* catalog read-only context.evidence.query RPC operation ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(rpc)* register context.evidence.query and optional context.resolve evidence_plan ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(core)* export core::evidence_query module ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(context)* add bounded typed evidence-query AST and deterministic replay engine ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(ledger)* expose governed plan acceptance criterion APIs publicly ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(merge)* reconcile acceptance criteria, claim convergence fields, and check disclosures ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(observe)* export ExecutedCheckCoverageDisclosure and render coverage limits ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(observe)* surface check non-coverage, environmental assumptions, and claim challenges in validation plan projection ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(ledger)* surface check non-coverage, environmental assumptions, and challenge blockers in 4D report ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(trajectory)* add per-check coverage and environmental assumption disclosures ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(governance)* enforce claim accountability, criterion revisions, and challenge-correction-retest loop ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(plan)* add versioned predeclared acceptance criteria and proof invalidation ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(verify)* register typed REFLEXIVE_* blocker diagnostic labels ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(validation)* enforce reflexive pre-change reference and typed blockers in validation_runtime ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(core)* export reflexive_assurance module ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(assurance)* add reflexive pre-change adjudication and atomic promotion kernel ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(cli)* wire qualified gatekeeper check output and ValidationReport detector_evidence ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(cli)* add --format option to govern gatekeeper check ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(observe)* export DetectorCoverageProjection and project_validation_plan_with_detectors ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(observe)* project auto-discovered required detectors and staleness in validation_plan ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(validate)* execute qualified gatekeeper checks with observed coverage ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(validation)* enforce candidate-bound required-detector evidence on ValidationReport ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(validation)* qualify publication privacy controls and record observed coverage ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(gatekeeper)* qualify positive/clean controls and explicit observed scope ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(core)* export detector_qualification module ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(assurance)* add reusable detector qualification, scope accounting, and finding ledger ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))

### Fixed

- *(test)* initialize check_disclosures in obligation_ledger_tests trajectory literal ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(governance)* scope historical challenge proof checks to each challenge's invalidated refs ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(lib)* initialize check_disclosures in TrajectoryUpdate CLI handler ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(validation)* fail closed on missing pre-change base and strict verifier downgrade ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))

### Other

- Bind reviewed specifications for #2386 against master 884cbebc2841
- Reconcile accepted master for #2386 against master 884cbebc2841
- Bind reviewed specifications for #2385 against master 59c07faf118f
- Reconcile accepted master for #2385 against master 59c07faf118f
- Bind reviewed specifications for #2385 against master 66321e0e8bb3
- Reconcile accepted master for #2385 against master 66321e0e8bb3
- *(governance)* bind spec reviews after #2366 merge ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- reconcile origin/master ([#2366](https://github.com/DecapodLabs/decapod/pull/2366)) and refresh v0.191.0 specs ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- Bind reviewed specifications for #2366 against master 1905412e0f0b
- Reconcile accepted master for #2366 against master 1905412e0f0b
- *(governance)* bind spec reviews after #2384 merge ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- reconcile origin/master ([#2384](https://github.com/DecapodLabs/decapod/pull/2384)) and refresh v0.191.0 specs ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- Bind reviewed specifications for #2384 against master 111dd84afce6
- Reconcile accepted master for #2384 against master 111dd84afce6
- *(governance)* bind spec reviews after #2383 merge ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- reconcile origin/master ([#2383](https://github.com/DecapodLabs/decapod/pull/2383)) and refresh v0.191.0 specs ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(governance)* bind spec reviews after v0.191.0 reconciliation ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- reconcile origin/master v0.191.0 and refresh v0.191.0 projections ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- Bind reviewed specifications for #2383 against master afc4fa0b12e5
- Reconcile accepted master for #2383 against master afc4fa0b12e5
- *(governance)* bind spec reviews after #2353 merge ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- reconcile origin/master ([#2353](https://github.com/DecapodLabs/decapod/pull/2353)) and refresh v0.190.0 specs ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(governance)* bind spec reviews after #2360 merge ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- reconcile origin/master ([#2360](https://github.com/DecapodLabs/decapod/pull/2360)) and refresh v0.190.0 specs ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(governance)* bind spec reviews after #2358 merge ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- reconcile origin/master ([#2358](https://github.com/DecapodLabs/decapod/pull/2358)) and refresh v0.190.0 specs ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(governance)* bind spec reviews after #2357 docs sync ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(agent)* sync command-contracts.md after #2357 merge ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(governance)* bind spec reviews after #2357 merge ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- reconcile origin/master ([#2357](https://github.com/DecapodLabs/decapod/pull/2357)) and refresh v0.190.0 specs ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(governance)* bind spec reviews after Bazel symbol-strip fix ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(bazel)* strip symbols on Linux decapod executable to fit 128 MiB custody cap ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(governance)* bind spec reviews after #2352 merge ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- reconcile origin/master ([#2352](https://github.com/DecapodLabs/decapod/pull/2352)) and refresh v0.190.0 specs ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(governance)* bind spec reviews after #2351 merge ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- reconcile origin/master ([#2351](https://github.com/DecapodLabs/decapod/pull/2351)) and refresh v0.190.0 specs ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(governance)* bind spec reviews after v0.190.0 Dockerfile refresh ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(managed)* refresh Dockerfile.decapod pin to Decapod v0.190.0 ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(governance)* bind spec reviews after v0.190.0 manifest refresh ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(managed)* refresh specs manifest to Decapod v0.190.0 ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(governance)* bind spec reviews after v0.190.0 digest reconciliation ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(config)* reconcile reviewed_sources_digest for v0.190.0 ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(governance)* bind spec reviews after v0.190.0 merge ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- reconcile origin/master v0.190.0 ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(governance)* bind spec reviews to final committed diff ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(agent)* regenerate command-contracts.md and bind spec reviews ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- reconcile origin/master and record #2405 claim
- *(governance)* record falsifiable #2405 observation publication claim
- *(specs)* refresh 0.189.0 release projections for #2405
- *(governance)* reconcile proof profile digest and spec reviews ([#2405](https://github.com/DecapodLabs/decapod/pull/2405))
- *(govern)* refresh canonical spec reviews and trajectory after v0.185.0 docs sync ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(agent)* sync generated config-schema.md for Decapod v0.185.0 ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(govern)* refresh canonical spec reviews for Decapod v0.185.0 after 8fd6a0de1 merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for VALIDATION.md after 8fd6a0de1 merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for SEMANTICS.md after 8fd6a0de1 merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for SECURITY.md after 8fd6a0de1 merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for README.md after 8fd6a0de1 merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for OPERATIONS.md after 8fd6a0de1 merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for INTERFACES.md after 8fd6a0de1 merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for INTENT.md after 8fd6a0de1 merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for ARCHITECTURE.md after 8fd6a0de1 merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(managed)* refresh .manifest.json projection for Decapod v0.185.0 ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(managed)* refresh Dockerfile.decapod pin for Decapod v0.185.0 ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(merge)* reconcile with origin/master 8fd6a0de1 (v0.185.0) ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(govern)* record canonical spec reviews for Decapod v0.185.0 ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh Dockerfile.decapod for Decapod v0.185.0 ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh .manifest.json for Decapod v0.185.0 ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(govern)* record v0.185.0 canonical spec reviews for #2043
- *(release)* refresh .decapod/managed/Dockerfile.decapod for Decapod v0.185.0 ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(release)* refresh .decapod/managed/.manifest.json for Decapod v0.185.0 ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(govern)* record canonical spec reviews after v0.185.0 projection alignment ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(release)* align .decapod/managed/.manifest.json projection to v0.185.0 ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(govern)* record canonical spec reviews after v0.185.0 projection alignment ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(release)* align .decapod/managed/Dockerfile.decapod pin to v0.185.0 ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(release)* refresh .decapod/managed/Dockerfile.decapod projection for Decapod v0.185.0 alignment ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(release)* refresh .decapod/managed/.manifest.json projection for Decapod v0.185.0 alignment ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(govern)* record post-merge canonical spec reviews and checkpoint after #2376 ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh VALIDATION.md after #2376 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh SEMANTICS.md after #2376 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh SECURITY.md after #2376 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh README.md after #2376 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh OPERATIONS.md after #2376 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh INTERFACES.md after #2376 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh INTENT.md after #2376 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh ARCHITECTURE.md after #2376 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh .manifest.json after #2376 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- reconcile origin/master (#2376 v0.185.0) with checkpoint
- *(govern)* record post-merge canonical spec reviews after 8fd6a0de1 reconciliation ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(govern)* record post-v0.185.0 canonical spec reviews for #2043
- *(specs)* refresh .decapod/managed/specs/VALIDATION.md attestation after origin/master 8fd6a0de1 merge ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(specs)* refresh .decapod/managed/specs/SEMANTICS.md attestation after origin/master 8fd6a0de1 merge ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(specs)* refresh .decapod/managed/specs/SECURITY.md attestation after origin/master 8fd6a0de1 merge ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(specs)* refresh .decapod/managed/specs/README.md attestation after origin/master 8fd6a0de1 merge ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(specs)* refresh .decapod/managed/specs/OPERATIONS.md attestation after origin/master 8fd6a0de1 merge ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(specs)* refresh .decapod/managed/specs/VALIDATION.md after v0.185.0 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/INTERFACES.md attestation after origin/master 8fd6a0de1 merge ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(specs)* refresh .decapod/managed/specs/SEMANTICS.md after v0.185.0 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/INTENT.md attestation after origin/master 8fd6a0de1 merge ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(specs)* refresh .decapod/managed/specs/SECURITY.md after v0.185.0 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/ARCHITECTURE.md attestation after origin/master 8fd6a0de1 merge ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(specs)* refresh .decapod/managed/specs/README.md after v0.185.0 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(govern)* record post-merge canonical spec reviews after #2376
- *(specs)* refresh .decapod/managed/.manifest.json attestation after origin/master 8fd6a0de1 merge ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(specs)* refresh .decapod/managed/specs/OPERATIONS.md after v0.185.0 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/INTERFACES.md after v0.185.0 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/INTENT.md after v0.185.0 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/ARCHITECTURE.md after v0.185.0 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/.manifest.json after v0.185.0 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- reconcile origin/master (v0.185.0 #2376) into #2043 with checkpoint
- *(merge)* reconcile origin/master (v0.185.0 release-plz) into #2036 branch
- reconcile origin/master (8fd6a0de1, v0.185.0 release commit) with checkpoint
- *(govern)* record post-merge canonical spec reviews and checkpoint for #2051
- *(specs)* refresh VALIDATION.md after #2379 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh SEMANTICS.md after #2379 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh SECURITY.md after #2379 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh README.md after #2379 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh OPERATIONS.md after #2379 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh INTERFACES.md after #2379 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh INTENT.md after #2379 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh ARCHITECTURE.md after #2379 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* refresh .manifest.json after #2379 merge ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- reconcile origin/master ([#2379](https://github.com/DecapodLabs/decapod/pull/2379)) with checkpoint
- *(specs)* refresh managed manifest for #2051
- *(specs)* refresh VALIDATION.md fingerprint for #2051
- *(specs)* refresh SEMANTICS.md fingerprint for #2051
- *(specs)* refresh SECURITY.md fingerprint for #2051
- *(specs)* refresh README.md fingerprint for #2051
- *(specs)* refresh OPERATIONS.md fingerprint for #2051
- *(specs)* refresh INTENT.md fingerprint for #2051
- *(specs)* document temporal context and lineage contracts in INTERFACES.md ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(specs)* document separated temporal facets and evolution lineage in ARCHITECTURE.md ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(rpc)* verify context.resolve separates historical as_of from current operative truth ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(observe)* verify timeline temporal facets, lineage coordinates, and history markers ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(replay)* verify multi-stream equal-seq lineage, gaps, reclaimed work, and snapshot guard ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(knowledge)* verify temporal facets, revocation, late retellings, and recurrence ([#2051](https://github.com/DecapodLabs/decapod/pull/2051))
- *(govern)* initialize plan, claim, and trajectory for #2051
- *(govern)* record canonical spec reviews, supported claims, and trajectory evidence for #2050
- *(specs)* refresh .decapod/managed/specs/VALIDATION.md projection after #2050 evidence-query updates
- *(specs)* refresh .decapod/managed/specs/SEMANTICS.md projection after #2050 evidence-query updates
- *(specs)* refresh .decapod/managed/specs/SECURITY.md projection after #2050 evidence-query updates
- *(specs)* refresh .decapod/managed/specs/README.md projection after #2050 evidence-query updates
- *(specs)* refresh .decapod/managed/specs/OPERATIONS.md projection after #2050 evidence-query updates
- *(specs)* refresh .decapod/managed/specs/INTERFACES.md projection after #2050 evidence-query updates
- *(specs)* refresh .decapod/managed/specs/INTENT.md projection after #2050 evidence-query updates
- *(specs)* refresh .decapod/managed/specs/ARCHITECTURE.md projection after #2050 evidence-query updates
- *(specs)* refresh .decapod/managed/.manifest.json projection after #2050 evidence-query updates
- *(specs)* document fail-closed evidence-query admission and non-reachability authorization in SECURITY.md ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(specs)* document context.evidence.query and evidence-query plan contracts in INTERFACES.md ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(specs)* document bounded typed evidence-query architecture and replay engine in ARCHITECTURE.md ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- reconcile origin/master (912407486) with checkpoint
- *(interop)* add read-only dispatch probe for context.evidence.query ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(context)* add end-to-end deterministic replay, fail-closed, and reachability tests ([#2050](https://github.com/DecapodLabs/decapod/pull/2050))
- *(govern)* record post-#2379 canonical spec reviews for #2043
- *(specs)* refresh .decapod/managed/specs/VALIDATION.md after #2379 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/SEMANTICS.md after #2379 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/SECURITY.md after #2379 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/README.md after #2379 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/OPERATIONS.md after #2379 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/INTERFACES.md after #2379 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/INTENT.md after #2379 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/ARCHITECTURE.md after #2379 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/.manifest.json after #2379 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- reconcile origin/master ([#2379](https://github.com/DecapodLabs/decapod/pull/2379)) into #2043 with checkpoint
- *(govern)* record post-merge canonical spec reviews for #2036
- *(merge)* reconcile origin/master ([#2379](https://github.com/DecapodLabs/decapod/pull/2379)) into #2036 branch
- *(govern)* record canonical spec reviews and supported #2036 claim
- *(specs)* refresh generated projection in .manifest.json ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(specs)* refresh generated projection in VALIDATION.md ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(specs)* refresh generated projection in SEMANTICS.md ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(specs)* refresh generated projection in SECURITY.md ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(specs)* refresh generated projection in README.md ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(specs)* refresh generated projection in OPERATIONS.md ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(specs)* refresh generated projection in INTERFACES.md ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(specs)* refresh generated projection in INTENT.md ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(specs)* refresh generated projection in ARCHITECTURE.md ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(specs)* document #2036 anti-rationalization and challenge invariants in SECURITY.md
- *(specs)* document #2036 claim convergence interfaces in INTERFACES.md
- *(specs)* document #2036 claim convergence architecture in ARCHITECTURE.md
- *(test)* format observability_projections.rs with rustfmt ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(test)* format obligation_ledger_tests.rs with rustfmt ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(test)* format plan_governance_tests.rs with rustfmt ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(observe)* format validation_plan.rs with rustfmt ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(observe)* verify challenge blockers, non-coverage disclosures, and retest convergence in validation plan ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(ledger)* verify green-but-wrong control, non-coverage disclosures, and unresolved questions ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(trajectory)* verify canonical check non-coverage and environmental assumption disclosures ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(governance)* verify claim accountability, criterion revisions, and challenge-correction-retest loop ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(plan)* verify predeclared criteria, revision invalidation, and terse requests ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(governance-artifacts)* initialize check_disclosures in trajectory fixture ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(validate)* initialize additive convergence fields in fixture literals ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(grant)* initialize GovernedPlan additive convergence fields in fixture ([#2036](https://github.com/DecapodLabs/decapod/pull/2036))
- *(merge)* reconcile origin/master ([#2377](https://github.com/DecapodLabs/decapod/pull/2377)) into #2036 branch
- *(govern)* record post-#2377 canonical spec reviews for #2043
- *(specs)* refresh .decapod/managed/specs/VALIDATION.md after #2377 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/SEMANTICS.md after #2377 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/SECURITY.md after #2377 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/README.md after #2377 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/OPERATIONS.md after #2377 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/INTERFACES.md after #2377 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/INTENT.md after #2377 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/ARCHITECTURE.md after #2377 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/.manifest.json after #2377 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- reconcile origin/master ([#2377](https://github.com/DecapodLabs/decapod/pull/2377)) into #2043 with checkpoint
- *(govern)* initialize approved plan and claim for issue #2036
- *(govern)* refresh canonical spec reviews after #2043 test consolidation
- *(specs)* refresh .decapod/managed/specs/VALIDATION.md after test consolidation ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/SEMANTICS.md after test consolidation ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/SECURITY.md after test consolidation ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/README.md after test consolidation ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/OPERATIONS.md after test consolidation ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/INTERFACES.md after test consolidation ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/INTENT.md after test consolidation ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/ARCHITECTURE.md after test consolidation ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/.manifest.json after test consolidation ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(policy)* add #2043 policy-store revocation, expiry, and transition-id binding test
- *(assurance)* consolidate #2043 consumer_readiness suite for Bazel timeout budget
- *(govern)* initialize plan, falsifiable claims, and trajectory for #2050
- *(govern)* record post-merge canonical spec reviews for #2043
- *(specs)* refresh .decapod/managed/specs/VALIDATION.md after #2375 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/SEMANTICS.md after #2375 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/SECURITY.md after #2375 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/README.md after #2375 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/OPERATIONS.md after #2375 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/INTERFACES.md after #2375 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/INTENT.md after #2375 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/specs/ARCHITECTURE.md after #2375 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .decapod/managed/.manifest.json after #2375 merge ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- reconcile origin/master ([#2375](https://github.com/DecapodLabs/decapod/pull/2375)) into #2043 with checkpoint
- *(specs)* refresh VALIDATION.md codebase attestation for #2043
- *(specs)* refresh SEMANTICS.md codebase attestation for #2043
- *(specs)* refresh README.md codebase attestation for #2043
- *(specs)* refresh INTENT.md codebase attestation for #2043
- *(specs)* refresh OPERATIONS.md codebase attestation for #2043
- *(specs)* document reflexive self-modification boundaries in SECURITY.md ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* document reflexive assurance API and blockers in INTERFACES.md ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* document reflexive assurance architecture in ARCHITECTURE.md ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(specs)* refresh .manifest.json pin for v0.184.1 ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(release)* refresh Dockerfile.decapod pin for v0.184.1 ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(policy)* cover missing pre-change base and verifier downgrade rules ([#2043](https://github.com/DecapodLabs/decapod/pull/2043))
- *(assurance)* add reflexive negative and positive qualification suite for #2043
- *(govern)* record #2043 plan approval, claims, trajectory, and canonical spec reviews
- *(govern)* refresh canonical spec reviews for Decapod v0.184.0 projections ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(managed)* refresh Dockerfile.decapod projection for Decapod v0.184.0 ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(managed)* refresh .manifest.json projection for Decapod v0.184.0 ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(govern)* refresh canonical spec reviews after origin/master cb09046fc merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for VALIDATION.md after cb09046fc merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for SEMANTICS.md after cb09046fc merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for SECURITY.md after cb09046fc merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for README.md after cb09046fc merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for OPERATIONS.md after cb09046fc merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for INTERFACES.md after cb09046fc merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for INTENT.md after cb09046fc merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for ARCHITECTURE.md after cb09046fc merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for .manifest.json after cb09046fc merge ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(merge)* reconcile with origin/master cb09046fc (v0.184.0) ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(govern)* refresh canonical spec reviews and trajectory after docs sync ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(agent)* sync generated config-schema.md via source-built decapod docs build ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(govern)* bind trajectory run to claimed task bugs_01m9gq9837cvddc5 ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(govern)* record canonical spec reviews, supported claims, and trajectory evidence ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for VALIDATION.md ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for SEMANTICS.md ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for SECURITY.md ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for README.md ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for OPERATIONS.md ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for INTERFACES.md ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for INTENT.md ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for ARCHITECTURE.md ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* refresh generated projection for .manifest.json ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* document fail-closed detector qualification and privacy boundaries ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* document detector qualification CLI, Rust, and validation-plan interfaces ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(specs)* document detector qualification and observed coverage architecture ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(assurance)* verify end-to-end detector qualification, coverage, staleness, and CLI workflow ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(validation)* cover publication_privacy control qualification, cache invalidation, and redaction ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(gatekeeper)* cover control cache reuse, misconfigured root, incomplete scope, and interruption ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(tests)* initialize detector_evidence in validation_history archive fixtures ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(tests)* initialize detector_evidence in effective_grant ValidationReport fixture ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(validation_runtime)* verify apply_detector_evidence blocks false-clean and stale records ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(validation_history)* initialize detector_evidence in ValidationReport test fixtures ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(counterexample)* initialize detector_evidence in ValidationReport test fixture ([#2147](https://github.com/DecapodLabs/decapod/pull/2147))
- *(govern)* initialize plan, claims, and trajectory for #2147

## [0.191.0](https://github.com/DecapodLabs/decapod/compare/v0.190.0...v0.191.0) - 2026-12-13

### Added

- *(lib)* wire carrier_proof invocation, init preservation, and JSON carrier summary ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(cli)* add --carrier-proof flag and preserve existing_carrier across init ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(rpc)* add optional carrier_proof parameter to ValidateRunParams ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(runtime)* enforce carrier acceptance, git acceptance, container and Ed25519 proof ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(runtime)* thread carrier proof path and target remote on RepositoryHost ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(workspace)* resolve accepted [proof.carrier] forge identity and bounds ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(validate)* classify Forgejo, Gitea, and GitLab CI env as ci_local ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(reconcile)* discover Forgejo and Gitea workflow directories ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(proof)* add [proof.carrier] config field and schema entry ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(kernel)* export core::proof_carrier module ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(kernel)* add forge-agnostic proof carrier contract and verifiers ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(interop)* add BeginRun, RecordEvidence, and Finalize lifecycle boundary variants ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(rpc)* wire conditional revision CAS across todo.done, store.upsert, and CLI ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(cloud-context)* wire expected_supersedes_id in hosted knowledge add ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(cli)* add --expected-supersedes-id flag to data knowledge add ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(knowledge)* enforce transactional expected_supersedes_id CAS and typed conflicts ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(todo)* enforce atomic SQLite expected_revision CAS on todo mutations ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(rpc)* bind TodoDoneParams expected_revision and classify revision_conflict ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(error)* add typed REVISION_CONFLICT helper and detail parser ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(kernel)* wire --headless mode, govern plan reflect, and exit code 42 escalations ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(cli)* add global --headless flag and govern plan reflect subcommand ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(todo)* unify headless detection through core::headless::is_headless ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(propodus)* unify headless detection through core::headless::is_headless ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(rpc)* add optional headless_escalation envelope to MentorObligationsResult ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(escalation)* support cold resume after resolved human dependency ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(reflection)* expose crate-internal plan ref, context, and custody helpers ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(core)* export headless execution and escalation module ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(headless)* add headless mode, typed escalation envelope, P0 hygiene, and cold resume ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(workspace)* wire workspace.attach and workspace.detach RPC handlers and guards ([#2270](https://github.com/DecapodLabs/decapod/pull/2270))
- *(interop)* add WorkspaceAttach and WorkspaceDetach native_boundary operations ([#2270](https://github.com/DecapodLabs/decapod/pull/2270))
- *(interop)* advertise workspace.attach and workspace.detach in interop.manifest ([#2270](https://github.com/DecapodLabs/decapod/pull/2270))
- *(rpc)* add WorkspaceAttachParams, WorkspaceDetachParams, and static capabilities ([#2270](https://github.com/DecapodLabs/decapod/pull/2270))
- *(context)* implement tiered minimal projection in handle_context_resolve ([#2274](https://github.com/DecapodLabs/decapod/pull/2274))
- *(rpc)* add ContextProjectionTier and minimal projection metadata ([#2274](https://github.com/DecapodLabs/decapod/pull/2274))

### Fixed

- *(headless)* initialize GovernedPlan.defect_dispositions in unit test fixture ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))

### Other

- Bind reviewed specifications for #2353 against master 03bdec1e6efd
- Reconcile accepted master for #2353 against master 03bdec1e6efd
- Bind reviewed specifications for #2360 against master 139e5ab68645
- Reconcile accepted master for #2360 against master 139e5ab68645
- Bind reviewed specifications after test fix for #2358
- Initialize ValidationReport.carrier in validation_history_archive_tests for #2358
- Bind reviewed specifications for #2358 against master 6468cdab772b
- Reconcile accepted master for #2358 against master 6468cdab772b
- Bind reviewed specifications for #2357 against master 60782712e7e0
- Reconcile accepted master for #2357 against master 60782712e7e0
- Bind reviewed specifications for #2352 against master 210a5835da37
- Reconcile accepted master for #2352 against master 210a5835da37
- Bind reviewed specifications for #2351 against master 2932b0a51c8d
- Reconcile accepted master for #2351 against master 2932b0a51c8d
- *(govern)* record final #2271 spec reviews after headless fixture fix
- *(specs)* refresh VALIDATION.md after headless fixture fix ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh SEMANTICS.md after headless fixture fix ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh SECURITY.md after headless fixture fix ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh README.md after headless fixture fix ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh OPERATIONS.md after headless fixture fix ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh INTERFACES.md after headless fixture fix ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh INTENT.md after headless fixture fix ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh ARCHITECTURE.md after headless fixture fix ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh .manifest.json after headless fixture fix ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(govern)* record final #2271 spec reviews after v0.185.0 docs sync
- *(agent)* sync config-schema.md via decapod v0.185.0 docs build ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(govern)* record final #2271 spec reviews for v0.185.0
- *(specs)* refresh VALIDATION.md after v0.185.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh SEMANTICS.md after v0.185.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh SECURITY.md after v0.185.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh README.md after v0.185.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh OPERATIONS.md after v0.185.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh INTERFACES.md after v0.185.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh INTENT.md after v0.185.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh ARCHITECTURE.md after v0.185.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh .manifest.json after v0.185.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(managed)* refresh Dockerfile.decapod pin to Decapod v0.185.0 ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- reconcile origin/master (v0.185.0) into #2271 headless escalation candidate
- *(governance)* record post-merge v0.185.0 canonical spec reviews and checkpoint for #2273
- *(managed)* refresh VALIDATION.md attestation for v0.185.0 ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(managed)* refresh SEMANTICS.md attestation for v0.185.0 ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(managed)* refresh SECURITY.md attestation for v0.185.0 ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(managed)* refresh README.md attestation for v0.185.0 ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(managed)* refresh OPERATIONS.md attestation for v0.185.0 ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(managed)* refresh INTERFACES.md attestation for v0.185.0 ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(managed)* refresh INTENT.md attestation for v0.185.0 ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(managed)* refresh ARCHITECTURE.md attestation for v0.185.0 ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(managed)* refresh .manifest.json for v0.185.0 ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(managed)* pin Dockerfile.decapod to v0.185.0 ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(agent)* sync config-schema.md with v0.185.0 docs build ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(govern)* record post-merge canonical spec reviews and final checkpoint ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(specs)* refresh VALIDATION.md attestation for v0.185.0 ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(specs)* refresh SEMANTICS.md attestation for v0.185.0 ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(specs)* refresh SECURITY.md attestation for v0.185.0 ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(specs)* refresh README.md attestation for v0.185.0 ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(specs)* refresh OPERATIONS.md attestation for v0.185.0 ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(specs)* refresh INTERFACES.md attestation for v0.185.0 ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(specs)* refresh INTENT.md attestation for v0.185.0 ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(specs)* refresh ARCHITECTURE.md attestation for v0.185.0 ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(specs)* refresh .manifest.json for v0.185.0 ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(release)* refresh Dockerfile.decapod for v0.185.0 ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(agent)* sync config-schema.md via v0.185.0 docs build ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- reconcile origin/master (v0.185.0, 8fd6a0de1) into #2273 with checkpoint
- reconcile origin/master (v0.185.0, 8fd6a0de1) with checkpoint
- *(governance)* record post-merge (8fd6a0de1 / v0.185.0) canonical spec reviews for #2270
- *(managed)* pin .decapod/managed/Dockerfile.decapod to v0.185.0
- *(merge)* reconcile #2270 with origin/master 8fd6a0de1 (v0.185.0)
- *(govern)* refresh spec reviews after origin/master 8fd6a0de1 merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(managed)* refresh .manifest.json after origin/master 8fd6a0de1 merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh VALIDATION.md after origin/master 8fd6a0de1 merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh SEMANTICS.md after origin/master 8fd6a0de1 merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh SECURITY.md after origin/master 8fd6a0de1 merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh specs README.md after origin/master 8fd6a0de1 merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh OPERATIONS.md after origin/master 8fd6a0de1 merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh INTERFACES.md after origin/master 8fd6a0de1 merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh INTENT.md after origin/master 8fd6a0de1 merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh ARCHITECTURE.md after origin/master 8fd6a0de1 merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(managed)* refresh Dockerfile.decapod pin to v0.185.0 ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(agent)* sync config-schema.md via v0.185.0 docs build ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(merge)* reconcile with origin/master 8fd6a0de1 ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(governance)* record post-merge (8fd6a0de1, v0.185.0) canonical spec reviews for #2274
- *(managed)* refresh .decapod/managed/Dockerfile.decapod for Decapod v0.185.0 ([#2274](https://github.com/DecapodLabs/decapod/pull/2274))
- *(merge)* reconcile #2274 with origin/master 8fd6a0de1 (v0.185.0)
- *(govern)* refresh spec reviews after origin/master 0889e9e3e merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(managed)* refresh .manifest.json after origin/master 0889e9e3e merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh VALIDATION.md after origin/master 0889e9e3e merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh SEMANTICS.md after origin/master 0889e9e3e merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh SECURITY.md after origin/master 0889e9e3e merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh specs README.md after origin/master 0889e9e3e merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh OPERATIONS.md after origin/master 0889e9e3e merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh INTERFACES.md after origin/master 0889e9e3e merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh INTENT.md after origin/master 0889e9e3e merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh ARCHITECTURE.md after origin/master 0889e9e3e merge ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(governance)* record post-merge (0889e9e3e) canonical spec reviews for #2274
- *(governance)* record post-merge (0889e9e3e) canonical spec reviews for #2270
- *(merge)* reconcile #2274 with origin/master 0889e9e3e (#2345/#2340)
- *(merge)* reconcile #2270 with origin/master 0889e9e3e (#2345/#2340)
- *(merge)* reconcile with origin/master 0889e9e3e ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(governance)* record honest unchanged-with-reason SECURITY.md spec review for #2270
- *(governance)* record honest unchanged-with-reason SECURITY.md spec review for #2274
- *(govern)* record #2272 trajectory, supported claim, spec reviews, and final checkpoint
- *(managed)* refresh .manifest.json after #2272 specs refresh
- *(specs)* refresh VALIDATION.md fingerprint for #2272
- *(specs)* refresh SEMANTICS.md fingerprint for #2272
- *(specs)* refresh SECURITY.md fingerprint for #2272
- *(specs)* refresh specs README.md fingerprint for #2272
- *(specs)* refresh OPERATIONS.md fingerprint for #2272
- *(specs)* refresh INTERFACES.md fingerprint for #2272
- *(specs)* refresh INTENT.md fingerprint for #2272
- *(specs)* refresh ARCHITECTURE.md fingerprint for #2272
- *(managed)* refresh specs manifest for v0.183.0 ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh VALIDATION.md projection for v0.183.0 ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh SEMANTICS.md projection for v0.183.0 ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh specs README.md projection for v0.183.0 ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* refresh INTENT.md projection for v0.183.0 ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(managed)* refresh Dockerfile.decapod pin for v0.183.0 ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* document carrier candidate-cannot-authorize-itself security boundaries ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* document self-hosted forge carrier operations ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* document [proof.carrier] config, CLI, RPC, and evidence interfaces ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(specs)* document forge-agnostic proof carrier architecture ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(interop)* add Forgejo, pinned container, and Ed25519 carrier e2e tests ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(workunit)* initialize carrier field in ProjectProofConfig fixture ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(gate_skip)* initialize carrier field in ProjectProofConfig fixture ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(worktree)* initialize carrier field in ProjectProofConfig fixture ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(consumer_readiness)* initialize carrier field in ProjectProofConfig fixture ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(validation_history)* initialize carrier field in archive test fixtures ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(effective_grant)* initialize carrier field in ValidationReport fixture ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(validation_runtime)* initialize carrier field in ValidationReport fixtures ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(validation_history)* initialize carrier field in ValidationReport fixtures ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(counterexample)* initialize carrier field in ValidationReport fixture ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(reconcile)* cover Forgejo and Gitea workflow discovery ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(govern)* record approved plan, claim, and initial trajectory ([#2272](https://github.com/DecapodLabs/decapod/pull/2272))
- *(governance)* record #2273 spec reviews, evidence, and claim support
- *(managed)* refresh VALIDATION.md for v0.183.0 ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(managed)* refresh SEMANTICS.md for v0.183.0 ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(managed)* refresh README.md for v0.183.0 ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(managed)* refresh OPERATIONS.md for v0.183.0 ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(managed)* refresh Dockerfile.decapod for v0.183.0 ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(managed)* refresh .manifest.json for v0.183.0 ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(specs)* document #2273 lifecycle boundary security and non-bypass invariants
- *(specs)* document #2273 single-shot lifecycle boundary interfaces
- *(specs)* document #2273 single-shot lifecycle boundary architecture
- *(specs)* document #2273 single-shot lifecycle boundary intent
- *(activation)* verify single-shot lifecycle boundary custody and negative controls ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(interop)* cover lifecycle boundary safety, evidence, and proof truth invariants ([#2273](https://github.com/DecapodLabs/decapod/pull/2273))
- *(governance)* initialize plan, claim, and trajectory for #2273
- *(governance)* record post-v0.183.0 canonical spec reviews for #2270
- *(governance)* record post-v0.183.0 canonical spec reviews for #2274
- *(managed)* refresh .decapod/managed/specs/VALIDATION.md for Decapod v0.183.0 ([#2270](https://github.com/DecapodLabs/decapod/pull/2270))
- *(managed)* refresh .decapod/managed/Dockerfile.decapod for Decapod v0.183.0 ([#2274](https://github.com/DecapodLabs/decapod/pull/2274))
- *(managed)* refresh .decapod/managed/specs/SEMANTICS.md for Decapod v0.183.0 ([#2270](https://github.com/DecapodLabs/decapod/pull/2270))
- *(managed)* refresh .decapod/managed/.manifest.json for Decapod v0.183.0 ([#2274](https://github.com/DecapodLabs/decapod/pull/2274))
- *(managed)* refresh .decapod/managed/specs/SECURITY.md for Decapod v0.183.0 ([#2270](https://github.com/DecapodLabs/decapod/pull/2270))
- *(managed)* refresh .decapod/managed/specs/README.md for Decapod v0.183.0 ([#2270](https://github.com/DecapodLabs/decapod/pull/2270))
- *(govern)* record #2126 trajectory, spec reviews, and final checkpoint
- *(managed)* refresh .decapod/managed/specs/OPERATIONS.md for Decapod v0.183.0 ([#2270](https://github.com/DecapodLabs/decapod/pull/2270))
- *(managed)* refresh .decapod/managed/specs/INTERFACES.md for Decapod v0.183.0 ([#2270](https://github.com/DecapodLabs/decapod/pull/2270))
- *(managed)* refresh .decapod/managed/specs/INTENT.md for Decapod v0.183.0 ([#2270](https://github.com/DecapodLabs/decapod/pull/2270))
- *(managed)* refresh .decapod/managed/specs/ARCHITECTURE.md for Decapod v0.183.0 ([#2270](https://github.com/DecapodLabs/decapod/pull/2270))
- *(managed)* refresh .decapod/managed/Dockerfile.decapod for Decapod v0.183.0 ([#2270](https://github.com/DecapodLabs/decapod/pull/2270))
- *(managed)* refresh .decapod/managed/.manifest.json for Decapod v0.183.0 ([#2270](https://github.com/DecapodLabs/decapod/pull/2270))
- *(specs)* refresh VALIDATION.md attestation for #2126
- *(specs)* refresh SEMANTICS.md attestation for #2126
- *(govern)* record final #2271 spec reviews for v0.183.0
- *(specs)* refresh SECURITY.md attestation for #2126
- *(specs)* refresh README.md attestation for #2126
- *(specs)* refresh OPERATIONS.md attestation for #2126
- *(specs)* refresh INTERFACES.md attestation for #2126
- *(specs)* refresh INTENT.md attestation for #2126
- *(specs)* refresh .manifest.json with released Decapod v0.183.0 ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh ARCHITECTURE.md attestation for #2126
- *(managed)* refresh Dockerfile.decapod pin to Decapod v0.183.0 ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(release)* refresh Dockerfile.decapod for v0.183.0 ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(specs)* update .manifest.json for v0.183.0 ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(specs)* update OPERATIONS.md for #2126
- *(specs)* update INTERFACES.md for #2126
- *(specs)* update INTENT.md for #2126
- *(specs)* update ARCHITECTURE.md for #2126
- *(cas)* verify concurrent conditional todo/knowledge CAS and CLI/RPC parity ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(cloud)* verify fail-closed CLOUD_CONDITIONAL_REVISION_UNSUPPORTED boundary ([#2126](https://github.com/DecapodLabs/decapod/pull/2126))
- *(merge)* reconcile #2270 with origin/master 5df85b0bb (v0.183.0)
- *(govern)* initialize #2126 governance journal and plan
- *(govern)* record final #2271 spec reviews after v0.183.0 merge
- *(specs)* refresh VALIDATION.md after v0.183.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh SEMANTICS.md after v0.183.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh SECURITY.md after v0.183.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh README.md after v0.183.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh OPERATIONS.md after v0.183.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh INTERFACES.md after v0.183.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh INTENT.md after v0.183.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh ARCHITECTURE.md after v0.183.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- *(specs)* refresh .manifest.json after v0.183.0 merge ([#2271](https://github.com/DecapodLabs/decapod/pull/2271))
- Merge origin/master v0.183.0 into #2271 headless escalation candidate
- *(govern)* refresh #2274 spec reviews after origin/master 5df85b0bb merge
- *(merge)* reconcile #2274 with origin/master 5df85b0bb (v0.183.0)
- *(govern)* record #2271 trajectory, spec reviews, and final checkpoint
- *(specs)* refresh VALIDATION.md for #2271
- *(specs)* refresh SEMANTICS.md for #2271
- *(specs)* refresh SECURITY.md for #2271
- *(specs)* refresh README.md for #2271
- *(specs)* refresh OPERATIONS.md for #2271
- *(specs)* refresh INTERFACES.md for #2271
- *(specs)* refresh INTENT.md for #2271
- *(specs)* refresh ARCHITECTURE.md for #2271
- *(specs)* refresh .manifest.json for #2271
- *(specs)* document #2271 headless operations and cold resume workflow
- *(specs)* document #2271 headless CLI, RPC, and escalation JSON interfaces
- *(specs)* document #2271 headless escalation architecture and cold resume
- *(specs)* document #2271 headless mode and typed escalation intent
- *(headless)* verify #2271 headless escalations, exit code 42, P0 hygiene, and cold resume
- *(govern)* initialize #2271 governance journal and plan
- *(govern)* refresh 2274 spec reviews after origin/master 45bc748eb merge
- *(merge)* reconcile 2274 with origin/master 45bc748eb
- *(govern)* refresh 2270 spec reviews after origin/master 45bc748eb merge
- *(merge)* reconcile 2270 with origin/master 45bc748eb
- *(govern)* refresh #2274 spec reviews after v0.182.9 Dockerfile projection
- *(govern)* record #2270 trajectory, spec reviews, and final checkpoint
- *(specs)* update VALIDATION.md for #2270 external workspace RPC
- *(specs)* update SEMANTICS.md for #2270 external workspace RPC
- *(specs)* update SECURITY.md for #2270 external workspace RPC
- *(specs)* update README.md for #2270 external workspace RPC
- *(specs)* update OPERATIONS.md for #2270 external workspace RPC
- *(specs)* update INTERFACES.md for #2270 external workspace RPC
- *(specs)* update INTENT.md for #2270 external workspace RPC
- *(specs)* update ARCHITECTURE.md for #2270 external workspace RPC
- *(specs)* update Dockerfile.decapod for #2270 external workspace RPC
- *(specs)* update .manifest.json for #2270 external workspace RPC
- *(workspace)* qualify workspace.attach/detach RPC, interop.manifest, and native_boundary ([#2270](https://github.com/DecapodLabs/decapod/pull/2270))
- *(govern)* initialize #2270 governance journal and plan
- *(managed)* refresh Dockerfile.decapod to Decapod v0.182.9 ([#2274](https://github.com/DecapodLabs/decapod/pull/2274))
- *(govern)* record #2274 trajectory, spec reviews, and final checkpoint
- *(specs)* update VALIDATION.md for #2274 tiered context.resolve
- *(specs)* update SEMANTICS.md for #2274 tiered context.resolve
- *(specs)* update SECURITY.md for #2274 tiered context.resolve
- *(specs)* update README.md for #2274 tiered context.resolve
- *(specs)* update OPERATIONS.md for #2274 tiered context.resolve
- *(specs)* update INTERFACES.md for #2274 tiered context.resolve
- *(specs)* update INTENT.md for #2274 tiered context.resolve
- *(specs)* update ARCHITECTURE.md for #2274 tiered context.resolve
- *(specs)* update .manifest.json for #2274 tiered context.resolve
- *(context)* qualify minimal, standard, full, and host-duty context.resolve tiers ([#2274](https://github.com/DecapodLabs/decapod/pull/2274))
- *(govern)* initialize #2274 governance journal and plan

## [0.190.0](https://github.com/DecapodLabs/decapod/compare/v0.189.0...v0.190.0) - 2026-12-13

### Added

- *(cli)* pass qualification and version negotiation flags into observe projections ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(cli)* add optional qualification and historical subject flags to observe validation-plan ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(observe)* export qualification types and capability matrix from observability_projections ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(observe)* wire version, backend-profile, and subject-sha qualification params on HTTP surface ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(observe)* add schema-native semantics, coverage, and Cloud guard to supervisory projection ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(observe)* add schema-native semantics, coverage, and version checks to telemetry projection ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(observe)* add schema-native semantics, coverage, and Cloud guard to context-provenance projection ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(observe)* add schema-native semantics, coverage, and Cloud guard to workspace projection ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(observe)* expose publication disposition, semantics, and coverage in pr-manifest projection ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(observe)* add schema-native semantics, coverage, and Cloud guard to timeline projection ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(observe)* qualify validation-plan historical and current applicability with 6-way dispositions ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(observe)* add schema-native semantics, relationship paths, and strict HEAD binding in specs projection ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(observe)* enforce explicit backend profile with zero Cloud-to-Local SQLite fallback ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(observe)* add exact receipt binding, applicability qualification, and capability matrix ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(rpc)* wire early read-only health.inspect/health.list RPC dispatch and health_inspection schema ([#2194](https://github.com/DecapodLabs/decapod/pull/2194))
- *(rpc)* add typed health.inspect/health.list params, capabilities, and failure classification ([#2194](https://github.com/DecapodLabs/decapod/pull/2194))
- *(interop)* register read-only health.inspect and health.list RPC operations ([#2194](https://github.com/DecapodLabs/decapod/pull/2194))
- *(health)* extend bounded read-only claim health inspection, filters, scope checks, and schemas ([#2194](https://github.com/DecapodLabs/decapod/pull/2194))
- *(health)* stream proof-history evaluation, remove N+1, and expose bounded coverage/subject bindings ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(migration)* add transactional idempotent proof_events(claim_id) index migration ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(db)* add streaming Statement::try_for_each_row visitor without row collection ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(storage)* declare canonical proof_events(claim_id) index ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))

### Other

- Bind reviewed specifications after clippy fix for #2362
- Re-bind reviewed specifications for #2362
- Fix clippy::too_many_arguments on inspect_claim for #2362
- Bind reviewed specifications for #2362 against master e88cb2057591
- Reconcile accepted master for #2362 against master e88cb2057591
- Bind reviewed specifications for #2359 against master d9035d4c2a42
- Reconcile accepted master for #2359 against master d9035d4c2a42
- Bind reviewed specifications for #2364 against master 5d0dda4ba009
- Reconcile accepted master for #2364 against master 5d0dda4ba009
- Bind reviewed specifications for #2350 against master b51a5ac9cf22-v2
- Reconcile accepted master for #2350 against master b51a5ac9cf22-v2
- Bind reviewed specifications for #2350 against master b51a5ac9cf22
- Reconcile accepted master for #2350 against master b51a5ac9cf22
- Resolve tests/observability_projections.rs conflict for #2350
- Bind reviewed specifications for #2362 against master adb929b55562
- Reconcile accepted master for #2362 against master adb929b55562
- Reconcile accepted master for #2350 against master adb929b55562
- Bind reviewed specifications for #2364 against master adb929b55562
- Reconcile accepted master for #2364 against master adb929b55562
- Bind reviewed specifications for #2350 against master adb929b55562
- Reconcile accepted master for #2350 against master adb929b55562
- Record final v0.185.0 current-content-bound Living Spec reviews ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh .manifest.json for released Decapod v0.185.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh VALIDATION.md projection for released Decapod v0.185.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh SEMANTICS.md projection for released Decapod v0.185.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh SECURITY.md projection for released Decapod v0.185.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh specs README.md projection for released Decapod v0.185.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh OPERATIONS.md projection for released Decapod v0.185.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh INTERFACES.md projection for released Decapod v0.185.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh INTENT.md projection for released Decapod v0.185.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh ARCHITECTURE.md projection for released Decapod v0.185.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh .decapod/managed/Dockerfile.decapod pin to v0.185.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Sync docs/agent/config-schema.md via decapod docs build for v0.185.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- reconcile origin/master (v0.185.0, 8fd6a0de1) into PR #2350 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127)) with checkpoint
- *(govern)* record post-merge canonical spec reviews and final checkpoint after v0.185.0 reconciliation ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(specs)* refresh VALIDATION.md attestation after v0.185.0 merge ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(specs)* refresh SEMANTICS.md attestation after v0.185.0 merge ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(specs)* refresh SECURITY.md attestation after v0.185.0 merge ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(specs)* refresh README.md attestation after v0.185.0 merge ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(specs)* refresh OPERATIONS.md attestation after v0.185.0 merge ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(specs)* refresh INTERFACES.md attestation after v0.185.0 merge ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(specs)* refresh INTENT.md attestation after v0.185.0 merge ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(specs)* refresh ARCHITECTURE.md attestation after v0.185.0 merge ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(specs)* refresh .manifest.json attestation after v0.185.0 merge ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(release)* refresh .decapod/managed/Dockerfile.decapod pin to Decapod v0.185.0
- *(agent)* sync config-schema.md via v0.185.0 docs build for docs_sync
- reconcile origin/master (v0.185.0, 8fd6a0de1) into #2195 with checkpoint
- *(govern)* record post-merge #2194 canonical spec reviews and final checkpoint
- *(specs)* refresh VALIDATION.md attestation for #2194 after v0.185.0 merge
- *(specs)* refresh SEMANTICS.md attestation for #2194 after v0.185.0 merge
- *(specs)* refresh SECURITY.md attestation for #2194 after v0.185.0 merge
- *(specs)* refresh README.md attestation for #2194 after v0.185.0 merge
- *(specs)* refresh OPERATIONS.md attestation for #2194 after v0.185.0 merge
- *(specs)* refresh INTERFACES.md attestation for #2194 after v0.185.0 merge
- *(specs)* refresh INTENT.md attestation for #2194 after v0.185.0 merge
- *(specs)* refresh ARCHITECTURE.md attestation for #2194 after v0.185.0 merge
- *(specs)* refresh .manifest.json for #2194 after v0.185.0 merge
- *(managed)* refresh Dockerfile.decapod pin to v0.185.0 after merge
- reconcile origin/master (v0.185.0) with checkpoint
- *(govern)* refresh spec reviews and final checkpoint after docs sync ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(agent)* sync generated docs/agent/config-schema.md via decapod docs build ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(govern)* record v0.185.0 post-merge spec reviews and final checkpoint ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(specs)* refresh managed attestation for VALIDATION.md on v0.185.0 ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(specs)* refresh managed attestation for SEMANTICS.md on v0.185.0 ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(specs)* refresh managed attestation for SECURITY.md on v0.185.0 ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(specs)* refresh managed attestation for README.md on v0.185.0 ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(specs)* refresh managed attestation for OPERATIONS.md on v0.185.0 ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(specs)* refresh managed attestation for INTERFACES.md on v0.185.0 ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(specs)* refresh managed attestation for INTENT.md on v0.185.0 ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(specs)* refresh managed attestation for ARCHITECTURE.md on v0.185.0 ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(specs)* refresh managed manifest for v0.185.0 merge ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(managed)* refresh Dockerfile.decapod pin to v0.185.0 ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(merge)* merge origin/master (v0.185.0) into #2239 observation qualification branch
- *(govern)* record #2239 trajectory, spec reviews, supported claims, and final checkpoint
- *(specs)* refresh managed attestation for VALIDATION.md ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(specs)* refresh managed attestation for SEMANTICS.md ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(specs)* refresh managed attestation for SECURITY.md ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(specs)* refresh managed attestation for README.md ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(specs)* refresh managed attestation for OPERATIONS.md ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(specs)* refresh managed attestation for INTENT.md ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(specs)* refresh managed attestation for .manifest.json ([#2239](https://github.com/DecapodLabs/decapod/pull/2239))
- *(specs)* document #2239 observation qualification contract and matrix in INTERFACES.md
- *(specs)* document #2239 read-only evidence projection qualification in ARCHITECTURE.md
- *(conformance)* publish #2239 read-only evidence matrix, consumer example, and v0.183.0 measurements
- *(observe)* add #2239 historical, adversarial mismatch, scoped-id, and Local/Cloud conformance suite
- *(govern)* initialize #2239 governance journal and plan
- *(govern)* record #2194 spec reviews, supported claims, trajectory, and final checkpoint
- *(specs)* refresh VALIDATION.md after specs.refresh for #2194
- *(specs)* refresh SEMANTICS.md after specs.refresh for #2194
- *(specs)* refresh SECURITY.md after specs.refresh for #2194
- *(specs)* refresh README.md after specs.refresh for #2194
- *(specs)* refresh OPERATIONS.md after specs.refresh for #2194
- *(specs)* refresh INTERFACES.md after specs.refresh for #2194
- *(specs)* refresh INTENT.md after specs.refresh for #2194
- *(specs)* refresh ARCHITECTURE.md after specs.refresh for #2194
- *(specs)* refresh .manifest.json after specs.refresh for #2194
- *(specs)* update SECURITY.md for #2194
- *(specs)* update OPERATIONS.md for #2194
- *(specs)* update INTERFACES.md for #2194
- *(specs)* update ARCHITECTURE.md for #2194
- *(specs)* update INTENT.md for #2194
- *(health)* add real-binary E2E coverage for health RPC, states, filters, scope, cache, and Cloud parity ([#2194](https://github.com/DecapodLabs/decapod/pull/2194))
- *(health)* verify bounded state-filter scan cursor pagination under one clock ([#2194](https://github.com/DecapodLabs/decapod/pull/2194))
- *(govern)* initialize #2194 governance journal, plan, and claims
- *(govern)* record #2195 plan, trajectory, 4 canonical spec reviews, and final checkpoint
- *(specs)* refresh VALIDATION.md for #2195
- *(specs)* refresh SEMANTICS.md for #2195
- *(specs)* refresh SECURITY.md for #2195
- *(specs)* refresh README.md for #2195
- *(specs)* refresh .manifest.json for #2195
- *(govern)* record #2195 trajectory, spec reviews, and final checkpoint
- *(specs)* document proof_events index upgrade and bounded inspection operations in OPERATIONS.md ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(specs)* document bounded inspection coverage and list_health_bounded API in INTERFACES.md ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(specs)* document proof_events index, streaming reducer, and measurements in ARCHITECTURE.md ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(specs)* document indexed and bounded proof-history evaluation in INTENT.md ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(health)* verify bounded inspection coverage, subject binding, limit fail-closed, and concurrent snapshot consistency ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(health)* cover tied proof verdict precedence and discarded older expiry ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(health)* add query-plan, migration, 5000-case randomized equivalence, and bulk streaming unit tests ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(storage)* declare idx_proof_events_claim_id and inspection read ops in logical_contract_v1.json ([#2195](https://github.com/DecapodLabs/decapod/pull/2195))
- *(govern)* initialize #2195 governance journal, plan, and claim
- Record final v0.183.0 current-content-bound Living Spec reviews ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh .manifest.json for released Decapod v0.183.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh VALIDATION.md projection for released Decapod v0.183.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh SEMANTICS.md projection for released Decapod v0.183.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh SECURITY.md projection for released Decapod v0.183.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh specs README.md projection for released Decapod v0.183.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh OPERATIONS.md projection for released Decapod v0.183.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh INTERFACES.md projection for released Decapod v0.183.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh ARCHITECTURE.md projection for released Decapod v0.183.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh INTENT.md projection for released Decapod v0.183.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh Dockerfile.decapod pin for released Decapod v0.183.0 ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Merge origin/master (5df85b0bb, release v0.183.0)
- Record #2127 trajectory, supported claims, and current-content-bound Living Spec reviews
- Refresh managed specs .manifest.json for bounded evidence reference resolution ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh Living Spec VALIDATION.md generated projection ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh Living Spec SEMANTICS.md generated projection ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh Living Spec SECURITY.md generated projection ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Refresh Living Spec README.md generated projection ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Update Living Spec OPERATIONS.md for bounded evidence reference inspection ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Update Living Spec INTERFACES.md for observe.evidence_ref CLI/RPC/HTTP contract ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Update Living Spec ARCHITECTURE.md for bounded evidence reference resolution ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Update Living Spec INTENT.md for bounded evidence reference resolution ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Merge origin/master (45bc748eb) and reconcile governance journal
- Add bounded evidence reference resolution, fail-closed, and historical audit tests ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Reconcile observe.evidence_ref in logical_contract_v1.json and inventory_digest ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Wire observe.evidence_ref CLI and read-only RPC allowlists in decapod lib ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Add decapod observe evidence-ref CLI subcommand ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Register observe.evidence_ref read-only metadata in interop RPC_OPS ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Register observe.evidence_ref capability metadata in static RPC capabilities ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Register observe.evidence_ref in read-only observability RPC and HTTP dispatcher ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Export bounded evidence reference projection types and renderer ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Add strictly read-only bounded logical evidence reference resolver ([#2127](https://github.com/DecapodLabs/decapod/pull/2127))
- Record #2127 bounded evidence reference governance plan and claims

## [0.189.0](https://github.com/DecapodLabs/decapod/compare/v0.188.0...v0.189.0) - 2026-12-13

### Added

- *(todo)* attach effective Local usable_horizon to claim and renew results ([#2083](https://github.com/DecapodLabs/decapod/pull/2083))
- *(diagnostic)* expose authenticated Local usable_horizon in workspace diagnose ([#2083](https://github.com/DecapodLabs/decapod/pull/2083))
- *(verify)* surface structured readiness failure_gate fallback in safe diagnostics ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(readiness)* track ReadinessGate across workbranch readiness entrypoints ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(readiness)* emit structured ReadinessGate failure_gate on READINESS_BLOCKED ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(workspace-storage)* add cooperative deadline-bounded byte and ignored-asset scans ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(workspace)* add timeout-bounded worktree_is_dirty_with_timeout helper ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(cli)* add govern proof reconcile subcommand ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(events)* index proof.executed verification events by claim subject ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))

### Fixed

- *(verify)* treat VALIDATION_SESSION_TTL_LOW as non-blocking stderr advisory ([#2083](https://github.com/DecapodLabs/decapod/pull/2083))
- *(validate)* enforce Local session authority before validation proof archival ([#2083](https://github.com/DecapodLabs/decapod/pull/2083))
- *(verify)* omit unconditional historical commit hint in remediation ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(validate)* require intact custody in historical proof fallback guidance ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(validation_history)* require custody replay in latest_candidate_for_task ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(validate)* emit structured JSON with self_heal and active_gate on timeout ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(validate)* cache health regex and track worker refresh actions without per-gate fsync ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(workspace-gc)* enforce shared wall-clock budget across single-candidate planning and batched ref checks ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(todo)* preserve durable NOT_COMMITTED broker receipt on yielded scoped todo done ([#2118](https://github.com/DecapodLabs/decapod/pull/2118))
- *(proof)* surface evidence-persistence failures and reconcile executed checks durably ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(observe)* mark unreconciled proof observations unknown in supervisory projection ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(health)* enforce transactional proof persistence, unreconciled guard, claim sync, and cache isolation ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(rpc)* classify unrecorded proof and cloud outcome_unknown as readback-required ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))

### Other

- Bind reviewed specifications for #2361 against master 834f3d4cb923
- Reconcile accepted master for #2361 against master 834f3d4cb923
- Bind reviewed specifications for #2363 against master 0c2a8d159a0e
- Reconcile accepted master for #2363 against master 0c2a8d159a0e
- Bind reviewed specifications for #2367 against master 1c0fe9de7e83
- Reconcile accepted master for #2367 against master 1c0fe9de7e83
- Bind reviewed specifications for #2368 against master 0ad0fe58eaf7-v2
- Reconcile accepted master for #2368 against master 0ad0fe58eaf7-v2
- Bind reviewed specifications for #2368 against master 0ad0fe58eaf7
- Reconcile accepted master for #2368 against master 0ad0fe58eaf7
- Bind reviewed specifications for #2371 against master bb60436aa24e
- Reconcile accepted master for #2371 against master bb60436aa24e
- Bind reviewed specifications for #2372 against master 8cd5e3e89c11
- Reconcile accepted master for #2372 against master 8cd5e3e89c11
- Bind reviewed specifications for #2373 against master 919d70871f88
- Reconcile accepted master for #2373 against master 919d70871f88
- Bind reviewed specifications for #2361 against master adb929b55562
- Reconcile accepted master for #2361 against master adb929b55562
- Bind reviewed specifications for #2363 against master adb929b55562
- Reconcile accepted master for #2363 against master adb929b55562
- Bind reviewed specifications for #2367 against master adb929b55562
- Reconcile accepted master for #2367 against master adb929b55562
- Bind reviewed specifications for #2368 against master adb929b55562
- Reconcile accepted master for #2368 against master adb929b55562
- Bind reviewed specifications for #2371 against master adb929b55562
- Reconcile accepted master for #2371 against master adb929b55562
- Bind reviewed specifications for #2372 against master adb929b55562
- Reconcile accepted master for #2372 against master adb929b55562
- Bind reviewed specifications for #2373 against master adb929b55562
- Reconcile accepted master for #2373 against master adb929b55562
- *(govern)* record v0.185.0 post-merge spec reviews and final checkpoint for #2118
- *(specs)* refresh VALIDATION.md attestation for v0.185.0 ([#2118](https://github.com/DecapodLabs/decapod/pull/2118))
- *(specs)* refresh SEMANTICS.md attestation for v0.185.0 ([#2118](https://github.com/DecapodLabs/decapod/pull/2118))
- *(specs)* refresh SECURITY.md attestation for v0.185.0 ([#2118](https://github.com/DecapodLabs/decapod/pull/2118))
- *(specs)* refresh README.md attestation for v0.185.0 ([#2118](https://github.com/DecapodLabs/decapod/pull/2118))
- *(specs)* refresh OPERATIONS.md attestation for v0.185.0 ([#2118](https://github.com/DecapodLabs/decapod/pull/2118))
- *(specs)* refresh INTERFACES.md attestation for v0.185.0 ([#2118](https://github.com/DecapodLabs/decapod/pull/2118))
- *(specs)* refresh INTENT.md attestation for v0.185.0 ([#2118](https://github.com/DecapodLabs/decapod/pull/2118))
- *(specs)* refresh ARCHITECTURE.md attestation for v0.185.0 ([#2118](https://github.com/DecapodLabs/decapod/pull/2118))
- *(specs)* refresh .manifest.json projection for v0.185.0 ([#2118](https://github.com/DecapodLabs/decapod/pull/2118))
- *(decapod)* refresh managed Dockerfile pin to v0.185.0 for #2118
- reconcile origin/master (v0.185.0, 8fd6a0de1) into PR #2361 ([#2118](https://github.com/DecapodLabs/decapod/pull/2118))
- *(govern)* update trajectory scope, canonical spec reviews, and checkpoint after docs sync ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(agent)* sync generated config-schema.md via decapod docs build ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(govern)* record post-merge canonical spec reviews and checkpoint for #2196
- *(specs)* refresh VALIDATION.md after origin/master v0.185.0 merge ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(specs)* refresh SEMANTICS.md after origin/master v0.185.0 merge ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(specs)* refresh SECURITY.md after origin/master v0.185.0 merge ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(specs)* refresh README.md after origin/master v0.185.0 merge ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(specs)* refresh OPERATIONS.md after origin/master v0.185.0 merge ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(specs)* refresh INTERFACES.md after origin/master v0.185.0 merge ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(specs)* refresh INTENT.md after origin/master v0.185.0 merge ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(specs)* refresh ARCHITECTURE.md after origin/master v0.185.0 merge ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(specs)* refresh .manifest.json after origin/master v0.185.0 merge ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(managed)* refresh Dockerfile.decapod pin to v0.185.0 ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- reconcile origin/master (v0.185.0) into #2196 with checkpoint
- *(govern)* refresh canonical spec reviews after v0.185.0 projections ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh .manifest.json pin for v0.185.0 ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh VALIDATION.md attestation for v0.185.0 ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh SEMANTICS.md attestation for v0.185.0 ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh SECURITY.md attestation for v0.185.0 ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh README.md attestation for v0.185.0 ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh OPERATIONS.md attestation for v0.185.0 ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh INTERFACES.md attestation for v0.185.0 ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh INTENT.md attestation for v0.185.0 ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh ARCHITECTURE.md attestation for v0.185.0 ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(managed)* pin Dockerfile.decapod to v0.185.0 ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- reconcile origin/master (8fd6a0de1, v0.185.0) into #2116 with checkpoint
- *(govern)* record canonical spec reviews for v0.185.0 ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(specs)* refresh VALIDATION.md attestation for v0.185.0 ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(specs)* refresh SEMANTICS.md attestation for v0.185.0 ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(specs)* refresh SECURITY.md attestation for v0.185.0 ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(specs)* refresh README.md attestation for v0.185.0 ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(specs)* refresh OPERATIONS.md attestation for v0.185.0 ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(specs)* refresh INTERFACES.md attestation for v0.185.0 ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(specs)* refresh INTENT.md attestation for v0.185.0 ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(specs)* refresh ARCHITECTURE.md attestation for v0.185.0 ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(specs)* refresh .manifest.json pin for v0.185.0 ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(release)* refresh Dockerfile.decapod pin for v0.185.0 ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(govern)* refresh canonical spec reviews after v0.185.0 Dockerfile projection ([#2083](https://github.com/DecapodLabs/decapod/pull/2083))
- *(release)* refresh Dockerfile.decapod projection for v0.185.0 ([#2083](https://github.com/DecapodLabs/decapod/pull/2083))
- reconcile origin/master (v0.185.0 8fd6a0de1) into #2281 with checkpoint
- *(govern)* record post-merge canonical spec reviews for #2083 (v0.185.0)
- reconcile origin/master (v0.185.0 8fd6a0de1) into #2083 with checkpoint
- *(govern)* refresh canonical spec reviews after v0.185.0 Dockerfile pin ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(managed)* pin Dockerfile.decapod to v0.185.0 ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(govern)* refresh canonical spec reviews after v0.185.0 reconciliation ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* refresh .manifest.json pin for v0.185.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* refresh VALIDATION.md attestation for v0.185.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* refresh SEMANTICS.md attestation for v0.185.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* refresh SECURITY.md attestation for v0.185.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* refresh README.md attestation for v0.185.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* refresh OPERATIONS.md attestation for v0.185.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* refresh INTERFACES.md attestation for v0.185.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* refresh INTENT.md attestation for v0.185.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* refresh ARCHITECTURE.md attestation for v0.185.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(managed)* pin Dockerfile.decapod to v0.185.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(govern)* record canonical spec reviews after v0.185.0 reconciliation ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* refresh .manifest.json pin for v0.185.0 ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* refresh VALIDATION.md attestation for v0.185.0 ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* refresh SEMANTICS.md attestation for v0.185.0 ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* refresh SECURITY.md attestation for v0.185.0 ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* refresh README.md attestation for v0.185.0 ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* refresh OPERATIONS.md attestation for v0.185.0 ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* refresh INTERFACES.md attestation for v0.185.0 ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* refresh INTENT.md attestation for v0.185.0 ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* refresh ARCHITECTURE.md attestation for v0.185.0 ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- reconcile origin/master (v0.185.0 8fd6a0de1) into #2142 with checkpoint
- reconcile origin/master (v0.185.0 8fd6a0de1 #2376) into #2128 with checkpoint
- *(govern)* refresh canonical spec reviews after v0.184.1 projections ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(govern)* refresh canonical spec reviews after v0.184.1 projections ([#2083](https://github.com/DecapodLabs/decapod/pull/2083))
- *(specs)* refresh .manifest.json pin for v0.184.1 ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(govern)* refresh canonical spec reviews after v0.184.1 projections ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(managed)* pin Dockerfile.decapod to v0.184.1 ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(release)* refresh Dockerfile.decapod projection for v0.184.1 ([#2083](https://github.com/DecapodLabs/decapod/pull/2083))
- *(release)* refresh .manifest.json projection for v0.184.1 ([#2083](https://github.com/DecapodLabs/decapod/pull/2083))
- *(specs)* refresh .manifest.json pin for v0.184.1 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(managed)* pin Dockerfile.decapod to v0.184.1 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(govern)* record post-merge canonical spec reviews for #2083
- *(govern)* record post-v0.184.1 canonical spec reviews for #2128
- reconcile origin/master (v0.184.1 #2370) into #2083 with checkpoint
- reconcile origin/master (v0.184.1 0d3b5f14a #2370) into #2128 with checkpoint
- *(govern)* record post-v0.184.1 canonical spec reviews for #2142
- reconcile origin/master (v0.184.1 #2370) into #2142 with checkpoint
- *(govern)* record #2083 trajectory, claims, canonical spec reviews, and final checkpoint
- *(specs)* refresh VALIDATION.md attestation for #2083
- *(specs)* refresh SEMANTICS.md attestation for #2083
- *(specs)* refresh README.md attestation for #2083
- *(specs)* refresh INTENT.md attestation for #2083
- *(specs)* refresh ARCHITECTURE.md attestation for #2083
- *(specs)* refresh .manifest.json attestation for #2083
- *(specs)* document authenticated horizon observation and session-gated archival ([#2083](https://github.com/DecapodLabs/decapod/pull/2083))
- *(specs)* document long-validation session renewal and recovery operations ([#2083](https://github.com/DecapodLabs/decapod/pull/2083))
- *(specs)* document effective Local checkout custody horizon interfaces ([#2083](https://github.com/DecapodLabs/decapod/pull/2083))
- *(verify)* confirm VALIDATION_SESSION_TTL_LOW stderr advisory is non-blocking ([#2083](https://github.com/DecapodLabs/decapod/pull/2083))
- *(validate)* verify session expiry, revocation, and renewal govern proof archival ([#2083](https://github.com/DecapodLabs/decapod/pull/2083))
- *(session)* cover short session, 7500s heartbeat horizon, and controlled renew ([#2083](https://github.com/DecapodLabs/decapod/pull/2083))
- *(agent)* document Local session horizon, renewal, and archival recovery ([#2083](https://github.com/DecapodLabs/decapod/pull/2083))
- *(govern)* initialize #2083 governance journal, plan, and claims
- *(govern)* record post-merge canonical spec reviews for #2142
- reconcile origin/master ([#2365](https://github.com/DecapodLabs/decapod/pull/2365)) into #2142 with checkpoint
- *(govern)* record post-merge canonical spec reviews for #2128
- reconcile origin/master (aa0f2f0f1 #2365) into #2128 with checkpoint
- *(govern)* record claims, verification trajectory, canonical spec reviews, and final checkpoint for #2128
- *(specs)* refresh .manifest.json for v0.184.0 ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* refresh codebase attestation in VALIDATION.md ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* refresh codebase attestation in SEMANTICS.md ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* refresh codebase attestation in SECURITY.md ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* refresh codebase attestation in README.md ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* refresh codebase attestation in OPERATIONS.md ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* refresh codebase attestation in INTERFACES.md ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* refresh codebase attestation in INTENT.md ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* refresh codebase attestation in ARCHITECTURE.md ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* document ReadinessGate attribution and regressions in VALIDATION.md ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(specs)* document structured readiness failure_gate fallback in INTERFACES.md ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(managed)* pin Dockerfile.decapod to v0.184.0 ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(verify)* compare ordinary PROOF_HOOK_FAILED against scoped recovery prerequisite failure ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(verify)* cover structured failure_gate extraction, redaction, and leaf precedence ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(readiness)* assert READINESS_GATE_FINALIZATION on late verdict write failure ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(readiness)* initialize Blocker failure_gate in source_import ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(readiness)* initialize Blocker failure_gate in derived_import ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(readiness)* initialize Blocker failure_gate in snapshot host ([#2128](https://github.com/DecapodLabs/decapod/pull/2128))
- *(govern)* initialize approved plan, claims, and trajectory for #2128
- *(govern)* record canonical spec reviews and verification evidence for #2142
- *(specs)* refresh .manifest.json for v0.184.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* refresh VALIDATION.md for v0.184.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* refresh SEMANTICS.md for v0.184.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* refresh SECURITY.md for v0.184.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* refresh README.md for v0.184.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* refresh OPERATIONS.md for v0.184.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* refresh INTERFACES.md for v0.184.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* refresh INTENT.md for v0.184.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* refresh ARCHITECTURE.md for v0.184.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(managed)* pin Dockerfile.decapod to v0.184.0 ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* document historical proof custody replay boundary in SECURITY.md ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(specs)* document historical proof custody replay in INTERFACES.md ([#2142](https://github.com/DecapodLabs/decapod/pull/2142))
- *(verify)* add #2142 same-generation reclaim and post-completion release regressions
- *(govern)* record approved plan, claim, and trajectory for #2142
- *(govern)* refresh canonical spec reviews after v0.184.0 projections ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(govern)* refresh canonical spec reviews for v0.184.0 projections ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(specs)* refresh .manifest.json pin for v0.184.0 ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(managed)* pin Dockerfile.decapod to v0.184.0 ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(release)* refresh Dockerfile.decapod pin for v0.184.0 ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(specs)* refresh .manifest.json pin for v0.184.0 ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(govern)* record post-merge canonical spec reviews for v0.184.0 ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- reconcile origin/master (v0.184.0 cb09046fc) into #2281 with checkpoint
- *(govern)* record post-merge canonical spec reviews after cb09046fc ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- reconcile origin/master (cb09046fc, v0.184.0) into #2116 with checkpoint
- *(govern)* record post-merge canonical spec reviews for #2116
- *(govern)* record post-merge canonical spec reviews for #2281
- reconcile origin/master (fddec3789) into #2116 with checkpoint
- reconcile origin/master (fddec3789) into #2281 with checkpoint
- *(govern)* record supported claim, verification trajectory, and canonical spec reviews ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh .manifest.json after Living Specs update ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh VALIDATION.md attestation fingerprint ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh SEMANTICS.md attestation fingerprint ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh SECURITY.md attestation fingerprint ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh specs README.md attestation fingerprint ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh OPERATIONS.md attestation fingerprint ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh INTERFACES.md attestation fingerprint ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh INTENT.md attestation fingerprint ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* refresh ARCHITECTURE.md attestation fingerprint ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* record #2116 unit and integration verification in VALIDATION.md ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* document bounded project-check timeout observability in OPERATIONS.md ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* document project-check JSON timeout contract in INTERFACES.md ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(specs)* document regex caching and project-check timeout supervision in ARCHITECTURE.md ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(validate)* verify project-check JSON timeout preserves self_heal and blocker ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(validate)* verify timeout progress snapshot parsing and active-gate hint ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(workspace)* verify cached task-ID regex across repeated calls ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(workspace)* cache static task-ID branch regex in OnceLock ([#2116](https://github.com/DecapodLabs/decapod/pull/2116))
- *(govern)* initialize approved plan, claim, and trajectory for #2116
- *(govern)* record #2281 trajectory, spec reviews, and final checkpoint
- *(specs)* refresh VALIDATION.md for #2281
- *(specs)* refresh SEMANTICS.md for #2281
- *(specs)* refresh SECURITY.md for #2281
- *(specs)* refresh README.md for #2281
- *(specs)* refresh OPERATIONS.md for #2281
- *(specs)* refresh INTERFACES.md for #2281
- *(specs)* refresh INTENT.md for #2281
- *(specs)* refresh ARCHITECTURE.md for #2281
- *(specs)* refresh .manifest.json for #2281
- *(specs)* update OPERATIONS.md for bounded single-candidate workspace GC deferral ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(specs)* update INTERFACES.md for cooperative GC deadline and storage scan contracts ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(specs)* update ARCHITECTURE.md for cooperative workspace GC wall-clock budgeting ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(specs)* update INTENT.md for cooperative single-candidate workspace GC budgeting ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(workspace-gc)* verify single slow candidate deferral, unique-ref preservation, and safe retry ([#2281](https://github.com/DecapodLabs/decapod/pull/2281))
- *(govern)* initialize #2281 plan, trajectory, and claims
- *(govern)* record #2118 trajectory, supported claim, spec reviews, and final checkpoint
- *(specs)* refresh VALIDATION.md projection for #2118
- *(specs)* refresh SEMANTICS.md projection for #2118
- *(specs)* refresh SECURITY.md projection for #2118
- *(specs)* refresh README.md projection for #2118
- *(specs)* refresh OPERATIONS.md projection for #2118
- *(specs)* refresh INTERFACES.md projection for #2118
- *(specs)* refresh INTENT.md projection for #2118
- *(specs)* refresh ARCHITECTURE.md projection for #2118
- *(managed)* refresh specs manifest for #2118
- *(specs)* document todo done broker receipt and lease conflict contract in INTERFACES.md ([#2118](https://github.com/DecapodLabs/decapod/pull/2118))
- *(specs)* document todo done pre-write broker receipt in ARCHITECTURE.md ([#2118](https://github.com/DecapodLabs/decapod/pull/2118))
- *(group_broker)* verify claim->yield->done receipts for scoped and unscoped tasks ([#2118](https://github.com/DecapodLabs/decapod/pull/2118))
- *(effective_grant)* share task_requires_delegated_grant_on_conn predicate ([#2118](https://github.com/DecapodLabs/decapod/pull/2118))
- *(govern)* initialize #2118 governance journal, approved plan, trajectory, and claim
- *(govern)* record #2196 trajectory, spec reviews, and final checkpoint
- *(specs)* refresh VALIDATION.md for #2196
- *(specs)* refresh SEMANTICS.md for #2196
- *(specs)* refresh SECURITY.md for #2196
- *(specs)* refresh README.md for #2196
- *(specs)* refresh OPERATIONS.md for #2196
- *(specs)* refresh INTERFACES.md for #2196
- *(specs)* refresh INTENT.md for #2196
- *(specs)* refresh ARCHITECTURE.md for #2196
- *(specs)* refresh .manifest.json for #2196
- *(specs)* update SECURITY.md for #2196
- *(specs)* update OPERATIONS.md for #2196
- *(specs)* update INTERFACES.md for #2196
- *(specs)* update ARCHITECTURE.md for #2196
- *(specs)* update INTENT.md for #2196
- *(cli)* verify real-binary persistence failure, zero-rerun reconciliation, and cache boundary ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(cloud_proof)* verify ambiguous post-send outcome_unknown, scope denial, and conflict handling ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(health)* verify claim sync conflicts and non-blocking ancillary health_cache degradation ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(proof)* verify persistence failures, stale-pass rejection, policy denial, and durable reconciliation ([#2196](https://github.com/DecapodLabs/decapod/pull/2196))
- *(govern)* initialize #2196 governance journal and approved plan

## [0.188.0](https://github.com/DecapodLabs/decapod/compare/v0.187.0...v0.188.0) - 2026-12-13

### Added

- *(cloud)* handle interactive MFA browser handoff inline and sanitize JSON diagnostics ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(cloud)* emit MFA browser handoff and refresh AAL1->AAL2 session on resume ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(cloud)* register core::cloud_mfa module ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(cloud)* add cloud_mfa browser handoff, redaction, and masked TOTP retry/reconcile ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(rpc)* route structured portable Dactyl adapter status codes through transport diagnostics
- *(rpc)* classify #166/#168 portable cursor, snapshot, and reference failure classes
- *(cloud)* classify #166/#168 portable control errors in DactylProofControlTransport
- *(cloud)* map all 12 portable #166/#168 transport error codes without raw DB/HTTP advice
- *(error)* add all 12 portable #166/#168 CloudAuthErrorCode variants

### Fixed

- *(cloud)* preserve validated MFA authorization_url on agent todo diagnostics ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(cloud)* redact TOTP, QR, OTP, and refresh fields in cloud_admin JSON redactor ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(cloud)* sanitize CloudAuthDiagnostic and error Display against MFA/token leaks ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))

### Other

- Bind reviewed specifications for #2338 against master a677fb3d4d8a
- Reconcile accepted master for #2338 against master a677fb3d4d8a
- Bind reviewed specifications for #2338 after 0.187.0 refresh
- Bind reviewed specifications for #2378 after 0.187.0 refresh
- Refresh Dockerfile.decapod to 0.187.0 for #2338
- Refresh Dockerfile.decapod to 0.187.0 for #2378
- Bind reviewed specifications for #2378 with decapod 0.187.0
- Refresh release-bound manifest for #2378 with decapod 0.187.0
- Bind reviewed specifications for #2338 against master adb929b55562
- Reconcile accepted master for #2338 against master adb929b55562
- Bind reviewed specifications for #2378 against master adb929b55562
- Reconcile accepted master for #2378 against master adb929b55562
- Bind reviewed specifications for #2378 against master be024922c027
- Reconcile accepted master for #2378 against master be024922c027
- *(governance)* bind canonical Living Spec reviews after integrating v0.185.0
- *(specs)* refresh .manifest.json config_input_hash for v0.185.0
- *(config)* reconcile reviewed_sources_digest for v0.185.0
- *(agent)* sync config-schema.md with decapod v0.185.0 docs build
- reconcile origin/master (v0.185.0, 8fd6a0de1) and refresh Living Spec attestations
- *(govern)* re-record canonical spec reviews after v0.185.0 Dockerfile pin ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(managed)* pin Dockerfile.decapod to v0.185.0 ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(govern)* record post-merge v0.185.0 canonical spec reviews ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge v0.185.0 VALIDATION.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge v0.185.0 SEMANTICS.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge v0.185.0 SECURITY.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge v0.185.0 README.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge v0.185.0 OPERATIONS.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge v0.185.0 INTERFACES.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge v0.185.0 INTENT.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge v0.185.0 ARCHITECTURE.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge v0.185.0 .manifest.json projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- Merge origin/master (8fd6a0de1, v0.185.0) into cloud-mfa-2042 ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(govern)* record final post-merge canonical spec reviews ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge VALIDATION.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge SEMANTICS.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge SECURITY.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge README.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge OPERATIONS.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge INTERFACES.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge INTENT.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge ARCHITECTURE.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh post-merge .manifest.json projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- Merge origin/master into cloud-mfa-2042 ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(gov)* record final spec reviews against refreshed projections ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh .manifest.json projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh VALIDATION.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh SEMANTICS.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh README.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh INTENT.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh SECURITY.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh OPERATIONS.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh INTERFACES.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* refresh ARCHITECTURE.md projection ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* document Cloud MFA key custody and redaction boundaries ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* document Cloud MFA setup and resumption operations ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* document Cloud MFA interfaces and diagnostic contracts ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(specs)* document Cloud MFA handoff and AAL2 refresh architecture ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(cloud)* add admin MFA handoff redaction and AAL2 resumption proof ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(cloud)* add E2E MFA browser handoff, AAL2 refresh, and todo resume proofs ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(gov)* record approved plan, trajectory, and claims ([#2042](https://github.com/DecapodLabs/decapod/pull/2042))
- *(governance)* bind Living Spec reviews after integrating PR #2334
- Merge origin/master (PR #2334) and refresh Living Spec attestations
- *(governance)* bind Living Spec reviews for signed v0.182.6 (#166/#168/#2277)
- *(specs)* refresh .manifest.json for signed v0.182.6
- *(specs)* refresh SEMANTICS.md attestation for signed v0.182.6
- *(specs)* refresh SECURITY.md attestation for signed v0.182.6
- *(specs)* refresh specs README.md attestation for signed v0.182.6
- *(specs)* refresh OPERATIONS.md attestation for signed v0.182.6
- *(specs)* refresh VALIDATION.md attestation for signed v0.182.6
- *(specs)* refresh INTERFACES.md attestation for signed v0.182.6
- *(specs)* refresh ARCHITECTURE.md attestation for signed v0.182.6
- *(specs)* refresh INTENT.md attestation for signed v0.182.6
- *(managed)* refresh Dockerfile.decapod pin for signed v0.182.6
- *(config)* reconcile reviewed_sources_digest for v0.182.6
- Merge origin/master (release v0.182.6)
- *(governance)* bind Living Spec reviews after integrating PR #2327
- Merge origin/master (PR #2327) and refresh Living Spec attestations
- *(governance)* bind Living Spec reviews for signed v0.182.5 (#166/#168/#2277)
- *(specs)* refresh .manifest.json for signed v0.182.5
- *(specs)* refresh SEMANTICS.md generated attestation
- *(specs)* refresh SECURITY.md generated attestation
- *(specs)* refresh specs README.md generated attestation
- *(specs)* refresh OPERATIONS.md generated attestation
- *(specs)* document dactyl-db 0.26.0 qualification test coverage in VALIDATION.md
- *(specs)* document #166/#168 portable error codes and qualification contract in INTERFACES.md
- *(specs)* document dactyl-db 0.26.0 pin and #166/#168 error wiring in ARCHITECTURE.md
- *(specs)* document dactyl-db 0.26.0 consumer qualification intent (#166/#168/#2277)
- *(managed)* refresh Dockerfile.decapod pin for signed v0.182.5
- *(dactyl)* add CLI/RPC consumer qualification suite for dactyl-db 0.26.0 (#166/#168/#2277)
- *(deps)* pin dactyl-db =0.26.0 and crates.io SHA-256 in release dependency policy
- *(config)* reconcile reviewed_sources_digest for dactyl-db 0.26.0
- *(bazel)* sync MODULE.bazel.lock for dactyl-db 0.26.0 and v0.182.5
- *(deps)* lock dactyl-db 0.26.0 from crates.io (#166/#168)
- *(deps)* bump dactyl-db to =0.26.0 (#166/#168/#2277)
- *(governance)* initialize checkpointed PR governance journal for dactyl-db 0.26.0 qualification ([#2277](https://github.com/DecapodLabs/decapod/pull/2277))

## [0.187.0](https://github.com/DecapodLabs/decapod/compare/v0.186.1...v0.187.0) - 2026-12-12

### Added

- *(security)* read authoritative Cloud action receipt evidence without opening retained SQLite ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(cloud)* add non-interactive read-only Cloud session connector for security evidence ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(dactyl)* expose connector-bound Cloud bridge and action receipt stream reads ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(cloud)* add local custody candidate preflight lookup ([#2336](https://github.com/DecapodLabs/decapod/pull/2336))

### Fixed

- *(cloud)* reject unbound hosted lease renewal before Cloud contact ([#2336](https://github.com/DecapodLabs/decapod/pull/2336))

### Other

- Bind reviewed specifications for #2369 against master 5fec147c06fd
- Reconcile accepted master for #2369 against master 5fec147c06fd
- Bind reviewed specifications for #2339 against master f868f6dc5541
- Reconcile accepted master for #2339 against master f868f6dc5541
- Bind reviewed specifications for #2354 against master a2578510e3fb
- Reconcile accepted master for #2354 against master a2578510e3fb
- *(governance)* record canonical spec reviews after origin/master v0.185.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(specs)* refresh .manifest.json for official Decapod v0.185.0 ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(specs)* refresh VALIDATION.md after origin/master v0.185.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(specs)* refresh SEMANTICS.md after origin/master v0.185.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(specs)* refresh SECURITY.md after origin/master v0.185.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(specs)* refresh README.md after origin/master v0.185.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(specs)* refresh OPERATIONS.md after origin/master v0.185.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(specs)* refresh INTERFACES.md after origin/master v0.185.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(specs)* refresh INTENT.md after origin/master v0.185.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(specs)* refresh ARCHITECTURE.md after origin/master v0.185.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(release)* refresh Dockerfile.decapod pin to v0.185.0 ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(agent)* sync config-schema.md via v0.185.0 docs build ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Merge origin/master (PR #2376 / v0.185.0) into cloud-consent-2322 ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(govern)* record canonical spec reviews and final checkpoint after cloud_cli_boundary env lock
- *(specs)* refresh VALIDATION.md attestation after cloud_cli_boundary env lock
- *(specs)* refresh SEMANTICS.md attestation after cloud_cli_boundary env lock
- *(specs)* refresh SECURITY.md attestation after cloud_cli_boundary env lock
- *(specs)* refresh README.md attestation after cloud_cli_boundary env lock
- *(specs)* refresh OPERATIONS.md attestation after cloud_cli_boundary env lock
- *(specs)* refresh INTERFACES.md attestation after cloud_cli_boundary env lock
- *(specs)* refresh INTENT.md attestation after cloud_cli_boundary env lock
- *(specs)* refresh ARCHITECTURE.md attestation after cloud_cli_boundary env lock
- *(specs)* refresh .manifest.json attestation after cloud_cli_boundary env lock
- *(cloud)* serialize process-wide cloud custody env vars in cloud_cli_boundary ([#2336](https://github.com/DecapodLabs/decapod/pull/2336))
- *(govern)* record post-merge canonical spec reviews and final checkpoint for #2336 on v0.185.0
- *(specs)* refresh .manifest.json projection for v0.185.0
- *(specs)* refresh VALIDATION.md attestation for v0.185.0
- *(specs)* refresh SEMANTICS.md attestation for v0.185.0
- *(specs)* refresh SECURITY.md attestation for v0.185.0
- *(specs)* refresh README.md attestation for v0.185.0
- *(specs)* refresh OPERATIONS.md attestation for v0.185.0
- *(specs)* refresh INTERFACES.md attestation for v0.185.0
- *(specs)* refresh INTENT.md attestation for v0.185.0
- *(specs)* refresh ARCHITECTURE.md attestation for v0.185.0
- *(release)* refresh Dockerfile.decapod pin for v0.185.0
- *(agent)* sync config-schema.md with v0.185.0 docs build
- reconcile origin/master (v0.185.0) into #2336 with checkpoint
- *(govern)* refresh canonical spec reviews after origin/master 8fd6a0de1 merge for Decapod v0.185.0 ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh VALIDATION.md after origin/master 8fd6a0de1 merge for Decapod v0.185.0 ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh SEMANTICS.md after origin/master 8fd6a0de1 merge for Decapod v0.185.0 ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh SECURITY.md after origin/master 8fd6a0de1 merge for Decapod v0.185.0 ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh README.md after origin/master 8fd6a0de1 merge for Decapod v0.185.0 ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh OPERATIONS.md after origin/master 8fd6a0de1 merge for Decapod v0.185.0 ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh INTERFACES.md after origin/master 8fd6a0de1 merge for Decapod v0.185.0 ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh INTENT.md after origin/master 8fd6a0de1 merge for Decapod v0.185.0 ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh ARCHITECTURE.md after origin/master 8fd6a0de1 merge for Decapod v0.185.0 ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(managed)* refresh Dockerfile.decapod projection for Decapod v0.185.0 ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(managed)* refresh .manifest.json projection for Decapod v0.185.0 ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(merge)* reconcile origin/master 8fd6a0de1 into #2179
- *(governance)* record canonical spec reviews after v0.184.0 projection refresh ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(govern)* refresh canonical spec reviews for Decapod v0.184.0 ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(managed)* refresh Dockerfile.decapod projection for Decapod v0.184.0 ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(managed)* refresh .manifest.json projection for Decapod v0.184.0 ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh .manifest.json for official Decapod v0.184.0 ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(release)* refresh Dockerfile.decapod pin to v0.184.0 ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(governance)* record canonical spec reviews after origin/master v0.184.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh VALIDATION.md after origin/master v0.184.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh SEMANTICS.md after origin/master v0.184.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh SECURITY.md after origin/master v0.184.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh README.md after origin/master v0.184.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh OPERATIONS.md after origin/master v0.184.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh INTERFACES.md after origin/master v0.184.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh INTENT.md after origin/master v0.184.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh ARCHITECTURE.md after origin/master v0.184.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh .manifest.json after origin/master v0.184.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Merge origin/master (PR #2355 / v0.184.0) into cloud-consent-2322 ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(govern)* refresh canonical spec reviews after origin/master cb09046fc merge ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh VALIDATION.md after origin/master cb09046fc merge ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh SEMANTICS.md after origin/master cb09046fc merge ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh SECURITY.md after origin/master cb09046fc merge ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh README.md after origin/master cb09046fc merge ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh OPERATIONS.md after origin/master cb09046fc merge ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh INTERFACES.md after origin/master cb09046fc merge ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh INTENT.md after origin/master cb09046fc merge ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh ARCHITECTURE.md after origin/master cb09046fc merge ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh .manifest.json after origin/master cb09046fc merge ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(merge)* reconcile origin/master cb09046fc into #2179
- *(governance)* record canonical spec reviews after origin/master #2348 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh VALIDATION.md after origin/master #2348 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh SEMANTICS.md after origin/master #2348 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh SECURITY.md after origin/master #2348 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh README.md after origin/master #2348 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh OPERATIONS.md after origin/master #2348 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh INTERFACES.md after origin/master #2348 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh INTENT.md after origin/master #2348 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh ARCHITECTURE.md after origin/master #2348 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh .manifest.json after origin/master #2348 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Merge origin/master (PR #2348 / #2294) and unify PolicyCommand::Request ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(govern)* record #2179 claims, trajectory, spec reviews, and final checkpoint
- *(specs)* refresh VALIDATION.md projection for #2179
- *(specs)* refresh SEMANTICS.md projection for #2179
- *(specs)* update SECURITY.md for Cloud security evidence isolation ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh README.md projection for #2179
- *(specs)* refresh OPERATIONS.md projection for #2179
- *(specs)* update INTERFACES.md for Cloud security evidence interface ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh INTENT.md projection for #2179
- *(specs)* update ARCHITECTURE.md for Cloud security evidence stream ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(specs)* refresh .manifest.json projection for #2179
- *(security)* qualify Cloud receipt stream evidence, failure modes, and Local negative controls ([#2179](https://github.com/DecapodLabs/decapod/pull/2179))
- *(govern)* initialize plan, claims, and trajectory for #2179
- *(governance)* record canonical spec reviews after origin/master v0.183.0 sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh VALIDATION.md with v0.183.0 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh SEMANTICS.md with v0.183.0 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh SECURITY.md with v0.183.0 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh README.md with v0.183.0 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh OPERATIONS.md with v0.183.0 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh INTERFACES.md with v0.183.0 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh INTENT.md with v0.183.0 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh ARCHITECTURE.md with v0.183.0 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh .manifest.json with v0.183.0 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Merge origin/master (PR #2345 / #2340) into cloud-consent-2322 ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Merge origin/master (v0.183.0 / PR #2349) into cloud-consent-2322 ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(govern)* record #2336 trajectory, claims, spec reviews, and final checkpoint
- *(specs)* refresh .manifest.json projection for #2336
- *(specs)* refresh VALIDATION.md projection for #2336
- *(specs)* refresh SEMANTICS.md projection for #2336
- *(specs)* refresh README.md projection for #2336
- *(specs)* refresh INTENT.md projection for #2336
- *(specs)* update SECURITY.md for hosted renewal custody preflight ([#2336](https://github.com/DecapodLabs/decapod/pull/2336))
- *(specs)* update OPERATIONS.md for hosted renewal custody preflight ([#2336](https://github.com/DecapodLabs/decapod/pull/2336))
- *(specs)* update INTERFACES.md for hosted renewal custody preflight ([#2336](https://github.com/DecapodLabs/decapod/pull/2336))
- *(specs)* update ARCHITECTURE.md for hosted renewal custody preflight ([#2336](https://github.com/DecapodLabs/decapod/pull/2336))
- *(release)* refresh Dockerfile.decapod for v0.183.0 ([#2336](https://github.com/DecapodLabs/decapod/pull/2336))
- *(cloud)* verify unbound hosted renewal preflight and bound auth preservation ([#2336](https://github.com/DecapodLabs/decapod/pull/2336))
- *(govern)* initialize #2336 governance plan, claims, and trajectory
- *(governance)* record canonical spec reviews after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh VALIDATION.md with official v0.182.6 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh SEMANTICS.md with official v0.182.6 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh SECURITY.md with official v0.182.6 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh README.md with official v0.182.6 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh OPERATIONS.md with official v0.182.6 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh INTERFACES.md with official v0.182.6 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh INTENT.md with official v0.182.6 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh ARCHITECTURE.md with official v0.182.6 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh .manifest.json with official v0.182.6 after origin/master sync ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Merge origin/master (PR #2334) into cloud-consent-2322 ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- *(governance)* record canonical spec reviews for #2322
- Refresh Dockerfile.decapod for Decapod v0.182.6 baseline ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh .manifest.json for Decapod v0.182.6 baseline ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh VALIDATION.md after v0.182.6 base merge ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh SEMANTICS.md after v0.182.6 base merge ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh SECURITY.md after v0.182.6 base merge ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh README.md after v0.182.6 base merge ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh OPERATIONS.md after v0.182.6 base merge ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh INTERFACES.md after v0.182.6 base merge ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh INTENT.md after v0.182.6 base merge ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh ARCHITECTURE.md after v0.182.6 base merge ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh .manifest.json after v0.182.6 base merge ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Integrate accepted origin/master (v0.182.6 release metadata) into #2322 branch
- Refresh VALIDATION.md after master merge and clippy fix ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh SEMANTICS.md after master merge and clippy fix ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh SECURITY.md after master merge and clippy fix ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh README.md after master merge and clippy fix ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh OPERATIONS.md after master merge and clippy fix ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh INTERFACES.md after master merge and clippy fix ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh INTENT.md after master merge and clippy fix ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh ARCHITECTURE.md after master merge and clippy fix ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh .manifest.json after master merge and clippy fix ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Fix clippy disallowed_methods and slice::from_ref in 2322 tests
- Integrate accepted origin/master ([#2327](https://github.com/DecapodLabs/decapod/pull/2327)) into #2322 branch
- Refresh managed spec manifest for #2322
- Refresh SEMANTICS.md generated spec attestation
- Refresh README.md generated spec attestation
- Refresh OPERATIONS.md generated spec attestation
- Update VALIDATION.md with #2322 verification evidence
- Update SECURITY.md for Cloud consent session isolation ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Update INTERFACES.md for policy request/poll/consume contracts ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Update ARCHITECTURE.md for sender-bound Cloud consent routing ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Update INTENT.md for sender-bound Cloud consent requests ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Refresh managed Dockerfile pin to v0.182.5
- Add adversarial sender-bound Cloud consent integration tests ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Allowlist propodus_governance_agent_v1 actions in Cloud container relay ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Reference govern policy request in Cloud transition remediation ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Add govern policy request, poll, and cloud-request-id consume CLI ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Implement sender-bound Cloud consent request and readback protocol ([#2322](https://github.com/DecapodLabs/decapod/pull/2322))
- Record governance plan, claim, and trajectory for #2322

## [0.186.1](https://github.com/DecapodLabs/decapod/compare/v0.186.0...v0.186.1) - 2026-12-12

### Added

- *(lib)* wire workspace reconcile CLI and RPC handlers ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(interop)* register workspace.reconcile operation metadata ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(rpc)* register workspace.reconcile capability ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(cli)* add decapod workspace reconcile subcommand ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(workspace)* classify merge preflight conflicts via scratch object store ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(core)* register workspace_reconcile module ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(workspace)* add read-only reconciliation preview and projection recovery engine ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(govern)* re-export preview_reconcile_merge in governance_document ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(govern)* expose read-only preview_reconcile_merge helper ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))

### Other

- Review generated documentation refresh for #2374 against master 9f294cb0bdd9
- Sync generated command contracts for #2374 against master 9f294cb0bdd9
- Bind reviewed specifications for #2374 against master 9f294cb0bdd9
- Reconcile accepted master for #2374 against master 9f294cb0bdd9
- Bind reviewed specifications for #2342 against master 8e5229c08ff6
- Reconcile accepted master for #2342 against master 8e5229c08ff6
- Bind reviewed specifications for #2333 against master 1a8be266e78a
- Reconcile accepted master for #2333 against master 1a8be266e78a
- Bind reviewed v0.186.0 projections for #2331 against master 2b65e44ee925
- Refresh v0.186.0 projections for #2331 against master 2b65e44ee925
- Bind reviewed specifications for #2331 against master 2b65e44ee925
- Reconcile accepted master for #2331 against master 2b65e44ee925
- Bind reviewed specifications for #2331 against master 7aa82f86cf44
- Reconcile accepted master for #2331 against master 7aa82f86cf44
- *(govern)* record canonical spec reviews for exact in-scope diff
- Restore docs/agent/config-schema.md to origin/master
- Record v0.185.0 canonical spec reviews against origin/master
- Refresh VALIDATION.md against v0.185.0
- Refresh SEMANTICS.md against v0.185.0
- Refresh SECURITY.md against v0.185.0
- Refresh README.md against v0.185.0
- Refresh OPERATIONS.md against v0.185.0
- Refresh INTERFACES.md against v0.185.0
- Refresh INTENT.md against v0.185.0
- Refresh ARCHITECTURE.md against v0.185.0
- Refresh .manifest.json against v0.185.0
- Record canonical spec review dispositions against origin/master v0.185.0
- Refresh Dockerfile.decapod pin to v0.185.0
- Sync docs/agent/config-schema.md with v0.185.0 docs build
- Refresh codebase attestation in VALIDATION.md for v0.185.0
- Refresh codebase attestation in SEMANTICS.md for v0.185.0
- Refresh codebase attestation in SECURITY.md for v0.185.0
- Refresh codebase attestation in README.md for v0.185.0
- Refresh codebase attestation in OPERATIONS.md for v0.185.0
- Refresh codebase attestation in INTERFACES.md for v0.185.0
- Refresh codebase attestation in INTENT.md for v0.185.0
- Refresh codebase attestation in ARCHITECTURE.md for v0.185.0
- Refresh managed specs manifest for v0.185.0 merge
- Pin managed Dockerfile.decapod to Decapod v0.185.0
- Sync docs/agent/config-schema.md with v0.185.0 docs build
- Merge origin/master (v0.185.0, 8fd6a0de1) into PR #2331 branch
- Merge origin/master (v0.185.0) and reconcile governance
- *(govern)* record canonical spec reviews against origin/master (v0.185.0)
- Refresh .manifest.json with released Decapod v0.185.0
- Refresh VALIDATION.md with released Decapod v0.185.0
- Refresh SEMANTICS.md with released Decapod v0.185.0
- Refresh SECURITY.md with released Decapod v0.185.0
- Refresh README.md with released Decapod v0.185.0
- Refresh OPERATIONS.md with released Decapod v0.185.0
- Refresh INTERFACES.md with released Decapod v0.185.0
- Refresh INTENT.md with released Decapod v0.185.0
- Refresh ARCHITECTURE.md with released Decapod v0.185.0
- Refresh Dockerfile.decapod with released Decapod v0.185.0
- Sync docs/agent/config-schema.md with released Decapod v0.185.0
- reconcile origin/master (v0.185.0, 8fd6a0de1) with checkpoint
- *(govern)* record canonical spec reviews after docs build sync ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(agent)* sync config-schema.md via source-built decapod docs build ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(govern)* record canonical spec reviews after v0.185.0 Dockerfile pin ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(managed)* pin Dockerfile.decapod to v0.185.0 ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(govern)* record canonical spec reviews after v0.185.0 merge ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(specs)* refresh .decapod/managed/specs/VALIDATION.md for v0.185.0 ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(specs)* refresh .decapod/managed/specs/SEMANTICS.md for v0.185.0 ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(specs)* refresh .decapod/managed/specs/SECURITY.md for v0.185.0 ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(specs)* refresh .decapod/managed/specs/README.md for v0.185.0 ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(specs)* refresh .decapod/managed/specs/OPERATIONS.md for v0.185.0 ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(specs)* refresh .decapod/managed/specs/INTERFACES.md for v0.185.0 ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(specs)* refresh .decapod/managed/specs/INTENT.md for v0.185.0 ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(specs)* refresh .decapod/managed/specs/ARCHITECTURE.md for v0.185.0 ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(specs)* refresh .decapod/managed/.manifest.json for v0.185.0 ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- reconcile origin/master (8fd6a0de1, v0.185.0) into #2108
- *(govern)* record canonical spec reviews after v0.184.1 projections ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(specs)* refresh .manifest.json for v0.184.1 ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(managed)* pin Dockerfile.decapod to v0.184.1 ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(govern)* record post-merge canonical spec reviews after 0d3b5f14a ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- reconcile origin/master (0d3b5f14aa07) managed spec projections and governance journal
- *(govern)* record claims, trajectory evidence, and canonical spec reviews ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(specs)* refresh .manifest.json after #2108 living spec updates
- *(specs)* document fail-closed security boundaries for workspace reconcile ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(specs)* document post-merge managed spec reconciliation workflow ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(specs)* document workspace reconcile CLI, RPC, and preflight interfaces ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(specs)* document managed spec projection preview and recovery architecture ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- reconcile origin/master (aa0f2f0f1d5c) managed spec projections and governance journal
- *(agent)* sync config-schema.md via decapod docs build ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(integration)* verify two-workstream projection recovery and refusal guards ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(workspace)* verify six conflict classes, scratch objects, and 3-way spec merge ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(managed)* pin Dockerfile.decapod to v0.184.0 ([#2108](https://github.com/DecapodLabs/decapod/pull/2108))
- *(govern)* scope plan, claims, and trajectory for #2108
- Refresh .manifest.json with released Decapod v0.182.8
- Refresh VALIDATION.md with released Decapod v0.182.8
- Refresh SEMANTICS.md with released Decapod v0.182.8
- Refresh SECURITY.md with released Decapod v0.182.8
- Refresh README.md with released Decapod v0.182.8
- Refresh OPERATIONS.md with released Decapod v0.182.8
- Refresh INTERFACES.md with released Decapod v0.182.8
- Refresh INTENT.md with released Decapod v0.182.8
- Refresh ARCHITECTURE.md with released Decapod v0.182.8
- Review checkout-local data retention with the accepted reserve
- Preserve checkout-data retention guidance in VALIDATION.md
- Preserve checkout-data retention guidance in OPERATIONS.md
- Integrate the accepted workspace reserve into checkout-data retention
- Refresh .manifest.json with released Decapod v0.182.8
- Refresh VALIDATION.md with released Decapod v0.182.8
- Refresh SEMANTICS.md with released Decapod v0.182.8
- Refresh SECURITY.md with released Decapod v0.182.8
- Refresh README.md with released Decapod v0.182.8
- Refresh OPERATIONS.md with released Decapod v0.182.8
- Refresh INTERFACES.md with released Decapod v0.182.8
- Refresh INTENT.md with released Decapod v0.182.8
- Refresh ARCHITECTURE.md with released Decapod v0.182.8
- Refresh Dockerfile.decapod with released Decapod v0.182.8
- Record verification against the accepted workspace safeguards
- Integrate released Decapod v0.182.8
- Preserve checkout retention guidance in VALIDATION.md
- Preserve checkout retention guidance in OPERATIONS.md
- Integrate accepted standalone Git history protection
- Review workspace specs for the corrected regression fixture
- Refresh .manifest.json for the corrected fixture
- Refresh VALIDATION.md for the corrected fixture
- Refresh SEMANTICS.md for the corrected fixture
- Refresh SECURITY.md for the corrected fixture
- Refresh README.md for the corrected fixture
- Refresh OPERATIONS.md for the corrected fixture
- Refresh INTERFACES.md for the corrected fixture
- Refresh INTENT.md for the corrected fixture
- Refresh ARCHITECTURE.md for the corrected fixture
- Remove redundant borrow from checkout retention regression
- Refresh .manifest.json for checkout-local governance retention
- Refresh VALIDATION.md for checkout-local governance retention
- Refresh SEMANTICS.md for checkout-local governance retention
- Refresh SECURITY.md for checkout-local governance retention
- Refresh README.md for checkout-local governance retention
- Refresh OPERATIONS.md for checkout-local governance retention
- Refresh INTERFACES.md for checkout-local governance retention
- Refresh INTENT.md for checkout-local governance retention
- Refresh ARCHITECTURE.md for checkout-local governance retention
- Refresh Dockerfile.decapod for checkout-local governance retention
- Record checkout-local governance retention verification
- Preserve checkout retention guidance in VALIDATION.md
- Preserve checkout retention guidance in OPERATIONS.md
- Bind retention work to accepted bounded reclamation
- Integrate accepted bounded workspace reclamation
- Refresh .manifest.json for checkout-local governance retention
- Refresh VALIDATION.md for checkout-local governance retention
- Refresh SEMANTICS.md for checkout-local governance retention
- Refresh SECURITY.md for checkout-local governance retention
- Refresh README.md for checkout-local governance retention
- Refresh OPERATIONS.md for checkout-local governance retention
- Refresh INTERFACES.md for checkout-local governance retention
- Refresh INTENT.md for checkout-local governance retention
- Refresh ARCHITECTURE.md for checkout-local governance retention
- Refresh Dockerfile.decapod for checkout-local governance retention
- Record checkout-local governance retention verification
- Keep Cloud cutover workspaces on the hosted storage boundary in workspace_gc_storage_2034_2035.rs
- Keep Cloud cutover workspaces on the hosted storage boundary in workspace_storage.rs
- Preserve the Cloud storage boundary in OPERATIONS.md
- Preserve the Cloud storage boundary in workspace_gc_storage_2034_2035.rs
- Preserve the Cloud storage boundary in workspace_gc.rs
- Preserve the Cloud storage boundary in workspace_storage.rs
- Protect checkout-local governance state in VALIDATION.md
- Protect checkout-local governance state in OPERATIONS.md
- Protect checkout-local governance state in workspace_gc.rs
- Protect checkout-local governance state in workspace_storage.rs
- Reproduce loss of ignored governance state during retirement
- Record legacy checkout governance preservation scope
- Refresh .manifest.json against the accepted lifecycle ledger
- Refresh VALIDATION.md against the accepted lifecycle ledger
- Refresh SEMANTICS.md against the accepted lifecycle ledger
- Refresh SECURITY.md against the accepted lifecycle ledger
- Refresh README.md against the accepted lifecycle ledger
- Refresh OPERATIONS.md against the accepted lifecycle ledger
- Refresh INTERFACES.md against the accepted lifecycle ledger
- Refresh INTENT.md against the accepted lifecycle ledger
- Refresh ARCHITECTURE.md against the accepted lifecycle ledger
- Bind workspace proof to the accepted ledger checks
- Integrate accepted lifecycle ledger and capacity changes
- Bind reviewed project specs to the accepted release
- Refresh reviewed release evidence in VALIDATION.md
- Refresh reviewed release evidence in SEMANTICS.md
- Refresh reviewed release evidence in SECURITY.md
- Refresh reviewed release evidence in README.md
- Refresh reviewed release evidence in OPERATIONS.md
- Refresh reviewed release evidence in INTERFACES.md
- Refresh reviewed release evidence in INTENT.md
- Refresh reviewed release evidence in ARCHITECTURE.md
- Refresh reviewed release evidence in .manifest.json
- Preserve the authored contract in VALIDATION
- Preserve the authored contract in SECURITY
- Preserve the authored contract in ARCHITECTURE
- Reconcile the branch with the accepted Decapod release
- Refresh .manifest.json for task workstream capacity
- Refresh VALIDATION.md for task workstream capacity
- Refresh SEMANTICS.md for task workstream capacity
- Refresh SECURITY.md for task workstream capacity
- Refresh README.md for task workstream capacity
- Refresh OPERATIONS.md for task workstream capacity
- Refresh INTERFACES.md for task workstream capacity
- Refresh INTENT.md for task workstream capacity
- Refresh ARCHITECTURE.md for task workstream capacity
- Refresh Dockerfile.decapod for task workstream capacity
- Record verified task workstream admission
- Describe task attribution for local workspace admission
- Charge linked checkout admission to its assigned task workstream
- Record authenticated workstream IDs in linked workspace allocations
- Record the authenticated workstream capacity scope
- Bind reviewed project specs to the accepted release
- Refresh reviewed release evidence in VALIDATION.md
- Refresh reviewed release evidence in SEMANTICS.md
- Refresh reviewed release evidence in SECURITY.md
- Refresh reviewed release evidence in README.md
- Refresh reviewed release evidence in OPERATIONS.md
- Refresh reviewed release evidence in INTERFACES.md
- Refresh reviewed release evidence in INTENT.md
- Refresh reviewed release evidence in ARCHITECTURE.md
- Refresh reviewed release evidence in Dockerfile.decapod
- Refresh reviewed release evidence in .manifest.json
- Preserve the authored contract in VALIDATION
- Preserve the authored contract in SECURITY
- Preserve the authored contract in ARCHITECTURE
- Reconcile the branch with the accepted Decapod release
- Record verified native snapshot ref isolation evidence
- Recheck source history restrictions after preparing the native bundle
- Record the reviewed native capture contract
- Refresh native snapshot evidence in VALIDATION.md
- Refresh native snapshot evidence in SEMANTICS.md
- Refresh native snapshot evidence in SECURITY.md
- Refresh native snapshot evidence in README.md
- Refresh native snapshot evidence in OPERATIONS.md
- Refresh native snapshot evidence in INTERFACES.md
- Refresh native snapshot evidence in INTENT.md
- Refresh native snapshot evidence in ARCHITECTURE.md
- Refresh native snapshot evidence in .manifest.json
- Document captured native snapshot references in VALIDATION
- Document captured native snapshot references in SECURITY
- Document captured native snapshot references in ARCHITECTURE
- Compare only captured refs during native repository snapshot preparation
- Exercise concurrent Git ref updates during native snapshot preparation

## [0.186.0](https://github.com/DecapodLabs/decapod/compare/v0.185.0...v0.186.0) - 2026-12-12

### Added

- *(verification)* dispatch verify.lane.* RPCs with live provider adapters ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* add qa verify lane CLI subcommands with live provider-input ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* add verify.lane.* RPC params with live provider_input and capabilities ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* register verify.lane.* ops in interop manifest ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* export anneal_pilot, deterministic_verification, and tear_pilot in core ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* add deterministic verification lane core with live Anneal and Tear bridges ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* port Anomaly Tear custody exploration and replay pilot ([#2382](https://github.com/DecapodLabs/decapod/pull/2382))
- *(verification)* port Google Anneal 0.2.0-alpha pilot and Receipt v3 parser ([#2381](https://github.com/DecapodLabs/decapod/pull/2381))
- *(db)* add zero-write read-only SQLite snapshot connection ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(storage)* add read-only existing shared lock acquisition ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))

### Fixed

- *(test)* create unconfigured .decapod dir in verify_tests for hermetic Linux CI ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* update unified verify CLI/RPC tests for boxed ProviderRunInput ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* update unified proof tests for boxed ProviderRunInput ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* box ProviderRunInput variants and align scope kinds ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(rpc)* bypass Local startup and trace writes for allowlisted observe.* RPCs ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(telemetry)* use zero-write SQLite snapshot reader for workload counts ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(projection)* use zero-write SQLite snapshot reader for event projections ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(observe)* use zero-write SQLite snapshot reader in observability projections ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(workspace)* report bounded GC outcome and retry disposition on capacity refusals ([#2319](https://github.com/DecapodLabs/decapod/pull/2319))

### Other

- Bind reviewed specifications for #2330 against master 7300156413c6
- Reconcile accepted master for #2330 against master 7300156413c6
- Bind reviewed specifications for #2328 against master cbf34ff3894d
- Reconcile accepted master for #2328 against master cbf34ff3894d
- Bind reviewed specifications for #2326 against master 7aa82f86cf44
- Reconcile accepted master for #2326 against master 7aa82f86cf44
- Bind #2346 reviews to the integrated observation RPC tree
- Reconcile accepted master for #2346 against master afb4bba14029
- Bind #2344 specification reviews to the integrated tree
- Merge current master into #2344 with reviewed capacity diagnostics
- *(govern)* re-record canonical spec reviews for exact in-scope diff
- Restore docs/agent/config-schema.md to origin/master within task grant scope
- *(govern)* record canonical spec reviews after v0.185.0 merge
- *(specs)* refresh .manifest.json attestation against v0.185.0
- *(specs)* refresh VALIDATION.md attestation against v0.185.0
- *(specs)* refresh SEMANTICS.md attestation against v0.185.0
- *(specs)* refresh SECURITY.md attestation against v0.185.0
- *(specs)* refresh README.md attestation against v0.185.0
- *(specs)* refresh OPERATIONS.md attestation against v0.185.0
- *(specs)* refresh INTERFACES.md attestation against v0.185.0
- *(specs)* refresh INTENT.md attestation against v0.185.0
- *(specs)* refresh ARCHITECTURE.md attestation against v0.185.0
- *(managed)* refresh Dockerfile.decapod pin to v0.185.0
- *(agent)* sync config-schema.md with v0.185.0 docs build
- Record v0.185.0 spec reviews and bind standalone index recovery to accepted base
- Refresh .manifest.json with released Decapod v0.185.0
- Refresh VALIDATION.md with released Decapod v0.185.0
- Refresh SEMANTICS.md with released Decapod v0.185.0
- Refresh SECURITY.md with released Decapod v0.185.0
- Refresh README.md with released Decapod v0.185.0
- Refresh OPERATIONS.md with released Decapod v0.185.0
- Refresh INTERFACES.md with released Decapod v0.185.0
- Refresh INTENT.md with released Decapod v0.185.0
- Refresh ARCHITECTURE.md with released Decapod v0.185.0
- Refresh Dockerfile.decapod with released Decapod v0.185.0
- Sync docs/agent/config-schema.md with Decapod v0.185.0 docs build
- *(govern)* record canonical spec reviews after reconciling origin/master v0.185.0
- reconcile origin/master (v0.185.0) into PR #2326
- Refresh .manifest.json attestation for v0.185.0
- Refresh VALIDATION.md attestation for v0.185.0
- Refresh SEMANTICS.md attestation for v0.185.0
- Refresh SECURITY.md attestation for v0.185.0
- Refresh README.md attestation for v0.185.0
- Refresh OPERATIONS.md attestation for v0.185.0
- Refresh INTERFACES.md attestation for v0.185.0
- Refresh INTENT.md attestation for v0.185.0
- Refresh ARCHITECTURE.md attestation for v0.185.0
- Sync docs/agent/config-schema.md via decapod docs build for v0.185.0
- Refresh Dockerfile.decapod release pin for v0.185.0
- Preserve standalone index recovery prose in VALIDATION.md
- Preserve standalone index recovery prose in OPERATIONS.md
- Use shared ambient Git override check during workspace reclamation
- Share ambient Git override check with workspace reclamation
- Integrate accepted v0.185.0 into standalone index retirement
- reconcile origin/master (v0.185.0) with checkpoint
- *(govern)* refresh canonical spec reviews after origin/master 8fd6a0de1 merge ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(specs)* refresh VALIDATION.md attestation for v0.185.0 ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(specs)* refresh SEMANTICS.md attestation for v0.185.0 ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(specs)* refresh SECURITY.md attestation for v0.185.0 ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(specs)* refresh README.md attestation for v0.185.0 ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(specs)* refresh OPERATIONS.md attestation for v0.185.0 ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(specs)* refresh INTERFACES.md attestation for v0.185.0 ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(specs)* refresh INTENT.md attestation for v0.185.0 ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(specs)* refresh ARCHITECTURE.md attestation for v0.185.0 ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(specs)* refresh .manifest.json attestation for v0.185.0 ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(agent)* sync config-schema.md via v0.185.0 docs build ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(managed)* pin Dockerfile.decapod to v0.185.0 ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(merge)* reconcile with origin/master 8fd6a0de1 ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(govern)* refresh spec reviews after origin/master 8fd6a0de1 merge ([#2319](https://github.com/DecapodLabs/decapod/pull/2319))
- *(agent)* sync config-schema.md via v0.185.0 docs build ([#2319](https://github.com/DecapodLabs/decapod/pull/2319))
- *(managed)* pin Dockerfile.decapod to v0.185.0 ([#2319](https://github.com/DecapodLabs/decapod/pull/2319))
- *(merge)* reconcile with origin/master 8fd6a0de1 ([#2319](https://github.com/DecapodLabs/decapod/pull/2319))
- *(governance)* refresh spec reviews after serde_json codegen dedup ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh managed manifest after serde dedup ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh SECURITY.md fingerprint after serde dedup ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh OPERATIONS.md fingerprint after serde dedup ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh INTERFACES.md fingerprint after serde dedup ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh ARCHITECTURE.md fingerprint after serde dedup ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh VALIDATION.md fingerprint after serde dedup ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh SEMANTICS.md fingerprint after serde dedup ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh specs README.md fingerprint after serde dedup ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh INTENT.md fingerprint after serde dedup ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* compute Tear evidence_bytes directly without extra Serialize codegen ([#2382](https://github.com/DecapodLabs/decapod/pull/2382))
- *(verification)* route qa verify lane JSON through Value to deduplicate serde codegen ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(governance)* refresh spec reviews after cfg_attr(test) binary trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh managed manifest after cfg_attr(test) trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh SECURITY.md fingerprint after cfg_attr(test) trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh OPERATIONS.md fingerprint after cfg_attr(test) trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh INTERFACES.md fingerprint after cfg_attr(test) trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh ARCHITECTURE.md fingerprint after cfg_attr(test) trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh VALIDATION.md fingerprint after cfg_attr(test) trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh SEMANTICS.md fingerprint after cfg_attr(test) trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh specs README.md fingerprint after cfg_attr(test) trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh INTENT.md fingerprint after cfg_attr(test) trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* scope test-only derives on VerifyLane*Params under cfg_attr(test) ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* scope test-only derives in deterministic_verification under cfg_attr(test) ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* scope test-only derives in anneal_pilot under cfg_attr(test) ([#2381](https://github.com/DecapodLabs/decapod/pull/2381))
- *(governance)* refresh spec reviews after second binary-size trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh managed manifest after second binary trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh SECURITY.md fingerprint after second binary trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh OPERATIONS.md fingerprint after second binary trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh INTERFACES.md fingerprint after second binary trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh ARCHITECTURE.md fingerprint after second binary trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh VALIDATION.md fingerprint after second binary trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh SEMANTICS.md fingerprint after second binary trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh specs README.md fingerprint after second binary trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh INTENT.md fingerprint after second binary trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* trim unused PartialEq derives on verification reports ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* trim unused PartialEq/Serialize derives in tear_pilot ([#2382](https://github.com/DecapodLabs/decapod/pull/2382))
- *(verification)* trim unused Serialize/PartialEq derives in anneal_pilot ([#2381](https://github.com/DecapodLabs/decapod/pull/2381))
- *(governance)* refresh spec reviews after binary-size trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh managed manifest after binary-size trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh SECURITY.md fingerprint after binary-size trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh OPERATIONS.md fingerprint after binary-size trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh INTERFACES.md fingerprint after binary-size trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh ARCHITECTURE.md fingerprint after binary-size trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh VALIDATION.md fingerprint after binary-size trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh SEMANTICS.md fingerprint after binary-size trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh specs README.md fingerprint after binary-size trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh INTENT.md fingerprint after binary-size trim ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* drop unused Deserialize derives on verification report structs ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* drop unused Deserialize derives on Tear output structs ([#2382](https://github.com/DecapodLabs/decapod/pull/2382))
- *(verification)* gate test-only Anneal fixtures and unused Deserialize derives ([#2381](https://github.com/DecapodLabs/decapod/pull/2381))
- *(governance)* refresh spec reviews after verify_tests hermetic CI fix ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh managed manifest after verify_tests fix ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh SECURITY.md fingerprint after verify_tests fix ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh OPERATIONS.md fingerprint after verify_tests fix ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh INTERFACES.md fingerprint after verify_tests fix ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh ARCHITECTURE.md fingerprint after verify_tests fix ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh VALIDATION.md fingerprint after verify_tests fix ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh SEMANTICS.md fingerprint after verify_tests fix ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh specs README.md fingerprint after verify_tests fix ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh INTENT.md fingerprint after verify_tests fix ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(governance)* record spec reviews, supported claim, and trajectory checks ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh managed manifest for unified #2380/#2381/#2382
- *(specs)* document unified verification lane anti-self-authorization and non-conflation ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* document unified verification lane and Anneal/Tear pilot operations ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* document unified verification lane CLI, RPC, and provider interfaces ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* document unified verification lane and Anneal/Tear bridges architecture ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh VALIDATION.md codebase attestation ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh SEMANTICS.md codebase attestation ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh specs README.md codebase attestation ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(specs)* refresh INTENT.md codebase attestation ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* port Anomaly Tear positive, fault-replay, and fail-closed controls ([#2382](https://github.com/DecapodLabs/decapod/pull/2382))
- *(verification)* add end-to-end CLI/RPC Anneal/Tear non-conflation and live replay tests ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(verification)* add unified Anneal, Tear, and common typed evidence applicability tests ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(decapod)* refresh managed Dockerfile pin to v0.185.0 ([#2380](https://github.com/DecapodLabs/decapod/pull/2380))
- *(governance)* initialize unified #2380/#2381/#2382 plan, claim, and trajectory
- *(govern)* refresh spec reviews after origin/master 5df85b0bb merge ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(managed)* pin Dockerfile.decapod to v0.183.0 ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(merge)* reconcile with origin/master 5df85b0bb ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(govern)* refresh spec reviews after origin/master 5df85b0bb merge ([#2319](https://github.com/DecapodLabs/decapod/pull/2319))
- *(managed)* pin Dockerfile.decapod to v0.183.0 ([#2319](https://github.com/DecapodLabs/decapod/pull/2319))
- *(merge)* reconcile with origin/master 5df85b0bb ([#2319](https://github.com/DecapodLabs/decapod/pull/2319))
- *(govern)* record #2247 trajectory, spec reviews, and final checkpoint
- *(specs)* update VALIDATION.md for #2247
- *(specs)* update SEMANTICS.md for #2247
- *(specs)* update SECURITY.md for #2247
- *(specs)* update README.md for #2247
- *(specs)* update OPERATIONS.md for #2247
- *(specs)* update INTERFACES.md for #2247
- *(specs)* update INTENT.md for #2247
- *(specs)* update ARCHITECTURE.md for #2247
- *(release)* refresh Dockerfile.decapod for v0.182.9 ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(specs)* update .manifest.json for #2247
- *(observe)* verify cold, warm, active-WAL, and fail-closed zero-write observe.* RPCs ([#2247](https://github.com/DecapodLabs/decapod/pull/2247))
- *(govern)* initialize #2247 governance journal and plan
- *(merge)* reconcile with master ffbd70317 ([#2319](https://github.com/DecapodLabs/decapod/pull/2319))
- Preserve the historical integration regression alongside accepted workspace fixtures
- Preserve historical integration material in VALIDATION.md
- Preserve historical integration material in OPERATIONS.md
- Integrate accepted workspace safeguards into historical Git retirement
- Refresh .manifest.json with released Decapod v0.182.8
- Refresh VALIDATION.md with released Decapod v0.182.8
- Refresh SEMANTICS.md with released Decapod v0.182.8
- Refresh SECURITY.md with released Decapod v0.182.8
- Refresh README.md with released Decapod v0.182.8
- Refresh OPERATIONS.md with released Decapod v0.182.8
- Refresh INTERFACES.md with released Decapod v0.182.8
- Refresh INTENT.md with released Decapod v0.182.8
- Refresh ARCHITECTURE.md with released Decapod v0.182.8
- Refresh Dockerfile.decapod with released Decapod v0.182.8
- Bind index recovery and Git context safeguards to the accepted release
- Document checkout-local Git inspection for reclamation
- Exercise reclamation with a redirected Git index
- Preserve workspaces when Git inspection is redirected
- Share the existing Git context check with reclamation
- Preserve the damaged-index regression alongside accepted workspace fixtures
- Preserve the standalone index recovery material in VALIDATION.md
- Preserve the standalone index recovery material in OPERATIONS.md
- Integrate accepted v0.182.8 into standalone index retirement
- Refresh .manifest.json against the accepted lifecycle ledger
- Refresh VALIDATION.md against the accepted lifecycle ledger
- Refresh SEMANTICS.md against the accepted lifecycle ledger
- Refresh SECURITY.md against the accepted lifecycle ledger
- Refresh README.md against the accepted lifecycle ledger
- Refresh OPERATIONS.md against the accepted lifecycle ledger
- Refresh INTERFACES.md against the accepted lifecycle ledger
- Refresh INTENT.md against the accepted lifecycle ledger
- Refresh ARCHITECTURE.md against the accepted lifecycle ledger
- Bind workspace proof to the accepted ledger checks
- Refresh .manifest.json against the accepted lifecycle ledger
- Refresh VALIDATION.md against the accepted lifecycle ledger
- Refresh SEMANTICS.md against the accepted lifecycle ledger
- Integrate accepted lifecycle ledger and capacity changes
- Refresh SECURITY.md against the accepted lifecycle ledger
- Refresh README.md against the accepted lifecycle ledger
- Refresh OPERATIONS.md against the accepted lifecycle ledger
- Refresh INTERFACES.md against the accepted lifecycle ledger
- Refresh INTENT.md against the accepted lifecycle ledger
- Refresh ARCHITECTURE.md against the accepted lifecycle ledger
- Bind workspace proof to the accepted ledger checks
- Integrate accepted lifecycle ledger and capacity changes
- Refresh .manifest.json against the accepted lifecycle ledger
- Refresh VALIDATION.md against the accepted lifecycle ledger
- Refresh SEMANTICS.md against the accepted lifecycle ledger
- Refresh SECURITY.md against the accepted lifecycle ledger
- Refresh README.md against the accepted lifecycle ledger
- Refresh OPERATIONS.md against the accepted lifecycle ledger
- Refresh INTERFACES.md against the accepted lifecycle ledger
- Refresh INTENT.md against the accepted lifecycle ledger
- Refresh ARCHITECTURE.md against the accepted lifecycle ledger
- Bind workspace proof to the accepted ledger checks
- Integrate accepted lifecycle ledger and capacity changes
- Refresh .manifest.json with the verified v0.182.5 controller
- Refresh .manifest.json with the verified v0.182.5 controller
- Refresh Dockerfile.decapod with the verified v0.182.5 controller
- Refresh Dockerfile.decapod with the verified v0.182.5 controller
- Refresh .manifest.json with the verified v0.182.5 controller
- Record the v0.182.5 workspace specification review
- Record the v0.182.5 workspace specification review
- Refresh Dockerfile.decapod with the verified v0.182.5 controller
- Record the v0.182.5 workspace specification review
- Refresh .manifest.json for Rust worker scratch custody
- Refresh VALIDATION.md for Rust worker scratch custody
- Refresh SEMANTICS.md for Rust worker scratch custody
- Refresh SECURITY.md for Rust worker scratch custody
- Refresh README.md for Rust worker scratch custody
- Refresh OPERATIONS.md for Rust worker scratch custody
- Refresh INTERFACES.md for Rust worker scratch custody
- Refresh INTENT.md for Rust worker scratch custody
- Refresh ARCHITECTURE.md for Rust worker scratch custody
- Record verified Rust worker scratch retirement
- Review workspace specifications against v0.182.5
- Review workspace specifications against v0.182.5
- Document Rust compiler scratch custody and retirement
- Bind worker scratch custody to the signed release base
- Refresh .manifest.json after the signed release baseline
- Integrate signed release metadata for Rust worker scratch validation
- Refresh VALIDATION.md after the signed release baseline
- Refresh .manifest.json after the signed release baseline
- Refresh SEMANTICS.md after the signed release baseline
- Refresh VALIDATION.md after the signed release baseline
- Refresh SECURITY.md after the signed release baseline
- Refresh SEMANTICS.md after the signed release baseline
- Refresh README.md after the signed release baseline
- Refresh SECURITY.md after the signed release baseline
- Refresh OPERATIONS.md after the signed release baseline
- Refresh README.md after the signed release baseline
- Refresh INTERFACES.md after the signed release baseline
- Refresh OPERATIONS.md after the signed release baseline
- Refresh INTENT.md after the signed release baseline
- Refresh INTERFACES.md after the signed release baseline
- Refresh ARCHITECTURE.md after the signed release baseline
- Refresh INTENT.md after the signed release baseline
- Bind existing workspace evidence to the signed release base
- Refresh ARCHITECTURE.md after the signed release baseline
- Bind existing workspace evidence to the signed release base
- Integrate signed v0.182.5 release metadata for workspace validation
- Integrate signed v0.182.5 release metadata for workspace validation
- Refresh .manifest.json for standalone index recovery
- Refresh VALIDATION.md for standalone index recovery
- Refresh SEMANTICS.md for standalone index recovery
- Refresh SECURITY.md for standalone index recovery
- Refresh README.md for standalone index recovery
- Refresh OPERATIONS.md for standalone index recovery
- Refresh INTERFACES.md for standalone index recovery
- Refresh INTENT.md for standalone index recovery
- Refresh ARCHITECTURE.md for standalone index recovery
- Record verified standalone index recovery
- Record the exact staged-delete overlap regression
- Route owned Rust compiler scratch through workspace reconciliation
- Document standalone index proof and retirement gates
- Record owned compiler scratch retirement scope
- Retain exact index proof before reclaiming reconstructable standalone clones
- Reproduce exact staged-delete overlap in owned standalone workspaces
- Record custody and exact-index recovery scope
- Refresh .manifest.json for historical workspace integration
- Refresh VALIDATION.md for historical workspace integration
- Refresh SEMANTICS.md for historical workspace integration
- Refresh SECURITY.md for historical workspace integration
- Refresh README.md for historical workspace integration
- Refresh OPERATIONS.md for historical workspace integration
- Refresh INTERFACES.md for historical workspace integration
- Refresh INTENT.md for historical workspace integration
- Refresh ARCHITECTURE.md for historical workspace integration
- Record verified standalone workspace integration
- Describe the standalone integration and preservation regression
- Document exact historical workspace integration evidence
- Verify exact historical PR integration across separate Git object stores
- Reproduce rebased standalone clone reclamation and preserve divergent content
- Record the historical workspace integration scope

## [0.185.0](https://github.com/DecapodLabs/decapod/compare/v0.184.1...v0.185.0) - 2026-12-11

### Added

- *(governance)* 3-way merge defect dispositions and dependent proofs ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(trajectory)* carry defect dispositions and dependent proof invalidation on TrajectoryArtifact ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(plan)* enforce phase contradiction guards and defect dispositions on GovernedPlan ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(obligation_ledger)* add owning-boundary defect reconciliation and dependent proof invalidation ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(core)* adjudicate accepted_repository_contract autonomously without human ceremony (#2294, #1949)
- *(core)* enforce dual-root Pass 1 base verifier execution and autonomous contract guidance (#2294, #1949)
- *(core)* add accepted-base verifier overlay to frozen execution snapshots (#2294, #1949)
- *(core)* implement monotonic Layer A and dual-root Layer B transition verification (#2294, #1949)

### Fixed

- *(test)* isolate validation_rules CI transition test from ambient GITHUB_BASE_REF (#2294, #1949)

### Other

- *(govern)* record post-merge canonical spec reviews after #2377
- reconcile origin/master ([#2377](https://github.com/DecapodLabs/decapod/pull/2377)) with checkpoint
- *(govern)* record spec reviews, trajectory, and final checkpoint
- *(specs)* refresh .decapod/managed/specs/VALIDATION.md attestation after CI base-ref test fix
- *(specs)* refresh .decapod/managed/specs/SEMANTICS.md attestation after CI base-ref test fix
- *(specs)* refresh .decapod/managed/specs/SECURITY.md attestation after CI base-ref test fix
- *(specs)* refresh .decapod/managed/specs/README.md attestation after CI base-ref test fix
- *(specs)* refresh .decapod/managed/specs/OPERATIONS.md attestation after CI base-ref test fix
- *(specs)* refresh .decapod/managed/specs/INTERFACES.md attestation after CI base-ref test fix
- *(specs)* refresh .decapod/managed/specs/INTENT.md attestation after CI base-ref test fix
- *(specs)* refresh .decapod/managed/specs/ARCHITECTURE.md attestation after CI base-ref test fix
- *(specs)* refresh .decapod/managed/.manifest.json attestation after CI base-ref test fix
- *(specs)* document pull-request CI base-ref isolation in VALIDATION.md (#2294, #1949)
- *(govern)* initialize plan and claim for CI base-ref test isolation
- *(govern)* record post-merge canonical spec reviews and checkpoint for #2146
- *(specs)* refresh VALIDATION.md after #2375 merge ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(specs)* refresh SEMANTICS.md after #2375 merge ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(specs)* refresh SECURITY.md after #2375 merge ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(specs)* refresh README.md after #2375 merge ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(specs)* refresh OPERATIONS.md after #2375 merge ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(specs)* refresh INTERFACES.md after #2375 merge ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(specs)* refresh INTENT.md after #2375 merge ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(specs)* refresh ARCHITECTURE.md after #2375 merge ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(specs)* refresh .manifest.json after #2375 merge ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- reconcile origin/master ([#2375](https://github.com/DecapodLabs/decapod/pull/2375)) into #2146 with checkpoint
- *(govern)* record #2146 spec reviews, claim evidence, trajectory, and final checkpoint
- *(specs)* refresh .manifest.json for #2146
- *(specs)* refresh VALIDATION.md codebase attestation for #2146
- *(specs)* refresh SEMANTICS.md codebase attestation for #2146
- *(specs)* refresh README.md codebase attestation for #2146
- *(specs)* refresh OPERATIONS.md codebase attestation for #2146
- *(specs)* refresh INTENT.md codebase attestation for #2146
- *(specs)* update SECURITY.md for custody guardrails and anti-stale-proof guarantees ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(specs)* update INTERFACES.md for boundary reconciliation and invalidation schemas ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(specs)* update ARCHITECTURE.md for boundary defect reconciliation and dependent proof invalidation ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(release)* refresh Dockerfile.decapod pin for v0.184.1 ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(obligation_ledger)* verify local/structural boundary reconciliation and dependent proof invalidation ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(plan)* verify contradictory phase recovery and plan defect dispositions ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(observability)* initialize defect_dispositions and dependent_proofs on trajectory fixture ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(validate)* initialize defect_dispositions and dependent_proofs on plan/trajectory fixtures ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(governance_artifacts)* initialize defect_dispositions and dependent_proofs on trajectory fixture ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(effective_grant)* initialize defect_dispositions on GovernedPlan fixture ([#2146](https://github.com/DecapodLabs/decapod/pull/2146))
- *(govern)* initialize #2146 governance journal, plan, and claim
- *(govern)* record final canonical spec reviews after v0.184.1 alignment (#2294, #1949)
- *(specs)* refresh .decapod/managed/specs/VALIDATION.md projection for v0.184.1 alignment
- *(specs)* refresh .decapod/managed/specs/SEMANTICS.md projection for v0.184.1 alignment
- *(specs)* refresh .decapod/managed/specs/SECURITY.md projection for v0.184.1 alignment
- *(specs)* refresh .decapod/managed/specs/README.md projection for v0.184.1 alignment
- *(specs)* refresh .decapod/managed/specs/OPERATIONS.md projection for v0.184.1 alignment
- *(specs)* refresh .decapod/managed/specs/INTERFACES.md projection for v0.184.1 alignment
- *(specs)* refresh .decapod/managed/specs/INTENT.md projection for v0.184.1 alignment
- *(specs)* refresh .decapod/managed/specs/ARCHITECTURE.md projection for v0.184.1 alignment
- *(specs)* refresh .decapod/managed/.manifest.json projection for v0.184.1 alignment
- *(entrypoints)* restore canonical v0.184.1 GEMINI.md template
- *(entrypoints)* restore canonical v0.184.1 CODEX.md template
- *(entrypoints)* restore canonical v0.184.1 CLAUDE.md template
- *(entrypoints)* restore canonical v0.184.1 AGENTS.md template
- *(assets)* restore canonical v0.184.1 entrypoint templates to keep manifest hashes invariant
- *(govern)* record canonical spec reviews after candidate manifest refresh (#2294, #1949)
- *(specs)* refresh .manifest.json with candidate binary template hashes (#2294, #1949)
- *(govern)* record canonical spec reviews after entrypoint regeneration (#2294, #1949)
- *(specs)* refresh .manifest.json after candidate entrypoint regeneration (#2294, #1949)
- *(entrypoints)* regenerate GEMINI.md from candidate template (#2294, #1949)
- *(entrypoints)* regenerate CODEX.md from candidate template (#2294, #1949)
- *(entrypoints)* regenerate CLAUDE.md from candidate template (#2294, #1949)
- *(entrypoints)* regenerate AGENTS.md from candidate template (#2294, #1949)
- *(govern)* record v0.184.1 spec reviews and final checkpoint (#2294, #1949)
- *(specs)* refresh .decapod/managed/.manifest.json attestation for Decapod v0.184.1
- *(release)* refresh .decapod/managed/Dockerfile.decapod for Decapod v0.184.1
- *(govern)* record plan, canonical spec reviews, claim, trajectory, and final checkpoint (#2294, #1949)
- *(specs)* refresh generated projection for VALIDATION.md (#2294, #1949)
- *(specs)* refresh generated projection for SEMANTICS.md (#2294, #1949)
- *(specs)* refresh generated projection for SECURITY.md (#2294, #1949)
- *(specs)* refresh generated projection for README.md (#2294, #1949)
- *(specs)* refresh generated projection for OPERATIONS.md (#2294, #1949)
- *(specs)* refresh generated projection for INTERFACES.md (#2294, #1949)
- *(specs)* refresh generated projection for INTENT.md (#2294, #1949)
- *(specs)* refresh generated projection for ARCHITECTURE.md (#2294, #1949)
- *(specs)* refresh generated projection for .manifest.json (#2294, #1949)
- *(validate)* verify Layer A CLI roundtrip and required=false rejection (#2294, #1949)
- *(readiness)* verify dual-root local verification and fail-closed weakening rejection (#2294, #1949)
- *(policy)* verify policy request CLI removal and autonomous guidance (#2294, #1949)
- *(core)* verify Layer A monotonicity and Layer B verifier closure (#2294, #1949)
- *(specs)* update OPERATIONS.md for autonomous contract remediation (#2294, #1949)
- *(specs)* update SECURITY.md preserving #2043 and #1776 fail-closed boundaries (#2294, #1949)
- *(specs)* update INTERFACES.md for removed policy request CLI and guidance (#2294, #1949)
- *(specs)* update ARCHITECTURE.md with Layer A and Layer B verification (#2294, #1949)
- *(specs)* update INTENT.md with Foundational Authority Model (#2294, #1949)
- *(agent)* document Foundational Authority Model in state-model (#2294, #1949)
- *(agent)* remove policy request ceremony from api-index (#2294, #1949)
- *(agent)* align config-schema docs with machine-adjudicated transitions (#2294, #1949)
- *(agent)* update error recovery for autonomous contract repair (#2294, #1949)
- *(agent)* document monotonic adjudication and dual-root verification (#2294, #1949)
- *(assets)* document Foundational Authority Model in agent entrypoint templates (#2294, #1949)
- *(core)* route contract transition diagnostics to autonomous repair guidance (#2294, #1949)
- *(core)* remove accepted_repository_contract_changed from authority refusal list (#2294, #1949)
- *(core)* classify accepted_repository_contract_changed for autonomous remediation (#2294, #1949)
- *(core)* route repository contract failures to autonomous repair recovery (#2294, #1949)
- *(core)* initialize dual_root_verification field in snapshot tests (#2294, #1949)
- *(core)* initialize dual_root_verification field in repository host tests (#2294, #1949)
- *(core)* remove WebAuthn v2 receipt verification from policy approval (#2294, #1949)
- *(policy)* remove PolicyCommand::Request WebAuthn ceremony CLI (#2294, #1949)
- *(core)* remove local_approval module export (#2294, #1949)
- *(govern)* initialize governance journal on origin/master for #2294 and #1949

## [0.184.1](https://github.com/DecapodLabs/decapod/compare/v0.184.0...v0.184.1) - 2026-12-11

### Fixed

- *(workspace)* scrub ambient Git overrides in readiness Git helpers ([#2356](https://github.com/DecapodLabs/decapod/pull/2356))
- *(history)* allow benign ambient harness GIT_CONFIG_* defaults ([#2356](https://github.com/DecapodLabs/decapod/pull/2356))

### Other

- *(govern)* refresh canonical spec reviews after v0.184.0 projections ([#2356](https://github.com/DecapodLabs/decapod/pull/2356))
- *(specs)* refresh .manifest.json pin for v0.184.0 ([#2356](https://github.com/DecapodLabs/decapod/pull/2356))
- *(release)* refresh Dockerfile.decapod pin for v0.184.0 ([#2356](https://github.com/DecapodLabs/decapod/pull/2356))
- *(govern)* record post-v0.184.0 canonical spec reviews for #2356
- reconcile origin/master (v0.184.0 #2355) into #2356 with checkpoint
- *(govern)* record post-merge canonical spec reviews for #2356
- reconcile origin/master ([#2348](https://github.com/DecapodLabs/decapod/pull/2348)) into #2356 with checkpoint
- *(govern)* record #2356 spec reviews, claim evidence, trajectory, and final checkpoint
- *(specs)* refresh VALIDATION.md for #2356
- *(specs)* refresh SEMANTICS.md for #2356
- *(specs)* refresh README.md for #2356
- *(specs)* refresh OPERATIONS.md for #2356
- *(specs)* refresh INTERFACES.md for #2356
- *(specs)* refresh INTENT.md for #2356
- *(specs)* update SECURITY.md for ambient Git config trust boundary ([#2356](https://github.com/DecapodLabs/decapod/pull/2356))
- *(specs)* update ARCHITECTURE.md for ambient Git config handling ([#2356](https://github.com/DecapodLabs/decapod/pull/2356))
- *(specs)* refresh .manifest.json for #2356
- *(validate)* verify safe ambient GIT_CONFIG_* passes and unsafe fails ([#2356](https://github.com/DecapodLabs/decapod/pull/2356))
- *(workspace)* verify ambient Git override scrubbing on readiness helpers ([#2356](https://github.com/DecapodLabs/decapod/pull/2356))
- *(govern)* initialize #2356 governance journal, plan, and claim

## [0.184.0](https://github.com/DecapodLabs/decapod/compare/v0.183.0...v0.184.0) - 2026-12-10

### Added

- *(cli)* add basic-trust decapod govern policy request command ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(validate)* re-verify consumed WebAuthn receipts and guide policy request ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(policy)* verify v2 WebAuthn ES256 receipts alongside v1 Ed25519 signers ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(core)* export local_approval module ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(policy)* add native local WebAuthn ES256 UV=1 approval ceremony ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))

### Fixed

- *(plan)* preserve StorageError on missing tasks table in ensure_execute_ready ([#2340](https://github.com/DecapodLabs/decapod/pull/2340))
- *(local)* return actionable contention from execution checks, grants, and claim readback ([#2340](https://github.com/DecapodLabs/decapod/pull/2340))

### Other

- *(govern)* record post-merge canonical spec reviews for #2294
- reconcile origin/master ([#2345](https://github.com/DecapodLabs/decapod/pull/2345)) into #2294 with checkpoint
- *(govern)* refresh canonical spec reviews after v0.183.0 projections
- *(govern)* refresh spec reviews after origin/master 5df85b0bb merge ([#2340](https://github.com/DecapodLabs/decapod/pull/2340))
- *(managed)* pin Dockerfile.decapod to v0.183.0 ([#2340](https://github.com/DecapodLabs/decapod/pull/2340))
- *(merge)* reconcile with origin/master 5df85b0bb ([#2340](https://github.com/DecapodLabs/decapod/pull/2340))
- *(specs)* refresh .manifest.json pin for v0.183.0
- *(release)* refresh Dockerfile.decapod pin for v0.183.0
- reconcile origin/master (v0.183.0) into #2294 with checkpoint
- reconcile origin/master ([#2347](https://github.com/DecapodLabs/decapod/pull/2347)) into #2294 with checkpoint
- *(governance)* record canonical spec reviews and checkpoint for #2294
- *(governance)* record trajectory and final checkpoint for #2294
- *(decapod)* pin managed Dockerfile to released Decapod v0.182.9 ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(specs)* refresh managed spec manifest for v0.182.9 ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(specs)* refresh VALIDATION.md attestation ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(specs)* refresh SEMANTICS.md attestation ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(specs)* refresh specs README.md attestation ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(specs)* refresh OPERATIONS.md attestation ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(specs)* document WebAuthn UV=1 and loopback CSRF security boundaries ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(specs)* document govern policy request and v2 receipt interfaces ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(specs)* document local WebAuthn ceremony architecture ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(specs)* document native local WebAuthn authorization intent ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(agent)* update RiskGate recovery guidance with decapod govern policy request ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(agent)* document native local WebAuthn policy request workflow ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(policy)* add WebAuthn UV=1 ceremony positive and negative-control tests ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(governance)* initialize approved plan, claim, and recovery for #2294

## [0.183.0](https://github.com/DecapodLabs/decapod/compare/v0.182.9...v0.183.0) - 2026-12-10

### Added

- *(proof)* record actor-attributed observed execution proof events in health ([#2193](https://github.com/DecapodLabs/decapod/pull/2193))

### Fixed

- *(health)* attribute autonomy assessments strictly to qualified actor-specific evidence ([#2193](https://github.com/DecapodLabs/decapod/pull/2193))

### Other

- *(govern)* record #2193 trajectory, spec reviews, and final checkpoint
- *(specs)* refresh VALIDATION.md for #2193
- *(specs)* refresh SEMANTICS.md for #2193
- *(specs)* refresh SECURITY.md for #2193
- *(specs)* refresh README.md for #2193
- *(specs)* update OPERATIONS.md for #2193
- *(specs)* update INTERFACES.md for #2193
- *(specs)* update INTENT.md for #2193
- *(specs)* update ARCHITECTURE.md for #2193
- *(release)* refresh Dockerfile.decapod for v0.182.9 ([#2193](https://github.com/DecapodLabs/decapod/pull/2193))
- *(specs)* update .manifest.json for #2193
- *(health)* verify actor-attributed autonomy isolation, revocation, expiry, and Cloud fail-closed ([#2193](https://github.com/DecapodLabs/decapod/pull/2193))
- *(govern)* initialize #2193 governance journal and plan

## [0.182.9](https://github.com/DecapodLabs/decapod/compare/v0.182.8...v0.182.9) - 2026-12-10

### Other

- Refresh .manifest.json with released Decapod v0.182.8
- Refresh VALIDATION.md with released Decapod v0.182.8
- Refresh SEMANTICS.md with released Decapod v0.182.8
- Refresh SECURITY.md with released Decapod v0.182.8
- Refresh README.md with released Decapod v0.182.8
- Refresh OPERATIONS.md with released Decapod v0.182.8
- Refresh INTERFACES.md with released Decapod v0.182.8
- Refresh INTENT.md with released Decapod v0.182.8
- Refresh ARCHITECTURE.md with released Decapod v0.182.8
- Refresh Dockerfile.decapod with released Decapod v0.182.8
- Review the host reserve against the accepted release
- Preserve the default host reserve operating contract
- Integrate accepted v0.182.8 into the host reserve candidate
- Refresh .manifest.json against the accepted lifecycle ledger
- Refresh VALIDATION.md against the accepted lifecycle ledger
- Refresh SEMANTICS.md against the accepted lifecycle ledger
- Refresh SECURITY.md against the accepted lifecycle ledger
- Refresh README.md against the accepted lifecycle ledger
- Refresh OPERATIONS.md against the accepted lifecycle ledger
- Refresh INTERFACES.md against the accepted lifecycle ledger
- Refresh INTENT.md against the accepted lifecycle ledger
- Refresh ARCHITECTURE.md against the accepted lifecycle ledger
- Bind workspace proof to the accepted ledger checks
- Integrate accepted lifecycle ledger and capacity changes
- Refresh .manifest.json with the verified v0.182.5 controller
- Refresh Dockerfile.decapod with the verified v0.182.5 controller
- Record the v0.182.5 workspace specification review
- Review workspace specifications against v0.182.5
- Refresh .manifest.json after the signed release baseline
- Refresh VALIDATION.md after the signed release baseline
- Refresh SEMANTICS.md after the signed release baseline
- Refresh SECURITY.md after the signed release baseline
- Refresh README.md after the signed release baseline
- Refresh OPERATIONS.md after the signed release baseline
- Refresh INTERFACES.md after the signed release baseline
- Refresh INTENT.md after the signed release baseline
- Refresh ARCHITECTURE.md after the signed release baseline
- Bind existing workspace evidence to the signed release base
- Integrate signed v0.182.5 release metadata for workspace validation
- Refresh .manifest.json for default workspace host reserve
- Refresh VALIDATION.md for default workspace host reserve
- Refresh SEMANTICS.md for default workspace host reserve
- Refresh SECURITY.md for default workspace host reserve
- Refresh README.md for default workspace host reserve
- Refresh OPERATIONS.md for default workspace host reserve
- Refresh INTERFACES.md for default workspace host reserve
- Refresh INTENT.md for default workspace host reserve
- Refresh ARCHITECTURE.md for default workspace host reserve
- Record tested default workspace host reserve
- Document the effective host reserve and committed policy authority
- Enforce a default reserve on the workspace filesystem
- Record the default host storage reserve scope

## [0.182.8](https://github.com/DecapodLabs/decapod/compare/v0.182.7...v0.182.8) - 2026-12-10

### Other

- Refresh .manifest.json for standalone Git history preservation
- Refresh VALIDATION.md for standalone Git history preservation
- Refresh SEMANTICS.md for standalone Git history preservation
- Refresh SECURITY.md for standalone Git history preservation
- Refresh README.md for standalone Git history preservation
- Refresh OPERATIONS.md for standalone Git history preservation
- Refresh INTERFACES.md for standalone Git history preservation
- Refresh INTENT.md for standalone Git history preservation
- Refresh ARCHITECTURE.md for standalone Git history preservation
- Refresh Dockerfile.decapod for standalone Git history preservation
- Record standalone Git history preservation verification
- Preserve standalone Git proof in VALIDATION.md
- Preserve standalone Git proof in OPERATIONS.md
- Preserve standalone Git proof in workspace_gc_storage_2034_2035.rs
- Integrate accepted bounded workspace reclamation
- Refresh .manifest.json against the accepted lifecycle ledger
- Refresh VALIDATION.md against the accepted lifecycle ledger
- Refresh SEMANTICS.md against the accepted lifecycle ledger
- Refresh SECURITY.md against the accepted lifecycle ledger
- Refresh README.md against the accepted lifecycle ledger
- Refresh OPERATIONS.md against the accepted lifecycle ledger
- Refresh INTERFACES.md against the accepted lifecycle ledger
- Refresh INTENT.md against the accepted lifecycle ledger
- Refresh ARCHITECTURE.md against the accepted lifecycle ledger
- Bind workspace proof to the accepted ledger checks
- Integrate accepted lifecycle ledger and capacity changes
- Refresh .manifest.json for standalone Git uniqueness
- Refresh VALIDATION.md for standalone Git uniqueness
- Refresh SEMANTICS.md for standalone Git uniqueness
- Refresh SECURITY.md for standalone Git uniqueness
- Refresh README.md for standalone Git uniqueness
- Refresh OPERATIONS.md for standalone Git uniqueness
- Refresh INTERFACES.md for standalone Git uniqueness
- Refresh INTENT.md for standalone Git uniqueness
- Refresh ARCHITECTURE.md for standalone Git uniqueness
- Refresh Dockerfile.decapod for standalone Git uniqueness
- Record verified standalone Git uniqueness
- Record ref and non-HEAD reflog preservation evidence
- Document standalone Git history retention gates
- Preserve private standalone refs and reflog history before reclamation
- Reproduce standalone retirement with unique Git references
- Record standalone Git history preservation scope

## [0.182.7](https://github.com/DecapodLabs/decapod/compare/v0.182.6...v0.182.7) - 2026-12-09

### Other

- Review GC projections with the published v0.182.6 controller
- Refresh .manifest.json with released Decapod v0.182.6
- Refresh Dockerfile.decapod with released Decapod v0.182.6
- Refresh .manifest.json against the accepted v0.182.6 release
- Refresh VALIDATION.md against the accepted v0.182.6 release
- Refresh SEMANTICS.md against the accepted v0.182.6 release
- Refresh SECURITY.md against the accepted v0.182.6 release
- Refresh README.md against the accepted v0.182.6 release
- Refresh OPERATIONS.md against the accepted v0.182.6 release
- Refresh INTERFACES.md against the accepted v0.182.6 release
- Refresh INTENT.md against the accepted v0.182.6 release
- Refresh ARCHITECTURE.md against the accepted v0.182.6 release
- Bind bounded workspace proof to the accepted release
- Integrate the accepted v0.182.6 release into bounded workspace reconciliation
- Refresh .manifest.json against the accepted lifecycle ledger
- Refresh VALIDATION.md against the accepted lifecycle ledger
- Refresh SEMANTICS.md against the accepted lifecycle ledger
- Refresh SECURITY.md against the accepted lifecycle ledger
- Refresh README.md against the accepted lifecycle ledger
- Refresh OPERATIONS.md against the accepted lifecycle ledger
- Refresh INTERFACES.md against the accepted lifecycle ledger
- Refresh INTENT.md against the accepted lifecycle ledger
- Refresh ARCHITECTURE.md against the accepted lifecycle ledger
- Bind the continuation proof to the accepted ledger changes
- Integrate the accepted lifecycle ledger checks into bounded workspace reconciliation
- Refresh .manifest.json for compact scan candidates
- Refresh VALIDATION.md for compact scan candidates
- Refresh SEMANTICS.md for compact scan candidates
- Refresh SECURITY.md for compact scan candidates
- Refresh README.md for compact scan candidates
- Refresh OPERATIONS.md for compact scan candidates
- Refresh INTERFACES.md for compact scan candidates
- Refresh INTENT.md for compact scan candidates
- Refresh ARCHITECTURE.md for compact scan candidates
- Review the compact bounded scan candidates
- Keep scratch records out of checkout candidate storage
- Refresh .manifest.json with the verified v0.182.5 controller
- Refresh Dockerfile.decapod with the verified v0.182.5 controller
- Record the v0.182.5 workspace specification review
- Review workspace specifications against v0.182.5
- Refresh .manifest.json after the signed release baseline
- Refresh VALIDATION.md after the signed release baseline
- Refresh SEMANTICS.md after the signed release baseline
- Refresh SECURITY.md after the signed release baseline
- Refresh README.md after the signed release baseline
- Refresh OPERATIONS.md after the signed release baseline
- Refresh INTERFACES.md after the signed release baseline
- Refresh INTENT.md after the signed release baseline
- Refresh ARCHITECTURE.md after the signed release baseline
- Bind existing workspace evidence to the signed release base
- Integrate signed v0.182.5 release metadata for workspace validation
- Refresh .manifest.json for bounded workspace reclamation
- Refresh VALIDATION.md for bounded workspace reclamation
- Refresh SEMANTICS.md for bounded workspace reclamation
- Refresh SECURITY.md for bounded workspace reclamation
- Refresh README.md for bounded workspace reclamation
- Refresh OPERATIONS.md for bounded workspace reclamation
- Refresh INTERFACES.md for bounded workspace reclamation
- Refresh INTENT.md for bounded workspace reclamation
- Refresh ARCHITECTURE.md for bounded workspace reclamation
- Record tested workspace scan continuation and inventory gates
- Preserve the mixed workspace convergence proof specification
- Bind the workspace continuation scope to accepted source
- Integrate the accepted release-workflow source for workspace validation
- Verify the durable receipt at the exact retired path
- Keep unattempted scratch in bounded GC remaining counts
- Document the mixed-inventory and Cloud failure regression
- Document automatic workspace reclamation continuation
- Exercise ordinary GC convergence and fail-closed Cloud inventory
- Resume bounded GC across scratch and workspace candidates
- Refuse workspace GC when the lifecycle inventory is unreadable
- Record the bounded workspace reclamation scope

## [0.182.6](https://github.com/DecapodLabs/decapod/compare/v0.182.5...v0.182.6) - 2026-12-09

### Other

- Refresh .manifest.json with the verified v0.182.5 controller
- Refresh Dockerfile.decapod with the verified v0.182.5 controller
- Record the v0.182.5 workspace specification review
- Review workspace specifications against v0.182.5
- Refresh .manifest.json after the signed release baseline
- Refresh VALIDATION.md after the signed release baseline
- Refresh SEMANTICS.md after the signed release baseline
- Refresh SECURITY.md after the signed release baseline
- Refresh README.md after the signed release baseline
- Refresh OPERATIONS.md after the signed release baseline
- Refresh INTERFACES.md after the signed release baseline
- Refresh INTENT.md after the signed release baseline
- Refresh ARCHITECTURE.md after the signed release baseline
- Bind existing workspace evidence to the signed release base
- Integrate signed v0.182.5 release metadata for workspace validation
- Refresh .manifest.json for authoritative workspace inventory
- Refresh VALIDATION.md for authoritative workspace inventory
- Refresh SEMANTICS.md for authoritative workspace inventory
- Refresh SECURITY.md for authoritative workspace inventory
- Refresh README.md for authoritative workspace inventory
- Refresh OPERATIONS.md for authoritative workspace inventory
- Refresh INTERFACES.md for authoritative workspace inventory
- Refresh INTENT.md for authoritative workspace inventory
- Refresh ARCHITECTURE.md for authoritative workspace inventory
- Record verified authoritative workspace inventory
- Document the lifecycle inventory boundary in capacity decisions
- Fail closed when workspace capacity cannot read authoritative inventory
- Fail closed when workspace storage cannot read authoritative inventory
- Fail closed when workspace ledger cannot read authoritative inventory
- Bind lifecycle inventory scope to accepted source
- Integrate accepted source for authoritative lifecycle inventory
- Record authoritative workspace inventory scope

## [0.182.5](https://github.com/DecapodLabs/decapod/compare/v0.182.4...v0.182.5) - 2026-12-09

### Other

- Refresh .manifest.json for qualified release lanes
- Refresh VALIDATION.md for qualified release lanes
- Refresh SEMANTICS.md for qualified release lanes
- Refresh SECURITY.md for qualified release lanes
- Refresh README.md for qualified release lanes
- Refresh OPERATIONS.md for qualified release lanes
- Refresh INTERFACES.md for qualified release lanes
- Refresh INTENT.md for qualified release lanes
- Refresh ARCHITECTURE.md for qualified release lanes
- Refresh Dockerfile.decapod for qualified release lanes
- Record release fixture qualification and ownership evidence
- Document paired workflow inputs in release validation
- Document independent archive retries and image delivery
- Pin the measured split workflow and fixture inventory
- Bind the qualified workflow pair to the released baseline
- Integrate signed release v0.182.4 for workflow qualification
- Declare the image workflow in Bazel release policy fixtures
- Mirror the complete release workflow pair in validation fixtures
- Verify the image inventory and source proof requirements
- Verify release policy in the owning workflows
- Cover exact and incomplete release workflow pairs
- Recognize the reviewed image lane during initialization
- Verify unchanged release workflow preparation results
- Share exact release workflow pair validation
- Publish images through an independent tag workflow
- Separate container images from native release archives
- Record hosted release fixture gaps and qualification scope

## [0.182.4](https://github.com/DecapodLabs/decapod/compare/v0.182.3...v0.182.4) - 2026-12-09

### Other

- Record current-content-bound Living Spec reviews for supervisory re-entry (#2053/#2054/#2277)
- Refresh .manifest.json for signed v0.182.3
- Refresh Dockerfile.decapod pin for signed v0.182.3
- Refresh .manifest.json for supervisory re-entry (#2053/#2054) and #2277 Phase 2
- Refresh VALIDATION.md generated projection for supervisory re-entry workstream
- Refresh SEMANTICS.md generated projection for supervisory re-entry workstream
- Refresh SECURITY.md generated projection for supervisory re-entry workstream
- Refresh specs README.md generated projection for supervisory re-entry workstream
- Refresh OPERATIONS.md generated projection for supervisory re-entry workstream
- Update Living Spec INTERFACES.md for observe.supervisory CLI/RPC and logical contract
- Update Living Spec ARCHITECTURE.md for supervisory re-entry projection and Phase 2 catalog
- Update Living Spec INTENT.md for supervisory re-entry (#2053/#2054) and #2277 Phase 2
- Add adversarial supervisory re-entry, P0 hygiene, and anti-fabrication tests (#2053, #2054)
- Verify #2277 Phase 2 read_side_observation_operations parity in datastore_contract tests
- Reconcile #2277 Phase 2 read-side observation operations and observe.supervisory in logical_contract_v1.json
- Wire observe.supervisory CLI and read-only RPC allowlists in decapod lib
- Add decapod observe supervisory CLI subcommand (#2053, #2054)
- Register observe.supervisory read-only metadata in interop RPC_OPS
- Register observe.supervisory capability metadata in static RPC capabilities
- Register observe.supervisory in read-only observability RPC and HTTP dispatcher
- Export supervisory re-entry projection module and human renderer
- Add strictly read-only supervisory re-entry delta and P0-hygienic human dependency projection (#2053, #2054)
- Expose pub(crate) read-only SQLite connector in observability snapshot
- Record supervisory re-entry (#2053/#2054) and #2277 Phase 2 governance plan, claims, and trajectory

## [0.182.3](https://github.com/DecapodLabs/decapod/compare/v0.182.2...v0.182.3) - 2026-12-09

### Other

- Refresh .manifest.json for targeted initialization on signed v0.182.2
- Refresh VALIDATION.md for targeted initialization on signed v0.182.2
- Refresh SEMANTICS.md for targeted initialization on signed v0.182.2
- Refresh SECURITY.md for targeted initialization on signed v0.182.2
- Refresh README.md for targeted initialization on signed v0.182.2
- Refresh OPERATIONS.md for targeted initialization on signed v0.182.2
- Refresh INTERFACES.md for targeted initialization on signed v0.182.2
- Refresh INTENT.md for targeted initialization on signed v0.182.2
- Refresh ARCHITECTURE.md for targeted initialization on signed v0.182.2
- Refresh Dockerfile.decapod for targeted initialization on signed v0.182.2
- Record verified targeted initialization evidence
- Restore the reviewed targeted initialization specification
- Record current-base review for targeted entrypoint initialization
- Integrate signed master for targeted initialization on signed v0.182.2
- Refresh .manifest.json for targeted initialization on signed v0.182.1
- Refresh VALIDATION.md for targeted initialization on signed v0.182.1
- Refresh SEMANTICS.md for targeted initialization on signed v0.182.1
- Refresh SECURITY.md for targeted initialization on signed v0.182.1
- Refresh README.md for targeted initialization on signed v0.182.1
- Refresh OPERATIONS.md for targeted initialization on signed v0.182.1
- Refresh INTERFACES.md for targeted initialization on signed v0.182.1
- Refresh INTENT.md for targeted initialization on signed v0.182.1
- Refresh ARCHITECTURE.md for targeted initialization on signed v0.182.1
- Refresh Dockerfile.decapod for targeted initialization on signed v0.182.1
- Record verified targeted initialization evidence
- Restore the reviewed targeted initialization specification
- Record current-base review for targeted entrypoint initialization
- Integrate signed master for targeted initialization on signed v0.182.1
- Refresh .manifest.json after the signed TOML materiality release
- Refresh VALIDATION.md after the signed TOML materiality release
- Refresh SEMANTICS.md after the signed TOML materiality release
- Refresh SECURITY.md after the signed TOML materiality release
- Refresh README.md after the signed TOML materiality release
- Refresh OPERATIONS.md after the signed TOML materiality release
- Refresh INTERFACES.md after the signed TOML materiality release
- Refresh INTENT.md after the signed TOML materiality release
- Refresh ARCHITECTURE.md after the signed TOML materiality release
- Refresh Dockerfile.decapod after the signed TOML materiality release
- Record verified targeted initialization evidence
- Restore the reviewed targeted initialization specification
- Record current-base review for targeted entrypoint initialization
- Integrate signed master after the signed TOML materiality release
- Refresh .manifest.json for targeted init
- Refresh VALIDATION.md for targeted init
- Refresh SEMANTICS.md for targeted init
- Refresh SECURITY.md for targeted init
- Refresh README.md for targeted init
- Refresh OPERATIONS.md for targeted init
- Refresh INTERFACES.md for targeted init
- Refresh INTENT.md for targeted init
- Refresh ARCHITECTURE.md for targeted init
- Refresh Dockerfile.decapod for targeted init
- Record verified targeted init evidence
- Document targeted agent entrypoint adoption
- Format the targeted init regression
- Format the targeted init selection block
- Test targeted and all-entrypoint backup behavior
- Limit entrypoint backups to targeted init selection
- Record scoped targeted init repair

## [0.182.2](https://github.com/DecapodLabs/decapod/compare/v0.182.1...v0.182.2) - 2026-12-09

### Other

- Refresh .manifest.json after the release validation update
- Record the material validation spec review
- Document the reviewed release workflow pair
- Record the release workflow validation documentation requirement
- Refresh .manifest.json for paired release workflow proof
- Refresh VALIDATION.md for paired release workflow proof
- Refresh SEMANTICS.md for paired release workflow proof
- Refresh SECURITY.md for paired release workflow proof
- Refresh README.md for paired release workflow proof
- Refresh OPERATIONS.md for paired release workflow proof
- Refresh INTERFACES.md for paired release workflow proof
- Refresh INTENT.md for paired release workflow proof
- Refresh ARCHITECTURE.md for paired release workflow proof
- Refresh Dockerfile.decapod for paired release workflow proof
- Record v0.182.1 paired release workflow proof evidence
- Integrate signed v0.182.1 into the paired release workflow controller candidate
- Refresh .manifest.json for paired release workflow proof
- Refresh VALIDATION.md for paired release workflow proof
- Refresh SEMANTICS.md for paired release workflow proof
- Refresh SECURITY.md for paired release workflow proof
- Refresh README.md for paired release workflow proof
- Refresh OPERATIONS.md for paired release workflow proof
- Refresh INTERFACES.md for paired release workflow proof
- Refresh INTENT.md for paired release workflow proof
- Refresh ARCHITECTURE.md for paired release workflow proof
- Refresh Dockerfile.decapod for paired release workflow proof
- Record source proof review for the release workflow pair
- Record passing paired release workflow controller tests
- Document the paired workflow transition and source proof limits
- Verify the reviewed release workflow pair preserves source proof
- Authorize the exact paired native archive and image workflows
- Record the reviewed release workflow pair qualification plan

## [0.182.1](https://github.com/DecapodLabs/decapod/compare/v0.182.0...v0.182.1) - 2026-12-08

### Other

- Refresh .manifest.json for Local validation scope
- Refresh VALIDATION.md for Local validation scope
- Refresh SEMANTICS.md for Local validation scope
- Refresh SECURITY.md for Local validation scope
- Refresh README.md for Local validation scope
- Refresh OPERATIONS.md for Local validation scope
- Refresh INTERFACES.md for Local validation scope
- Refresh INTENT.md for Local validation scope
- Refresh ARCHITECTURE.md for Local validation scope
- Refresh Dockerfile.decapod for Local validation scope
- Record v0.182.0 Local validation scope evidence
- Preserve native Local readiness scope documentation
- Integrate signed v0.182.0 into the Local RPC scope candidate
- Refresh .manifest.json for Local validation scope
- Refresh VALIDATION.md for Local validation scope
- Refresh SEMANTICS.md for Local validation scope
- Refresh SECURITY.md for Local validation scope
- Refresh README.md for Local validation scope
- Refresh OPERATIONS.md for Local validation scope
- Refresh INTERFACES.md for Local validation scope
- Refresh INTENT.md for Local validation scope
- Refresh ARCHITECTURE.md for Local validation scope
- Refresh Dockerfile.decapod for Local validation scope
- Record v0.181.12 Local validation scope evidence
- Preserve native Local readiness scope documentation
- Integrate signed v0.181.12 into the Local RPC scope candidate
- Refresh .manifest.json for v0.181.9
- Refresh VALIDATION.md for v0.181.9
- Refresh SEMANTICS.md for v0.181.9
- Refresh SECURITY.md for v0.181.9
- Refresh README.md for v0.181.9
- Refresh OPERATIONS.md for v0.181.9
- Refresh INTERFACES.md for v0.181.9
- Refresh INTENT.md for v0.181.9
- Refresh ARCHITECTURE.md for v0.181.9
- Refresh Dockerfile.decapod for v0.181.9
- Record verified native Local scope parity and specification review
- Document successful Local validation RPC scope
- Cover Local CLI and validate.run scope parity ([#2300](https://github.com/DecapodLabs/decapod/pull/2300))
- Report the proven Local scope in validate.run ([#2300](https://github.com/DecapodLabs/decapod/pull/2300))
- Record approved native Local validation scope plan

## [0.182.0](https://github.com/DecapodLabs/decapod/compare/v0.181.13...v0.182.0) - 2026-12-08

### Added

- *(policy)* qualify pure candidate self-version bumps in Cargo and Node manifests ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(policy)* add basic-trust govern policy consume with 5-way separation and remove operator CLI hints ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(policy)* verify Ed25519, GitHub PR, and Cloud live-decision transition receipts ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(events)* index policy_transition subjects for consumed transition receipts ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))

### Fixed

- *(session)* deny automatic session acquisition for privileged or reserved identities ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(validation)* set agent ownership on human authorization guidance ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(recovery)* route human authority recovery to policy.transition.consume_receipt ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(validation)* emit proof_relevant_changed_paths diagnostics and remove operator CLI steps ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(readiness)* fix verification-source false positives, base-only non_verification_paths, and consumed receipts (#1949, #2294)

### Other

- Refresh .manifest.json after the interoperability test correction
- Refresh VALIDATION.md after the interoperability test correction
- Refresh SEMANTICS.md after the interoperability test correction
- Refresh SECURITY.md after the interoperability test correction
- Refresh README.md after the interoperability test correction
- Refresh OPERATIONS.md after the interoperability test correction
- Refresh INTERFACES.md after the interoperability test correction
- Refresh INTENT.md after the interoperability test correction
- Refresh ARCHITECTURE.md after the interoperability test correction
- Record typed interoperability refusal evidence
- Test awareness refusal with an authenticated unwarmed actor
- Record the hosted interoperability fixture regression
- Refresh .manifest.json for the authorization candidate
- Refresh VALIDATION.md for the authorization candidate
- Refresh SEMANTICS.md for the authorization candidate
- Refresh SECURITY.md for the authorization candidate
- Refresh README.md for the authorization candidate
- Refresh OPERATIONS.md for the authorization candidate
- Refresh INTERFACES.md for the authorization candidate
- Refresh INTENT.md for the authorization candidate
- Refresh ARCHITECTURE.md for the authorization candidate
- Refresh Dockerfile.decapod for the authorization candidate
- Record the authorization proof and living-spec reviews
- Preserve the authorization contract in SECURITY
- Preserve the authorization contract in INTERFACES
- Preserve the authorization contract in INTENT
- Preserve the authorization contract in ARCHITECTURE
- Reconcile the authorization candidate source inventory
- Integrate the signed v0.181.13 base into the authorization PR
- Verify bootstrap and existing-session compatibility under trust checks
- Allow ordinary bootstrap before agent registry initialization
- Authenticate valid sessions before consulting issuance policy
- Record the hosted session compatibility regression
- Refresh .manifest.json for the authorization candidate
- Refresh VALIDATION.md for the authorization candidate
- Refresh SEMANTICS.md for the authorization candidate
- Refresh SECURITY.md for the authorization candidate
- Refresh README.md for the authorization candidate
- Refresh OPERATIONS.md for the authorization candidate
- Refresh INTERFACES.md for the authorization candidate
- Refresh INTENT.md for the authorization candidate
- Refresh ARCHITECTURE.md for the authorization candidate
- Refresh Dockerfile.decapod for the authorization candidate
- Record the authorization proof and living-spec reviews
- Preserve the authorization contract in SECURITY
- Preserve the authorization contract in INTERFACES
- Preserve the authorization contract in INTENT
- Preserve the authorization contract in ARCHITECTURE
- Reconcile the authorization candidate source inventory
- Integrate the signed v0.181.12 base into the authorization PR
- Document authenticated live review verification
- Document authenticated live review verification
- Recheck live decision receipts at transition validation
- Keep verified receipt persistence behind agent admission
- Bind GitHub decisions to independent live reviewer evidence
- Record the independent live review verification boundary
- Verify automatic sessions refuse an unavailable policy datastore
- Require trustworthy classification before automatic session issuance
- Record the scoped session trust recovery plan
- *(governance)* record final v0.181.10 living-spec reviews and checkpoint (#1949, #2294)
- *(managed)* refresh VALIDATION.md projection for v0.181.10 ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh SEMANTICS.md projection for v0.181.10 ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh SECURITY.md projection for v0.181.10 ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh README.md projection for v0.181.10 ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh OPERATIONS.md projection for v0.181.10 ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh INTERFACES.md projection for v0.181.10 ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh INTENT.md projection for v0.181.10 ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh ARCHITECTURE.md projection for v0.181.10 ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh Dockerfile.decapod projection for v0.181.10 ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh .manifest.json projection for v0.181.10 ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(proof)* reconcile reviewed_sources_digest for v0.181.10 + profile.dev opt-level=1 ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(merge)* integrate origin/master 780d43142 (v0.181.10)
- *(governance)* record final living-spec reviews and checkpoint after PR #2295 merge (#1949, #2294)
- *(managed)* refresh VALIDATION.md after PR #2295 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh SEMANTICS.md after PR #2295 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh SECURITY.md after PR #2295 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh README.md after PR #2295 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh OPERATIONS.md after PR #2295 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh INTERFACES.md after PR #2295 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh INTENT.md after PR #2295 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh ARCHITECTURE.md after PR #2295 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh .manifest.json after PR #2295 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(merge)* integrate origin/master 3881321c7 (PR #2295 / #2277)
- *(governance)* record final living-spec reviews and checkpoint after inventory reconciliation (#1949, #2294)
- *(proof)* reconcile reviewed_sources_digest after .cargo/config.toml profile.dev opt-level=1 update ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(governance)* record final living-spec reviews and checkpoint after profile.dev update (#1949, #2294)
- *(build)* use opt-level=1 in profile.dev to keep standalone-validation decapod binary under 128 MiB custody bound ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(governance)* record final v0.181.9 living-spec reviews and checkpoint (#1949, #2294)
- *(managed)* refresh Dockerfile.decapod projection for v0.181.9 ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh .manifest.json projection for v0.181.9 ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(governance)* record final living-spec reviews and checkpoint after v0.181.9 merge (#1949, #2294)
- *(managed)* refresh VALIDATION.md after v0.181.9 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh SEMANTICS.md after v0.181.9 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh SECURITY.md after v0.181.9 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh README.md after v0.181.9 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh OPERATIONS.md after v0.181.9 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh INTERFACES.md after v0.181.9 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh INTENT.md after v0.181.9 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh ARCHITECTURE.md after v0.181.9 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh .manifest.json after v0.181.9 merge ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(merge)* integrate origin/master 1cdac9aa5 (v0.181.9)
- *(specs)* document candidate self-version bump qualification in ARCHITECTURE.md ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(readiness)* assert agent-executed receipt consumption without raw env var prompts ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(cli)* acquire explicit operator session before core-trust riskmap init ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(todo)* pass explicit session passwords for verified-trust CLI callers ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(policy)* verify embedded agent docs via CLI and Bazel runfiles resolution ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(policy)* cover pure self-version bump qualification and fail-closed mutations ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(managed)* refresh .decapod/managed/Dockerfile.decapod projection for v0.181.8
- *(specs)* refresh .decapod/managed/specs/VALIDATION.md projection for v0.181.8
- *(specs)* refresh .decapod/managed/specs/SEMANTICS.md projection for v0.181.8
- *(specs)* refresh .decapod/managed/specs/SECURITY.md projection for v0.181.8
- *(specs)* refresh .decapod/managed/specs/README.md projection for v0.181.8
- *(specs)* refresh .decapod/managed/specs/OPERATIONS.md projection for v0.181.8
- *(specs)* refresh .decapod/managed/specs/INTERFACES.md projection for v0.181.8
- *(specs)* refresh .decapod/managed/specs/INTENT.md projection for v0.181.8
- *(specs)* refresh .decapod/managed/specs/ARCHITECTURE.md projection for v0.181.8
- *(specs)* record spec reviews and refresh .decapod/managed/.manifest.json for v0.181.8
- *(merge)* integrate origin/master v0.181.8 into #1949/#2294 branch
- *(managed)* refresh specs .manifest.json for v0.181.7
- *(managed)* refresh managed Dockerfile.decapod pin for v0.181.7
- *(specs)* refresh VALIDATION.md release projection for v0.181.7
- *(specs)* refresh SEMANTICS.md release projection for v0.181.7
- *(specs)* refresh specs README.md release projection for v0.181.7
- *(specs)* refresh OPERATIONS.md release projection for v0.181.7
- *(specs)* update SECURITY.md for 5-way separation and privileged session guard ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(specs)* update INTERFACES.md for govern policy consume and non_verification_paths ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(specs)* update ARCHITECTURE.md for #1949/#2294 classification and receipt consumption
- *(specs)* update INTENT.md for #1949/#2294 agent-executed receipt model
- *(workunit_verified_proof)* initialize non_verification_paths on RepositoryContract fixture ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(validate_termination)* initialize non_verification_paths on RepositoryContract fixture ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(validate_ergonomics)* initialize non_verification_paths on RepositoryContract fixture ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(plan_governance)* initialize non_verification_paths on RepositoryContract fixture ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(lib_init_prompt)* initialize non_verification_paths on RepositoryContract fixture ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(recovery_workflows)* initialize non_verification_paths on RepositoryContract fixture ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(policy_self_auth)* initialize non_verification_paths on RepositoryContract fixtures ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(lease_fencing)* initialize non_verification_paths on RepositoryContract fixture ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(headless_forge)* initialize non_verification_paths on RepositoryContract fixture ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(gate_skip_override)* initialize non_verification_paths on RepositoryContract fixture ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(external_workspace)* initialize non_verification_paths on RepositoryContract fixture ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(exact_candidate)* initialize non_verification_paths on RepositoryContract fixture ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(concurrent_worktree)* initialize non_verification_paths on RepositoryContract fixture ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(consumer_readiness)* initialize non_verification_paths on RepositoryContract fixture ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(cloud_workspace)* initialize non_verification_paths on RepositoryContract fixture ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(publication_admission)* initialize non_verification_paths on RepositoryContract fixture ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(crash_consistency)* explicitly acquire operator session in broker repair CLI fixtures ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(policy)* add basic-trust receipt consumption, 5-way separation, and privileged session auto-acquire denial tests ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(repository_profile)* add Bible Within Reach false-positive and base-only non_verification_paths tests (#1949, #2294)
- *(book)* replace DECAPOD_AGENT_ID=operator guidance with pre-established sessions and receipt consumption ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(agent)* replace operator CLI instructions with receipt consumption recovery ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(agent)* sync config-schema with agent-executed policy receipt model ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))
- *(agent)* document agent-executed receipt consumption and non_verification_paths (#1949, #2294)
- *(repository_host)* initialize non_verification_paths in host contract fixtures ([#2294](https://github.com/DecapodLabs/decapod/pull/2294))

## [0.181.13](https://github.com/DecapodLabs/decapod/compare/v0.181.12...v0.181.13) - 2026-12-08

### Other

- Refresh .manifest.json for the v0.181.12 inventory validation
- Refresh VALIDATION.md for the v0.181.12 inventory validation
- Refresh SEMANTICS.md for the v0.181.12 inventory validation
- Refresh SECURITY.md for the v0.181.12 inventory validation
- Refresh README.md for the v0.181.12 inventory validation
- Refresh OPERATIONS.md for the v0.181.12 inventory validation
- Refresh INTERFACES.md for the v0.181.12 inventory validation
- Refresh INTENT.md for the v0.181.12 inventory validation
- Refresh ARCHITECTURE.md for the v0.181.12 inventory validation
- Refresh Dockerfile.decapod for the v0.181.12 inventory validation
- Record the 16 datastore conformance results
- Document independence of qualification and package versions
- Keep historical datastore qualification across package versions
- Record the datastore test scope on the signed release
- Integrate signed v0.181.12 source and release
- Refresh .manifest.json for the v0.181.11 inventory validation
- Refresh VALIDATION.md for the v0.181.11 inventory validation
- Refresh SEMANTICS.md for the v0.181.11 inventory validation
- Refresh SECURITY.md for the v0.181.11 inventory validation
- Refresh README.md for the v0.181.11 inventory validation
- Refresh OPERATIONS.md for the v0.181.11 inventory validation
- Refresh INTERFACES.md for the v0.181.11 inventory validation
- Refresh INTENT.md for the v0.181.11 inventory validation
- Refresh ARCHITECTURE.md for the v0.181.11 inventory validation
- Refresh Dockerfile.decapod for the v0.181.11 inventory validation
- Record the 16 datastore conformance results
- Document independence of qualification and package versions
- Keep historical datastore qualification across package versions
- Record the datastore test scope on the signed release
- Integrate signed v0.181.11 source and release
- Refresh .manifest.json for v0.181.10
- Refresh VALIDATION.md for v0.181.10
- Refresh SEMANTICS.md for v0.181.10
- Refresh SECURITY.md for v0.181.10
- Refresh README.md for v0.181.10
- Refresh OPERATIONS.md for v0.181.10
- Refresh INTERFACES.md for v0.181.10
- Refresh INTENT.md for v0.181.10
- Refresh ARCHITECTURE.md for v0.181.10
- Refresh Dockerfile.decapod for v0.181.10
- Record proven datastore qualification through a version bump
- Integrate signed v0.181.10 release metadata
- Document the datastore inventory qualification identity
- Verify the historical datastore inventory qualification tuple ([#2301](https://github.com/DecapodLabs/decapod/pull/2301))
- Record approved datastore inventory version compatibility plan

## [0.181.12](https://github.com/DecapodLabs/decapod/compare/v0.181.11...v0.181.12) - 2026-12-08

### Other

- Refresh .manifest.json for custody upload verification
- Refresh VALIDATION.md for custody upload verification
- Refresh SEMANTICS.md for custody upload verification
- Refresh SECURITY.md for custody upload verification
- Refresh README.md for custody upload verification
- Refresh OPERATIONS.md for custody upload verification
- Refresh INTERFACES.md for custody upload verification
- Refresh INTENT.md for custody upload verification
- Refresh ARCHITECTURE.md for custody upload verification
- Refresh Dockerfile.decapod for custody upload verification
- Record reviewed GitHub custody recovery on v0.181.11
- Integrate signed v0.181.11 release metadata
- Record tested GitHub custody upload recheck evidence
- Keep the full inventory contract on GitHub discovery
- Document recovery for incomplete GitHub custody upload metadata
- Require confirmed GitHub custody upload evidence before archive import
- Confirm incomplete custody uploads in exact GitHub attempt jobs
- Record the GitHub custody upload verification plan

## [0.181.11](https://github.com/DecapodLabs/decapod/compare/v0.181.10...v0.181.11) - 2026-12-08

### Other

- Refresh .manifest.json after the released datastore qualification
- Refresh VALIDATION.md after the released datastore qualification
- Refresh SEMANTICS.md after the released datastore qualification
- Refresh SECURITY.md after the released datastore qualification
- Refresh README.md after the released datastore qualification
- Refresh OPERATIONS.md after the released datastore qualification
- Refresh INTERFACES.md after the released datastore qualification
- Refresh INTENT.md after the released datastore qualification
- Refresh ARCHITECTURE.md after the released datastore qualification
- Refresh Dockerfile.decapod after the released datastore qualification
- Record verified GitHub metadata recovery evidence
- Document the bounded GitHub metadata retry
- Retry bounded GitHub workflow and run metadata reads
- Record current-base review for GitHub metadata recovery
- Integrate the released datastore qualification
- Refresh .manifest.json after the released actor isolation fix
- Refresh VALIDATION.md after the released actor isolation fix
- Refresh SEMANTICS.md after the released actor isolation fix
- Refresh SECURITY.md after the released actor isolation fix
- Refresh README.md after the released actor isolation fix
- Refresh OPERATIONS.md after the released actor isolation fix
- Refresh INTERFACES.md after the released actor isolation fix
- Refresh INTENT.md after the released actor isolation fix
- Refresh ARCHITECTURE.md after the released actor isolation fix
- Refresh Dockerfile.decapod after the released actor isolation fix
- Record verified GitHub metadata recovery evidence
- Document the bounded GitHub metadata retry
- Retry bounded GitHub workflow and run metadata reads
- Record current-base review for GitHub metadata recovery
- Integrate the released actor isolation fix
- Refresh .manifest.json after the released provider fixture fix
- Refresh VALIDATION.md after the released provider fixture fix
- Refresh SEMANTICS.md after the released provider fixture fix
- Refresh SECURITY.md after the released provider fixture fix
- Refresh README.md after the released provider fixture fix
- Refresh OPERATIONS.md after the released provider fixture fix
- Refresh INTERFACES.md after the released provider fixture fix
- Refresh INTENT.md after the released provider fixture fix
- Refresh ARCHITECTURE.md after the released provider fixture fix
- Refresh Dockerfile.decapod after the released provider fixture fix
- Record verified GitHub metadata recovery evidence
- Document the bounded GitHub metadata retry
- Retry bounded GitHub workflow and run metadata reads
- Record current-base review for GitHub metadata recovery
- Integrate the released provider fixture fix
- Refresh .manifest.json after PR #2252
- Refresh VALIDATION.md after PR #2252
- Refresh SEMANTICS.md after PR #2252
- Refresh SECURITY.md after PR #2252
- Refresh README.md after PR #2252
- Refresh OPERATIONS.md after PR #2252
- Refresh INTERFACES.md after PR #2252
- Refresh INTENT.md after PR #2252
- Refresh ARCHITECTURE.md after PR #2252
- Refresh Dockerfile.decapod after PR #2252
- Record exact v0.179.1 reviews for issue #2111
- Reconcile VALIDATION for signed v0.179.1
- Reconcile INTERFACES for signed v0.179.1
- Reconcile ARCHITECTURE for signed v0.179.1
- Record the rebased scope for issue #2111
- Integrate signed master after PR #2252
- Refresh .manifest.json for v0.175.3
- Refresh VALIDATION.md for v0.175.3
- Refresh SEMANTICS.md for v0.175.3
- Refresh SECURITY.md for v0.175.3
- Refresh README.md for v0.175.3
- Refresh OPERATIONS.md for v0.175.3
- Refresh INTERFACES.md for v0.175.3
- Refresh INTENT.md for v0.175.3
- Refresh ARCHITECTURE.md for v0.175.3
- Refresh Dockerfile.decapod for v0.175.3
- Record scope and specification reviews against v0.175.3
- Reapply the reviewed VALIDATION content on v0.175.3
- Reapply the reviewed INTERFACES content on v0.175.3
- Reapply the reviewed ARCHITECTURE content on v0.175.3
- Integrate signed v0.175.3
- Refresh .manifest.json for v0.175.2
- Refresh VALIDATION.md for v0.175.2
- Refresh SEMANTICS.md for v0.175.2
- Refresh SECURITY.md for v0.175.2
- Refresh README.md for v0.175.2
- Refresh OPERATIONS.md for v0.175.2
- Refresh INTERFACES.md for v0.175.2
- Refresh INTENT.md for v0.175.2
- Refresh ARCHITECTURE.md for v0.175.2
- Refresh Dockerfile.decapod for v0.175.2
- Record GitHub provider retry specification reviews
- Document GitHub retry and fixture verification
- Document snapshot provider read failure behavior
- Document authority on exact GitHub metadata retries
- Recover exact GitHub metadata reads during provider collection
- Record exact GitHub provider and concurrent fixture evidence

## [0.181.10](https://github.com/DecapodLabs/decapod/compare/v0.181.9...v0.181.10) - 2026-12-08

### Other

- Re-bind spec reviews for v0.181.9
- Refresh .decapod/managed/.manifest.json for v0.181.9
- Refresh .decapod/managed/specs/VALIDATION.md for v0.181.9
- Refresh .decapod/managed/specs/SEMANTICS.md for v0.181.9
- Refresh .decapod/managed/specs/SECURITY.md for v0.181.9
- Refresh .decapod/managed/specs/README.md for v0.181.9
- Refresh .decapod/managed/specs/OPERATIONS.md for v0.181.9
- Refresh .decapod/managed/specs/INTERFACES.md for v0.181.9
- Refresh .decapod/managed/specs/INTENT.md for v0.181.9
- Refresh .decapod/managed/specs/ARCHITECTURE.md for v0.181.9
- Refresh .decapod/managed/Dockerfile.decapod for v0.181.9
- Pin logical_contract_v1.json to v0.181.9 (1cdac9aa5)
- Merge origin/master (1cdac9aa5, v0.181.9) into #2277 branch
- Re-bind spec reviews for v0.181.8 after integrating PR #2296
- Pin logical_contract_v1.json to v0.181.8 (2a3f12123)
- Merge origin/master (2a3f12123, PR #2296 / v0.181.8) into #2277 branch
- Re-bind spec reviews for v0.181.7
- Refresh .decapod/managed/.manifest.json for v0.181.7
- Refresh .decapod/managed/specs/VALIDATION.md for v0.181.7
- Refresh .decapod/managed/specs/SEMANTICS.md for v0.181.7
- Refresh .decapod/managed/specs/SECURITY.md for v0.181.7
- Refresh .decapod/managed/specs/README.md for v0.181.7
- Refresh .decapod/managed/specs/OPERATIONS.md for v0.181.7
- Refresh .decapod/managed/specs/INTERFACES.md for v0.181.7
- Refresh .decapod/managed/specs/INTENT.md for v0.181.7
- Refresh .decapod/managed/specs/ARCHITECTURE.md for v0.181.7
- Refresh .decapod/managed/Dockerfile.decapod for v0.181.7
- Pin logical_contract_v1.json to v0.181.7 (de74af0b0)
- Merge origin/master (de74af0b0, v0.181.7) into #2277 branch
- Re-bind spec reviews after integrating origin/master d671e95ff
- Merge origin/master (d671e95ff, PR #2291) into #2277 branch
- Re-bind spec reviews for v0.181.6
- Refresh .decapod/managed/.manifest.json for v0.181.6
- Refresh .decapod/managed/specs/VALIDATION.md for v0.181.6
- Refresh .decapod/managed/specs/SEMANTICS.md for v0.181.6
- Refresh .decapod/managed/specs/SECURITY.md for v0.181.6
- Refresh .decapod/managed/specs/README.md for v0.181.6
- Refresh .decapod/managed/specs/OPERATIONS.md for v0.181.6
- Refresh .decapod/managed/specs/INTERFACES.md for v0.181.6
- Refresh .decapod/managed/specs/INTENT.md for v0.181.6
- Refresh .decapod/managed/specs/ARCHITECTURE.md for v0.181.6
- Refresh .decapod/managed/Dockerfile.decapod for v0.181.6
- Pin logical_contract_v1.json to v0.181.6 (fd602825c)
- merge origin/master (v0.181.6) into #2277 branch
- Re-bind spec reviews after integrating signed master (f5e42d2fb)
- Refresh VALIDATION.md after integrating signed master (f5e42d2fb)
- Refresh SEMANTICS.md after integrating signed master (f5e42d2fb)
- Refresh SECURITY.md after integrating signed master (f5e42d2fb)
- Refresh README.md after integrating signed master (f5e42d2fb)
- Refresh OPERATIONS.md after integrating signed master (f5e42d2fb)
- Refresh INTERFACES.md after integrating signed master (f5e42d2fb)
- Refresh INTENT.md after integrating signed master (f5e42d2fb)
- Refresh ARCHITECTURE.md after integrating signed master (f5e42d2fb)
- Refresh .manifest.json after integrating signed master (f5e42d2fb)
- Integrate signed master (f5e42d2fb)
- Refresh Dockerfile.decapod projection for Decapod v0.181.5
- Refresh .manifest.json projection for Decapod v0.181.5
- Re-bind spec reviews for release v0.181.5 (982019ab3)
- Refresh VALIDATION.md for release v0.181.5 (982019ab3)
- Refresh SEMANTICS.md for release v0.181.5 (982019ab3)
- Refresh SECURITY.md for release v0.181.5 (982019ab3)
- Refresh README.md for release v0.181.5 (982019ab3)
- Refresh OPERATIONS.md for release v0.181.5 (982019ab3)
- Refresh INTERFACES.md for release v0.181.5 (982019ab3)
- Refresh INTENT.md for release v0.181.5 (982019ab3)
- Refresh ARCHITECTURE.md for release v0.181.5 (982019ab3)
- Refresh .manifest.json for release v0.181.5 (982019ab3)
- Pin logical_contract_v1.json to release v0.181.5 (982019ab3)
- Integrate signed master release v0.181.5 (982019ab3)
- Re-bind spec reviews after integrating signed master (e8afaba6a)
- Refresh VALIDATION.md after integrating signed master (e8afaba6a)
- Refresh SEMANTICS.md after integrating signed master (e8afaba6a)
- Refresh SECURITY.md after integrating signed master (e8afaba6a)
- Refresh README.md after integrating signed master (e8afaba6a)
- Refresh OPERATIONS.md after integrating signed master (e8afaba6a)
- Refresh INTERFACES.md after integrating signed master (e8afaba6a)
- Refresh INTENT.md after integrating signed master (e8afaba6a)
- Refresh ARCHITECTURE.md after integrating signed master (e8afaba6a)
- Refresh .manifest.json after integrating signed master (e8afaba6a)
- Integrate signed master (e8afaba6a)
- Refresh Dockerfile.decapod projection for Decapod v0.181.4
- Record content-bound spec reviews and trajectory evidence for #2277 Phase 1 (v0.181.4)
- Update VALIDATION.md with live catalog conformance and #2277 adversarial verification (v0.181.4)
- Update SEMANTICS.md with per-field authority, coordinates, and multigraph relationship bases
- Refresh SECURITY.md codebase attestation for #2277 Phase 1 (v0.181.4)
- Refresh README.md codebase attestation for #2277 Phase 1 (v0.181.4)
- Refresh OPERATIONS.md codebase attestation for #2277 Phase 1 (v0.181.4)
- Update INTERFACES.md with semantic inventory and cloud_parity_matrix carrier contracts
- Refresh INTENT.md codebase attestation for #2277 Phase 1 (v0.181.4)
- Update ARCHITECTURE.md with #2277 Phase 1 release-bound semantic inventory (v0.181.4)
- Refresh managed specs .manifest.json for #2277 Phase 1 (v0.181.4)
- Add adversarial semantic inventory conformance test suite for #2277
- Compare discovered active and lazy runtime SQLite tables against logical_contract_v1.json
- Upgrade datastore_contract.rs to verify full live SQLite catalog and semantic descriptors
- Fix stale todo.db local_carrier paths in cloud_parity_matrix.rs
- Reconcile and enrich release-bound logical_contract_v1.json for #2277 Phase 1 (v0.181.4)
- Record governed plan and falsifiable claim for #2277 Phase 1 on v0.181.4

## [0.181.9](https://github.com/DecapodLabs/decapod/compare/v0.181.8...v0.181.9) - 2026-12-08

### Added

- *(validate)* thread explicit actor through evaluate_mandates and run_validation ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(workspace)* add get_workspace_status_for_agent and thread explicit actor ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(validation-history)* add capture_task_binding_with_budget_for_actor ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(todo)* thread explicit actor through add_task, claim, and validation lease TTL ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(broker)* support explicit caller_agent_id attribution on DbBroker ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))

### Fixed

- *(lib)* thread explicit request actor into finalize_workbranch_readiness ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(lib)* remove ambient actor lookup in native RPC and isolate validation workers ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))

### Other

- *(managed)* refresh VALIDATION.md for v0.181.8 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SEMANTICS.md for v0.181.8 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SECURITY.md for v0.181.8 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh README.md for v0.181.8 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh OPERATIONS.md for v0.181.8 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTERFACES.md for v0.181.8 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTENT.md for v0.181.8 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh ARCHITECTURE.md for v0.181.8 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh Dockerfile.decapod for v0.181.8 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh .manifest.json for v0.181.8 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(merge)* integrate origin/master 3591456eb (v0.181.8)
- *(merge)* integrate origin/master 82fe3e14f ([#2293](https://github.com/DecapodLabs/decapod/pull/2293))
- *(managed)* refresh VALIDATION.md for v0.181.7 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SEMANTICS.md for v0.181.7 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SECURITY.md for v0.181.7 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh README.md for v0.181.7 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh OPERATIONS.md for v0.181.7 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTERFACES.md for v0.181.7 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTENT.md for v0.181.7 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh ARCHITECTURE.md for v0.181.7 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh Dockerfile.decapod for v0.181.7 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh .manifest.json for v0.181.7 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(merge)* integrate origin/master de74af0b0 (v0.181.7)
- *(merge)* integrate origin/master d671e95ff ([#2291](https://github.com/DecapodLabs/decapod/pull/2291))
- *(managed)* refresh VALIDATION.md for v0.181.6 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SEMANTICS.md for v0.181.6 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SECURITY.md for v0.181.6 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh README.md for v0.181.6 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh OPERATIONS.md for v0.181.6 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTERFACES.md for v0.181.6 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTENT.md for v0.181.6 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh ARCHITECTURE.md for v0.181.6 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh Dockerfile.decapod for v0.181.6 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh .manifest.json for v0.181.6 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(merge)* integrate origin/master fd602825c (v0.181.6)
- *(managed)* refresh VALIDATION.md after merging f5e42d2fb ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SEMANTICS.md after merging f5e42d2fb ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SECURITY.md after merging f5e42d2fb ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh README.md after merging f5e42d2fb ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh OPERATIONS.md after merging f5e42d2fb ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTERFACES.md after merging f5e42d2fb ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTENT.md after merging f5e42d2fb ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh ARCHITECTURE.md after merging f5e42d2fb ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh .manifest.json after merging f5e42d2fb ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(merge)* integrate origin/master f5e42d2fb ([#2288](https://github.com/DecapodLabs/decapod/pull/2288))
- *(managed)* refresh VALIDATION.md for v0.181.5 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SEMANTICS.md for v0.181.5 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SECURITY.md for v0.181.5 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh README.md for v0.181.5 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh OPERATIONS.md for v0.181.5 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTERFACES.md for v0.181.5 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTENT.md for v0.181.5 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh ARCHITECTURE.md for v0.181.5 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh Dockerfile.decapod for v0.181.5 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh .manifest.json for v0.181.5 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(merge)* integrate origin/master 982019ab3 (v0.181.5)
- *(managed)* refresh VALIDATION.md after merging e8afaba6a ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SEMANTICS.md after merging e8afaba6a ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SECURITY.md after merging e8afaba6a ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh README.md after merging e8afaba6a ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh OPERATIONS.md after merging e8afaba6a ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTERFACES.md after merging e8afaba6a ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTENT.md after merging e8afaba6a ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh ARCHITECTURE.md after merging e8afaba6a ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh .manifest.json after merging e8afaba6a ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(merge)* integrate origin/master e8afaba6a ([#2287](https://github.com/DecapodLabs/decapod/pull/2287))
- *(managed)* refresh VALIDATION.md for v0.181.4 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SEMANTICS.md for v0.181.4 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SECURITY.md for v0.181.4 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh README.md for v0.181.4 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh OPERATIONS.md for v0.181.4 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTERFACES.md for v0.181.4 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTENT.md for v0.181.4 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh ARCHITECTURE.md for v0.181.4 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh Dockerfile.decapod for v0.181.4 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh .manifest.json for v0.181.4 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(merge)* integrate origin/master 6ff10ff9a (v0.181.4, #2282)
- *(managed)* refresh .manifest.json for v0.181.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh VALIDATION.md for v0.181.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SEMANTICS.md for v0.181.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SECURITY.md for v0.181.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh README.md for v0.181.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh OPERATIONS.md for v0.181.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTERFACES.md for v0.181.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTENT.md for v0.181.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh ARCHITECTURE.md for v0.181.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh Dockerfile.decapod for v0.181.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(merge)* integrate origin/master 127a23a29 (v0.181.1)
- *(managed)* refresh VALIDATION.md after merging a94708938 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SEMANTICS.md after merging a94708938 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SECURITY.md after merging a94708938 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh README.md after merging a94708938 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh OPERATIONS.md after merging a94708938 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTERFACES.md after merging a94708938 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTENT.md after merging a94708938 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh ARCHITECTURE.md after merging a94708938 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh .manifest.json after merging a94708938 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(merge)* integrate origin/master a94708938 ([#2172](https://github.com/DecapodLabs/decapod/pull/2172))
- *(managed)* pin Dockerfile.decapod to v0.181.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh VALIDATION.md for v0.181.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SEMANTICS.md for v0.181.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SECURITY.md for v0.181.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh README.md for v0.181.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh OPERATIONS.md for v0.181.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTERFACES.md for v0.181.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTENT.md for v0.181.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh ARCHITECTURE.md for v0.181.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh .manifest.json for v0.181.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(merge)* integrate origin/master 19a32bd0b (v0.181.0, #2224, #2227, #2232)
- *(merge)* integrate origin/master 6054f1cc7 (v0.180.1)
- *(managed)* refresh .manifest.json for v0.180.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh VALIDATION.md for v0.180.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SEMANTICS.md for v0.180.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SECURITY.md for v0.180.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh README.md for v0.180.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh OPERATIONS.md for v0.180.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTERFACES.md for v0.180.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTENT.md for v0.180.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh ARCHITECTURE.md for v0.180.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(merge)* integrate origin/master 84d5a341e (v0.180.0, #2250, #2261)
- *(merge)* integrate origin/master 0f121d125 (v0.180.0)
- *(managed)* refresh VALIDATION.md after validation_scope test update ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SEMANTICS.md after validation_scope test update ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SECURITY.md after validation_scope test update ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh README.md after validation_scope test update ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh OPERATIONS.md after validation_scope test update ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTERFACES.md after validation_scope test update ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTENT.md after validation_scope test update ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh ARCHITECTURE.md after validation_scope test update ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh .manifest.json after validation_scope test update ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(validation_scope)* align readiness boundary assertion with explicit-actor calls ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh .manifest.json after merging 0d360c5e3 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh VALIDATION.md after merging 0d360c5e3 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SEMANTICS.md after merging 0d360c5e3 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SECURITY.md after merging 0d360c5e3 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh README.md after merging 0d360c5e3 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh OPERATIONS.md after merging 0d360c5e3 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTERFACES.md after merging 0d360c5e3 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTENT.md after merging 0d360c5e3 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh ARCHITECTURE.md after merging 0d360c5e3 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(merge)* integrate origin/master 0d360c5e3 ([#2242](https://github.com/DecapodLabs/decapod/pull/2242))
- *(managed)* refresh specs manifest after restoring full living specs ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(specs)* restore full SECURITY.md scaffold alongside #2236 prose
- *(specs)* restore full INTERFACES.md scaffold alongside #2236 prose
- *(specs)* restore full ARCHITECTURE.md scaffold alongside #2236 prose
- *(managed)* refresh specs manifest and v0.179.1 living-spec reviews ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh VALIDATION.md for v0.179.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SEMANTICS.md for v0.179.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SECURITY.md for v0.179.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh README.md for v0.179.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh OPERATIONS.md for v0.179.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTERFACES.md for v0.179.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTENT.md for v0.179.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh ARCHITECTURE.md for v0.179.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh Dockerfile.decapod pin for v0.179.1 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(merge)* integrate origin/master 9510281d2 (v0.179.1, #2240, #2252)
- *(managed)* refresh specs manifest and spec reviews after v0.179.0 merge ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh VALIDATION.md after v0.179.0 merge ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SEMANTICS.md after v0.179.0 merge ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SECURITY.md after v0.179.0 merge ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh README.md after v0.179.0 merge ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh OPERATIONS.md after v0.179.0 merge ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTERFACES.md after v0.179.0 merge ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTENT.md after v0.179.0 merge ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh ARCHITECTURE.md after v0.179.0 merge ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(merge)* integrate origin/master 839a20520 (v0.179.0)
- *(managed)* refresh specs manifest and post-merge spec reviews ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh VALIDATION.md after #2243 merge ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SEMANTICS.md after #2243 merge ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SECURITY.md after #2243 merge ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh README.md after #2243 merge ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh OPERATIONS.md after #2243 merge ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTERFACES.md after #2243 merge ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTENT.md after #2243 merge ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh ARCHITECTURE.md after #2243 merge ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(merge)* integrate origin/master 24bdcd3e7 ([#2243](https://github.com/DecapodLabs/decapod/pull/2243))
- *(managed)* refresh Dockerfile.decapod pin for v0.178.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh specs manifest and record living-spec reviews for v0.178.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh VALIDATION.md attestations for v0.178.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SEMANTICS.md attestations for v0.178.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh SECURITY.md attestations for v0.178.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh README.md attestations for v0.178.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh OPERATIONS.md attestations for v0.178.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTERFACES.md attestations for v0.178.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh INTENT.md attestations for v0.178.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(managed)* refresh ARCHITECTURE.md attestations for v0.178.0 ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(specs)* document native actor and worker contracts in INTERFACES.md ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(specs)* document explicit actor threading and worker boundaries in ARCHITECTURE.md ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(specs)* document native actor and validation worker isolation in SECURITY.md ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(native-embed)* add multi-actor, parity, custody, and worker isolation suite ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))
- *(worker)* add unit tests for validation worker env scrubbing and cancellation ([#2236](https://github.com/DecapodLabs/decapod/pull/2236))

## [0.181.8](https://github.com/DecapodLabs/decapod/compare/v0.181.7...v0.181.8) - 2026-12-08

### Other

- Refresh .manifest.json after the signed portable source-CI fixture release
- Refresh VALIDATION.md after the signed portable source-CI fixture release
- Refresh SEMANTICS.md after the signed portable source-CI fixture release
- Refresh SECURITY.md after the signed portable source-CI fixture release
- Refresh README.md after the signed portable source-CI fixture release
- Refresh OPERATIONS.md after the signed portable source-CI fixture release
- Refresh INTERFACES.md after the signed portable source-CI fixture release
- Refresh INTENT.md after the signed portable source-CI fixture release
- Refresh ARCHITECTURE.md after the signed portable source-CI fixture release
- Refresh Dockerfile.decapod after the signed portable source-CI fixture release
- Record verified synthetic provider fixture evidence
- Restore the reviewed synthetic provider fixture specification
- Record current-base review for the synthetic provider fixtures
- Integrate signed master after the signed portable source-CI fixture release
- Refresh .manifest.json after the signed TOML materiality release
- Refresh VALIDATION.md after the signed TOML materiality release
- Refresh SEMANTICS.md after the signed TOML materiality release
- Refresh SECURITY.md after the signed TOML materiality release
- Refresh README.md after the signed TOML materiality release
- Refresh OPERATIONS.md after the signed TOML materiality release
- Refresh INTERFACES.md after the signed TOML materiality release
- Refresh INTENT.md after the signed TOML materiality release
- Refresh ARCHITECTURE.md after the signed TOML materiality release
- Refresh Dockerfile.decapod after the signed TOML materiality release
- Record verified synthetic provider fixture evidence
- Restore the reviewed synthetic provider fixture specification
- Record current-base review for the synthetic provider fixtures
- Integrate signed master after the signed TOML materiality release
- Refresh .manifest.json after the signed Docs release
- Refresh VALIDATION.md after the signed Docs release
- Refresh SEMANTICS.md after the signed Docs release
- Refresh SECURITY.md after the signed Docs release
- Refresh README.md after the signed Docs release
- Refresh OPERATIONS.md after the signed Docs release
- Refresh INTERFACES.md after the signed Docs release
- Refresh INTENT.md after the signed Docs release
- Refresh ARCHITECTURE.md after the signed Docs release
- Refresh Dockerfile.decapod after the signed Docs release
- Record verified synthetic provider fixture evidence
- Restore the reviewed synthetic provider fixture specification
- Record current-base review for the synthetic provider fixtures
- Integrate signed master after the signed Docs release
- Refresh .manifest.json after the signed relay release
- Refresh VALIDATION.md after the signed relay release
- Refresh SEMANTICS.md after the signed relay release
- Refresh SECURITY.md after the signed relay release
- Refresh README.md after the signed relay release
- Refresh OPERATIONS.md after the signed relay release
- Refresh INTERFACES.md after the signed relay release
- Refresh INTENT.md after the signed relay release
- Refresh ARCHITECTURE.md after the signed relay release
- Refresh Dockerfile.decapod after the signed relay release
- Record verified synthetic provider fixture evidence
- Restore the reviewed synthetic provider fixture specification
- Record current-base review for the synthetic provider fixtures
- Integrate signed master after the signed relay release
- Refresh .manifest.json after provider fixture repair
- Refresh VALIDATION.md after provider fixture repair
- Refresh SEMANTICS.md after provider fixture repair
- Refresh SECURITY.md after provider fixture repair
- Refresh README.md after provider fixture repair
- Refresh OPERATIONS.md after provider fixture repair
- Refresh INTERFACES.md after provider fixture repair
- Refresh INTENT.md after provider fixture repair
- Refresh ARCHITECTURE.md after provider fixture repair
- Refresh Dockerfile.decapod after provider fixture repair
- Record request-failure test evidence
- Document synthetic provider executable verification
- Write synthetic provider executables in the fixture subprocess
- Record synthetic provider fixture scope

## [0.181.7](https://github.com/DecapodLabs/decapod/compare/v0.181.6...v0.181.7) - 2026-12-08

### Other

- Refresh .manifest.json after the TOML materiality release
- Refresh VALIDATION.md after the TOML materiality release
- Refresh SEMANTICS.md after the TOML materiality release
- Refresh SECURITY.md after the TOML materiality release
- Refresh README.md after the TOML materiality release
- Refresh OPERATIONS.md after the TOML materiality release
- Refresh INTERFACES.md after the TOML materiality release
- Refresh INTENT.md after the TOML materiality release
- Refresh ARCHITECTURE.md after the TOML materiality release
- Refresh Dockerfile.decapod after the TOML materiality release
- Record reviews for the portable source-CI fixtures
- Restore the reviewed source-CI fixture specification
- Record current-base review for the source-CI fixtures
- Integrate signed master after the TOML materiality release
- Refresh .manifest.json after portable source-CI fixture repair
- Refresh VALIDATION.md after portable source-CI fixture repair
- Refresh SEMANTICS.md after portable source-CI fixture repair
- Refresh SECURITY.md after portable source-CI fixture repair
- Refresh README.md after portable source-CI fixture repair
- Refresh OPERATIONS.md after portable source-CI fixture repair
- Refresh INTERFACES.md after portable source-CI fixture repair
- Refresh INTENT.md after portable source-CI fixture repair
- Refresh ARCHITECTURE.md after portable source-CI fixture repair
- Refresh Dockerfile.decapod after portable source-CI fixture repair
- Record portable source-CI fixture evidence
- Document portable source-CI fixture verification
- Compare canonical paths in the macOS carrier fixture
- Exercise source-CI expectations on Linux ARM64
- Record scope for portable source-CI fixtures

## [0.181.6](https://github.com/DecapodLabs/decapod/compare/v0.181.5...v0.181.6) - 2026-12-08

### Other

- Refresh .manifest.json after the Docs release
- Refresh VALIDATION.md after the Docs release
- Refresh SEMANTICS.md after the Docs release
- Refresh SECURITY.md after the Docs release
- Refresh README.md after the Docs release
- Refresh OPERATIONS.md after the Docs release
- Refresh INTERFACES.md after the Docs release
- Refresh INTENT.md after the Docs release
- Refresh ARCHITECTURE.md after the Docs release
- Refresh Dockerfile.decapod after the Docs release
- Record reviews for the TOML materiality fix for issue #2278
- Restore the reviewed TOML materiality specification
- Record current-base review for TOML materiality
- Integrate signed master after the Docs release
- Refresh .manifest.json after the signer release
- Refresh VALIDATION.md after the signer release
- Refresh SEMANTICS.md after the signer release
- Refresh SECURITY.md after the signer release
- Refresh README.md after the signer release
- Refresh OPERATIONS.md after the signer release
- Refresh INTERFACES.md after the signer release
- Refresh INTENT.md after the signer release
- Refresh ARCHITECTURE.md after the signer release
- Refresh Dockerfile.decapod after the signer release
- Record reviews for the TOML materiality fix for issue #2278
- Restore the reviewed TOML materiality specification
- Record current-base review for TOML materiality
- Integrate signed master after the signer release
- Refresh .manifest.json for the TOML materiality repair
- Refresh VALIDATION.md for the TOML materiality repair
- Refresh SEMANTICS.md for the TOML materiality repair
- Refresh SECURITY.md for the TOML materiality repair
- Refresh README.md for the TOML materiality repair
- Refresh OPERATIONS.md for the TOML materiality repair
- Refresh INTERFACES.md for the TOML materiality repair
- Refresh INTENT.md for the TOML materiality repair
- Refresh ARCHITECTURE.md for the TOML materiality repair
- Refresh Dockerfile.decapod for the TOML materiality repair
- Record tests and spec reviews for the TOML parser
- Document how the validator reads project configuration
- Verify valid contract changes and malformed configuration
- Parse complete project TOML in the materiality gate
- Record the TOML materiality repair scope

## [0.181.5](https://github.com/DecapodLabs/decapod/compare/v0.181.4...v0.181.5) - 2026-12-08

### Other

- Refresh .manifest.json for the reviewed Docs installer
- Record the reviewed Docs operating contract
- Document the Docs runner install and recovery contract
- Refresh .manifest.json after the signed relay release
- Refresh VALIDATION.md after the signed relay release
- Refresh SEMANTICS.md after the signed relay release
- Refresh SECURITY.md after the signed relay release
- Refresh README.md after the signed relay release
- Refresh OPERATIONS.md after the signed relay release
- Refresh INTERFACES.md after the signed relay release
- Refresh INTENT.md after the signed relay release
- Refresh ARCHITECTURE.md after the signed relay release
- Refresh Dockerfile.decapod after the signed relay release
- Record verified evidence for the pinned mdBook installer
- Document the reviewed mdBook installer
- Review the exact Docs workflow inventory on signed master
- Record current-base review for the pinned mdBook installer
- Integrate signed master after the signed relay release
- Refresh .manifest.json for v0.175.3
- Refresh VALIDATION.md for v0.175.3
- Refresh SEMANTICS.md for v0.175.3
- Refresh SECURITY.md for v0.175.3
- Refresh README.md for v0.175.3
- Refresh OPERATIONS.md for v0.175.3
- Refresh INTERFACES.md for v0.175.3
- Refresh INTENT.md for v0.175.3
- Refresh ARCHITECTURE.md for v0.175.3
- Refresh Dockerfile.decapod for v0.175.3
- Record scope and specification reviews against v0.175.3
- Reapply the reviewed VALIDATION content on v0.175.3
- Reapply the reviewed INTERFACES content on v0.175.3
- Reapply the reviewed ARCHITECTURE content on v0.175.3
- Review the v0.175.3 proof input inventory
- Integrate signed v0.175.3
- Refresh .manifest.json for v0.175.2
- Refresh VALIDATION.md for v0.175.2
- Refresh SEMANTICS.md for v0.175.2
- Refresh SECURITY.md for v0.175.2
- Refresh README.md for v0.175.2
- Refresh OPERATIONS.md for v0.175.2
- Refresh INTERFACES.md for v0.175.2
- Refresh INTENT.md for v0.175.2
- Refresh ARCHITECTURE.md for v0.175.2
- Refresh Dockerfile.decapod for v0.175.2
- Record reviews of the verified Docs installer
- Document successful and refused mdBook downloads
- Describe Docs installer errors and bounded retries
- Document the verified mdBook installation boundary
- Record the reviewed Docs workflow source inventory
- Verify the mdBook archive before installing it
- Record exact mdBook installer and source inventory evidence

## [0.181.4](https://github.com/DecapodLabs/decapod/compare/v0.181.3...v0.181.4) - 2026-12-08

### Other

- Refresh .manifest.json after the Cloud cutover release
- Refresh VALIDATION.md after the Cloud cutover release
- Refresh SEMANTICS.md after the Cloud cutover release
- Refresh SECURITY.md after the Cloud cutover release
- Refresh README.md after the Cloud cutover release
- Refresh OPERATIONS.md after the Cloud cutover release
- Refresh INTERFACES.md after the Cloud cutover release
- Refresh INTENT.md after the Cloud cutover release
- Refresh ARCHITECTURE.md after the Cloud cutover release
- Refresh Dockerfile.decapod after the Cloud cutover release
- Record reviews for the signer socket fix for issue #2257
- Reconcile VALIDATION for signed v0.181.3
- Reconcile INTERFACES for signed v0.181.3
- Integrate verified container_signer_tests.rs for issue #2257
- Integrate verified container_signer.rs for issue #2257
- Record the rebased scope for issue #2257
- Integrate signed master after the Cloud cutover release
- Refresh .manifest.json after PR #2264
- Refresh VALIDATION.md after PR #2264
- Refresh SEMANTICS.md after PR #2264
- Refresh SECURITY.md after PR #2264
- Refresh README.md after PR #2264
- Refresh OPERATIONS.md after PR #2264
- Refresh INTERFACES.md after PR #2264
- Refresh INTENT.md after PR #2264
- Refresh ARCHITECTURE.md after PR #2264
- Refresh Dockerfile.decapod after PR #2264
- Record exact v0.180.2 reviews for issue #2257
- Reconcile VALIDATION for signed v0.180.2
- Reconcile INTERFACES for signed v0.180.2
- Record the rebased scope for issue #2257
- Integrate signed master after PR #2264
- Refresh .manifest.json after PR #2262
- Refresh VALIDATION.md after PR #2262
- Refresh SEMANTICS.md after PR #2262
- Refresh SECURITY.md after PR #2262
- Refresh README.md after PR #2262
- Refresh OPERATIONS.md after PR #2262
- Refresh INTERFACES.md after PR #2262
- Refresh INTENT.md after PR #2262
- Refresh ARCHITECTURE.md after PR #2262
- Refresh Dockerfile.decapod after PR #2262
- Record exact v0.180.1 reviews for issue #2257
- Reconcile VALIDATION for signed v0.180.1
- Reconcile INTERFACES for signed v0.180.1
- Record the rebased scope for issue #2257
- Integrate signed master after PR #2262
- Refresh .manifest.json after PR #2259
- Refresh VALIDATION.md after PR #2259
- Refresh SEMANTICS.md after PR #2259
- Refresh SECURITY.md after PR #2259
- Refresh README.md after PR #2259
- Refresh OPERATIONS.md after PR #2259
- Refresh INTERFACES.md after PR #2259
- Refresh INTENT.md after PR #2259
- Refresh ARCHITECTURE.md after PR #2259
- Refresh Dockerfile.decapod after PR #2259
- Record exact v0.179.1 reviews for issue #2257
- Reconcile VALIDATION for signed v0.180.0
- Reconcile INTERFACES for signed v0.180.0
- Record the rebased scope for issue #2257
- Integrate signed master after PR #2259
- Refresh .manifest.json for the signer stream fix
- Refresh VALIDATION.md for the signer stream fix
- Refresh SEMANTICS.md for the signer stream fix
- Refresh SECURITY.md for the signer stream fix
- Refresh README.md for the signer stream fix
- Refresh OPERATIONS.md for the signer stream fix
- Refresh INTERFACES.md for the signer stream fix
- Refresh INTENT.md for the signer stream fix
- Refresh ARCHITECTURE.md for the signer stream fix
- Refresh Dockerfile.decapod for the signer stream fix
- Record the host signer stream proof and reviews
- Describe the host signer stream regression
- Describe accepted host signer stream framing
- Use blocking reads for accepted signer connections
- Cover inherited nonblocking signer streams
- Record the container relay stream-mode scope

## [0.181.3](https://github.com/DecapodLabs/decapod/compare/v0.181.2...v0.181.3) - 2026-12-08

### Other

- Refresh .manifest.json for the accepted release archive proof
- Refresh VALIDATION.md for the accepted release archive proof
- Refresh SEMANTICS.md for the accepted release archive proof
- Refresh SECURITY.md for the accepted release archive proof
- Refresh README.md for the accepted release archive proof
- Refresh OPERATIONS.md for the accepted release archive proof
- Refresh INTERFACES.md for the accepted release archive proof
- Refresh INTENT.md for the accepted release archive proof
- Refresh ARCHITECTURE.md for the accepted release archive proof
- Refresh Dockerfile.decapod for the accepted release archive proof
- Record the archive spec reviews against the accepted release
- Bind VALIDATION to the Linux setup archive on the accepted release
- Bind OPERATIONS to the Linux setup archive on the accepted release
- Bind INTERFACES to the Linux setup archive on the accepted release
- Review the Linux build inventory on the accepted release
- Record the archive proof against the new signed release
- Integrate signed v0.181.2 before measuring the Linux setup archive
- Refresh .manifest.json for the reviewed operations contract
- Bind the operations contract to the reviewed build inventory
- Document how operators review the Linux build inventory
- Bind the operating specs to the archive repair
- Refresh .manifest.json for the archive repair
- Refresh VALIDATION.md for the archive repair
- Refresh SEMANTICS.md for the archive repair
- Refresh SECURITY.md for the archive repair
- Refresh README.md for the archive repair
- Refresh OPERATIONS.md for the archive repair
- Refresh INTERFACES.md for the archive repair
- Refresh INTENT.md for the archive repair
- Refresh ARCHITECTURE.md for the archive repair
- Refresh Dockerfile.decapod for the archive repair
- Record the source inventory and archive spec reviews
- Describe the Linux setup proof in VALIDATION
- Describe the Linux setup proof in INTERFACES
- Name the proof archive member and exceeded size limit
- Review the new Linux Bazel source inventory
- Keep the Linux Bazel executable within the proof archive cap
- Record the proof archive repair scope

## [0.181.2](https://github.com/DecapodLabs/decapod/compare/v0.181.1...v0.181.2) - 2026-12-08

### Fixed

- *(cloud)* resolve checkout cloud config root for hosted resource checks
- *(todo)* resolve checkout cloud config root for hosted lease control calls
- *(workspace)* reserve Cloud lifecycle state when branching off committed Cloud base ([#2176](https://github.com/DecapodLabs/decapod/pull/2176))
- *(workspace)* support explicit Cloud backend mode in workspace_lifecycle::reserve ([#2176](https://github.com/DecapodLabs/decapod/pull/2176))
- *(cloud)* handle enriched org seat counts and owner-prefixed project IDs in cloud orgs ([#2176](https://github.com/DecapodLabs/decapod/pull/2176))
- *(plan)* resolve checkout Cloud config root for hosted task lookups ([#2176](https://github.com/DecapodLabs/decapod/pull/2176))
- *(validate)* preserve historical local SQLite and honor worktree Cloud backend ([#2176](https://github.com/DecapodLabs/decapod/pull/2176))
- *(authoring)* honor checkout Cloud backend during Local-to-Cloud cutover ([#2176](https://github.com/DecapodLabs/decapod/pull/2176))
- *(workspace)* support Cloud cutover and inherited Cloud base worktrees ([#2176](https://github.com/DecapodLabs/decapod/pull/2176))
- *(workspace)* isolate Cloud cutover worktree lifecycle state from local SQLite ([#2176](https://github.com/DecapodLabs/decapod/pull/2176))
- *(cloud)* resolve checkout-scoped Cloud config root for cutover custody ([#2176](https://github.com/DecapodLabs/decapod/pull/2176))

### Other

- Bind the three spec reviews to the Cloud-only candidate
- Refresh .manifest.json for the isolated Cloud change
- Record the isolated Cloud cutover scope
- Scope Cloud validation to Cloud custody and capacity
- Keep the Bazel producer review in issue #2275
- Refresh .manifest.json after the patched release
- Refresh VALIDATION.md after the patched release
- Refresh SEMANTICS.md after the patched release
- Refresh SECURITY.md after the patched release
- Refresh README.md after the patched release
- Refresh OPERATIONS.md after the patched release
- Refresh INTERFACES.md after the patched release
- Refresh INTENT.md after the patched release
- Refresh ARCHITECTURE.md after the patched release
- Refresh Dockerfile.decapod after the patched release
- Record the Cloud cutover and capacity reviews for issue #2176
- Reconcile VALIDATION for signed v0.181.1
- Reconcile SECURITY for signed v0.181.1
- Reconcile INTERFACES for signed v0.181.1
- Reconcile INTENT for signed v0.181.1
- Reconcile ARCHITECTURE for signed v0.181.1
- Keep cutover and authority boundary regressions together
- Provide contributor account registration in the custody fixture
- Exercise committed Cloud capacity from an inherited worktree
- Verify enriched seat counts and explicit project ownership
- Inventory the exact Cloud resource ledger during cutover
- Preserve Cloud lifecycle reservation and ledger visibility
- Select the authoritative workspace resource ledger by backend
- Enforce headroom against the selected committed Cloud ledger
- Preserve Cloud reservation and capacity before allocation
- Combine checkout-scoped Cloud routing with accepted custody
- Preserve Cloud organization seat attribution across the merge
- Keep the Linux Bazel setup executable within the proof archive limit
- Record the rebased scope for issue #2176
- Integrate signed master after workspace storage convergence
- *(specs)* refresh .manifest.json for v0.173.11
- *(specs)* refresh VALIDATION.md for v0.173.11
- *(specs)* refresh SEMANTICS.md for v0.173.11
- *(specs)* refresh SECURITY.md for v0.173.11
- *(specs)* refresh README.md for v0.173.11
- *(specs)* refresh OPERATIONS.md for v0.173.11
- *(specs)* refresh INTERFACES.md for v0.173.11
- *(specs)* refresh INTENT.md for v0.173.11
- *(specs)* refresh ARCHITECTURE.md for v0.173.11
- *(specs)* refresh Dockerfile.decapod for v0.173.11
- Integrate current signed master
- apply rustfmt to tests/cloud_cutover_2176.rs
- apply rustfmt to tests/cloud_admin_boundary.rs
- apply rustfmt to src/decapod/core/workspace.rs
- apply rustfmt to src/decapod/core/validate.rs
- apply rustfmt to src/decapod/core/todo.rs
- apply rustfmt to src/decapod/core/cloud_admin.rs
- apply rustfmt to src/decapod/core/authoring.rs
- *(specs)* refresh .manifest.json for v0.173.10 and finalize governance evidence
- *(specs)* refresh VALIDATION.md attestation for v0.173.10
- *(specs)* refresh SEMANTICS.md attestation for v0.173.10
- *(specs)* refresh SECURITY.md attestation for v0.173.10
- *(specs)* refresh README.md attestation for v0.173.10
- *(specs)* refresh OPERATIONS.md attestation for v0.173.10
- *(specs)* refresh INTERFACES.md attestation for v0.173.10
- *(specs)* refresh INTENT.md attestation for v0.173.10
- *(specs)* refresh ARCHITECTURE.md attestation for v0.173.10
- *(specs)* document Local-to-Cloud cutover verification in VALIDATION.md
- *(specs)* document Local-to-Cloud cutover security boundaries in SECURITY.md
- *(specs)* document Local-to-Cloud cutover architecture in ARCHITECTURE.md
- *(specs)* specify Local-to-Cloud cutover interfaces in INTERFACES.md
- *(specs)* specify Local-to-Cloud cutover intent in INTENT.md
- Integrate current signed master
- *(validate)* pass explicit local backend flag in validate unit tests
- *(cloud)* add Local-to-Cloud cutover custody and SQLite preservation integration tests
- *(cloud)* verify enriched org seat counts and owner-prefixed project IDs ([#2176](https://github.com/DecapodLabs/decapod/pull/2176))
- *(cloud)* add unit tests for cutover config root and committed Cloud base ref ([#2176](https://github.com/DecapodLabs/decapod/pull/2176))

## [0.181.1](https://github.com/DecapodLabs/decapod/compare/v0.181.0...v0.181.1) - 2026-12-07

### Other

- Refresh .manifest.json after the patched release
- Refresh VALIDATION.md after the patched release
- Refresh SEMANTICS.md after the patched release
- Refresh SECURITY.md after the patched release
- Refresh README.md after the patched release
- Refresh OPERATIONS.md after the patched release
- Refresh INTERFACES.md after the patched release
- Refresh INTENT.md after the patched release
- Refresh ARCHITECTURE.md after the patched release
- Refresh Dockerfile.decapod after the patched release
- Record reviews of the patched release for issue #2034
- Reconcile SECURITY for signed v0.181.0
- Reconcile OPERATIONS for signed v0.181.0
- Reconcile INTERFACES for signed v0.181.0
- Reconcile INTENT for signed v0.181.0
- Reconcile ARCHITECTURE for signed v0.181.0
- Integrate verified lib.rs for issue #2034
- Integrate verified workspace.rs for issue #2034
- Integrate verified interop.rs for issue #2034
- Record the rebased scope for issue #2034
- Integrate signed master after the patched release
- Refresh .manifest.json after PR #2264
- Refresh VALIDATION.md after PR #2264
- Refresh SEMANTICS.md after PR #2264
- Refresh SECURITY.md after PR #2264
- Refresh README.md after PR #2264
- Refresh OPERATIONS.md after PR #2264
- Refresh INTERFACES.md after PR #2264
- Refresh INTENT.md after PR #2264
- Refresh ARCHITECTURE.md after PR #2264
- Refresh Dockerfile.decapod after PR #2264
- Record exact v0.180.2 reviews for issue #2034
- Reconcile SECURITY for signed v0.180.2
- Reconcile OPERATIONS for signed v0.180.2
- Reconcile INTERFACES for signed v0.180.2
- Reconcile INTENT for signed v0.180.2
- Reconcile ARCHITECTURE for signed v0.180.2
- Record the rebased scope for issue #2034
- Integrate signed master after PR #2264
- Refresh .manifest.json after PR #2262
- Refresh VALIDATION.md after PR #2262
- Refresh SEMANTICS.md after PR #2262
- Refresh SECURITY.md after PR #2262
- Refresh README.md after PR #2262
- Refresh OPERATIONS.md after PR #2262
- Refresh INTERFACES.md after PR #2262
- Refresh INTENT.md after PR #2262
- Refresh ARCHITECTURE.md after PR #2262
- Refresh Dockerfile.decapod after PR #2262
- Record exact v0.180.1 reviews for issue #2034
- Reconcile SECURITY for signed v0.180.1
- Reconcile OPERATIONS for signed v0.180.1
- Reconcile INTERFACES for signed v0.180.1
- Reconcile INTENT for signed v0.180.1
- Reconcile ARCHITECTURE for signed v0.180.1
- Integrate verified workspace_gc_storage_2034_2035.rs for issue #2034
- Integrate verified lib.rs for issue #2034
- Integrate verified workspace_gc.rs for issue #2034
- Integrate verified workspace.rs for issue #2034
- Integrate verified validate.rs for issue #2034
- Integrate verified interop.rs for issue #2034
- Integrate verified cli.rs for issue #2034
- Record the rebased scope for issue #2034
- Integrate signed master after PR #2262
- Refresh 0.173.7 projections and spec reviews
- Reconcile reviewed_sources_digest for v0.173.7
- Update MODULE.bazel.lock for v0.173.7
- Merge origin/master (v0.173.7)
- Merge origin/master (PR #2068) and reconcile docs, specs, and governance
- Refresh 0.173.6 projections and spec reviews
- Reconcile reviewed_sources_digest for v0.173.6
- Update MODULE.bazel.lock for v0.173.6
- Merge origin/master (PR #2164 and v0.173.6) and reconcile governance journal
- Avoid creating .decapod/data/ during rust_worker runs on uninitialized checkouts
- Refresh spec reviews for v0.173.5 code fingerprint
- Merge origin/master (v0.173.5), update MODULE.bazel.lock, and refresh 0.173.5 projections
- Merge origin/master (PR #2104) and reconcile governance and specs
- Sync generated docs/agent/command-contracts.md via decapod docs build
- Refresh release-bound projections for Decapod 0.173.4
- Update MODULE.bazel.lock for dactyl-db 0.24.0 and reconcile proof source inventory
- Implement #2034 workspace GC and #2035 storage accounting & capacity admission

## [0.181.0](https://github.com/DecapodLabs/decapod/compare/v0.180.4...v0.181.0) - 2026-12-07

### Other

- Refresh .manifest.json after the patched release
- Refresh VALIDATION.md after the patched release
- Refresh SEMANTICS.md after the patched release
- Refresh SECURITY.md after the patched release
- Refresh README.md after the patched release
- Refresh OPERATIONS.md after the patched release
- Refresh INTERFACES.md after the patched release
- Refresh INTENT.md after the patched release
- Refresh ARCHITECTURE.md after the patched release
- Refresh Dockerfile.decapod after the patched release
- Record reviews of the patched release for issue #2179
- Reconcile VALIDATION for signed v0.180.4
- Reconcile SECURITY for signed v0.180.4
- Reconcile INTERFACES for signed v0.180.4
- Reconcile ARCHITECTURE for signed v0.180.4
- Record the rebased scope for issue #2179
- Integrate signed master after the patched release
- Refresh .manifest.json after PR #2264
- Refresh VALIDATION.md after PR #2264
- Refresh SEMANTICS.md after PR #2264
- Refresh SECURITY.md after PR #2264
- Refresh README.md after PR #2264
- Refresh OPERATIONS.md after PR #2264
- Refresh INTERFACES.md after PR #2264
- Refresh INTENT.md after PR #2264
- Refresh ARCHITECTURE.md after PR #2264
- Refresh Dockerfile.decapod after PR #2264
- Record exact v0.180.2 reviews for issue #2179
- Reconcile VALIDATION for signed v0.180.2
- Reconcile SECURITY for signed v0.180.2
- Reconcile INTERFACES for signed v0.180.2
- Reconcile ARCHITECTURE for signed v0.180.2
- Record the rebased scope for issue #2179
- Integrate signed master after PR #2264
- Refresh .manifest.json after PR #2262
- Refresh VALIDATION.md after PR #2262
- Refresh SEMANTICS.md after PR #2262
- Refresh SECURITY.md after PR #2262
- Refresh README.md after PR #2262
- Refresh OPERATIONS.md after PR #2262
- Refresh INTERFACES.md after PR #2262
- Refresh INTENT.md after PR #2262
- Refresh ARCHITECTURE.md after PR #2262
- Refresh Dockerfile.decapod after PR #2262
- Record exact v0.180.1 reviews for issue #2179
- Reconcile VALIDATION for signed v0.180.1
- Reconcile SECURITY for signed v0.180.1
- Reconcile INTERFACES for signed v0.180.1
- Reconcile ARCHITECTURE for signed v0.180.1
- Record the rebased scope for issue #2179
- Integrate signed master after PR #2262
- Refresh .manifest.json after PR #2259
- Refresh VALIDATION.md after PR #2259
- Refresh SEMANTICS.md after PR #2259
- Refresh SECURITY.md after PR #2259
- Refresh README.md after PR #2259
- Refresh OPERATIONS.md after PR #2259
- Refresh INTERFACES.md after PR #2259
- Refresh INTENT.md after PR #2259
- Refresh ARCHITECTURE.md after PR #2259
- Refresh Dockerfile.decapod after PR #2259
- Record exact v0.179.1 reviews for issue #2179
- Reconcile VALIDATION for signed v0.180.0
- Reconcile SECURITY for signed v0.180.0
- Reconcile INTERFACES for signed v0.180.0
- Reconcile ARCHITECTURE for signed v0.180.0
- Record the rebased scope for issue #2179
- Integrate signed master after PR #2259
- Refresh .manifest.json after PR #2252
- Refresh VALIDATION.md after PR #2252
- Refresh SEMANTICS.md after PR #2252
- Refresh SECURITY.md after PR #2252
- Refresh README.md after PR #2252
- Refresh OPERATIONS.md after PR #2252
- Refresh INTERFACES.md after PR #2252
- Refresh INTENT.md after PR #2252
- Refresh ARCHITECTURE.md after PR #2252
- Refresh Dockerfile.decapod after PR #2252
- Record exact v0.179.1 reviews for issue #2179
- Reconcile VALIDATION for signed v0.179.1
- Reconcile SECURITY for signed v0.179.1
- Reconcile INTERFACES for signed v0.179.1
- Reconcile ARCHITECTURE for signed v0.179.1
- Record the rebased scope for issue #2179
- Integrate signed master after PR #2252
- Refresh .manifest.json for v0.178.0
- Refresh VALIDATION.md for v0.178.0
- Refresh SEMANTICS.md for v0.178.0
- Refresh SECURITY.md for v0.178.0
- Refresh README.md for v0.178.0
- Refresh OPERATIONS.md for v0.178.0
- Refresh INTERFACES.md for v0.178.0
- Refresh INTENT.md for v0.178.0
- Refresh ARCHITECTURE.md for v0.178.0
- Refresh Dockerfile.decapod for v0.178.0
- Record v0.178.0 reviews for issue #2179
- Reconcile VALIDATION for signed v0.178.0
- Reconcile SECURITY for signed v0.178.0
- Reconcile INTERFACES for signed v0.178.0
- Reconcile ARCHITECTURE for signed v0.178.0
- Record integrated scope for issue #2179
- Integrate signed v0.178.0 with the verified PR source
- Record tested evidence for #2179
- Refresh .manifest.json for v0.176.0
- Refresh VALIDATION.md for v0.176.0
- Refresh SEMANTICS.md for v0.176.0
- Refresh SECURITY.md for v0.176.0
- Refresh README.md for v0.176.0
- Refresh OPERATIONS.md for v0.176.0
- Refresh INTERFACES.md for v0.176.0
- Refresh INTENT.md for v0.176.0
- Refresh ARCHITECTURE.md for v0.176.0
- Refresh Dockerfile.decapod for v0.176.0
- Record cloud-evidence living-spec reviews
- Document cloud-evidence in SECURITY
- Document cloud-evidence in VALIDATION
- Document cloud-evidence in INTERFACES
- Document cloud-evidence in ARCHITECTURE
- Apply tested cloud-evidence change to cloud_security_evidence_2179.rs
- Apply tested cloud-evidence change to validate.rs
- Apply tested cloud-evidence change to action_admission.rs
- Record scoped work for cloud-evidence

## [0.180.4](https://github.com/DecapodLabs/decapod/compare/v0.180.3...v0.180.4) - 2026-12-07

### Added

- *(examples)* add standalone binary-free embedded_host Rust example ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(lib)* harden execute_library_rpc and add initialize/session library APIs ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(core)* export library_seam module ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(library)* add typed discovery, compatibility negotiation, and boundary hardening ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(todo)* add complete_task_for_actor with explicit actor and in-process validator ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(verify)* expose in-process completion validator collector for library callers ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(validate)* evaluate mandates for explicit caller agent_id without env leakage ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(interop)* register todo.add, todo.done, and todo.list in rpc_catalog ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(rpc)* add typed TodoAdd, TodoDone, and TodoList RPC parameter contracts ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))

### Fixed

- *(lib)* carry explicit agent_id in ReadinessInvocation to keep readiness seam canonical ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))

### Other

- Refresh .manifest.json after the patched release
- Refresh VALIDATION.md after the patched release
- Refresh SEMANTICS.md after the patched release
- Refresh SECURITY.md after the patched release
- Refresh README.md after the patched release
- Refresh OPERATIONS.md after the patched release
- Refresh INTERFACES.md after the patched release
- Refresh INTENT.md after the patched release
- Refresh ARCHITECTURE.md after the patched release
- Refresh Dockerfile.decapod after the patched release
- Record reviews of the patched release for issue #2214
- Reconcile VALIDATION for signed v0.180.3
- Reconcile SECURITY for signed v0.180.3
- Reconcile INTERFACES for signed v0.180.3
- Reconcile ARCHITECTURE for signed v0.180.3
- Record the rebased scope for issue #2214
- Integrate signed master after the patched release
- Refresh .manifest.json after PR #2264
- Refresh VALIDATION.md after PR #2264
- Refresh SEMANTICS.md after PR #2264
- Refresh SECURITY.md after PR #2264
- Refresh README.md after PR #2264
- Refresh OPERATIONS.md after PR #2264
- Refresh INTERFACES.md after PR #2264
- Refresh INTENT.md after PR #2264
- Refresh ARCHITECTURE.md after PR #2264
- Refresh Dockerfile.decapod after PR #2264
- Record exact v0.180.2 reviews for issue #2214
- Reconcile VALIDATION for signed v0.180.2
- Reconcile SECURITY for signed v0.180.2
- Reconcile INTERFACES for signed v0.180.2
- Reconcile ARCHITECTURE for signed v0.180.2
- Record the rebased scope for issue #2214
- Integrate signed master after PR #2264
- Refresh .manifest.json after PR #2262
- Refresh VALIDATION.md after PR #2262
- Refresh SEMANTICS.md after PR #2262
- Refresh SECURITY.md after PR #2262
- Refresh README.md after PR #2262
- Refresh OPERATIONS.md after PR #2262
- Refresh INTERFACES.md after PR #2262
- Refresh INTENT.md after PR #2262
- Refresh ARCHITECTURE.md after PR #2262
- Refresh Dockerfile.decapod after PR #2262
- Record rebased reviews for PR #2224
- Reconcile VALIDATION for signed v0.180.1
- Reconcile SECURITY for signed v0.180.1
- Reconcile INTERFACES for signed v0.180.1
- Reconcile ARCHITECTURE for signed v0.180.1
- Select the example reported by the current Cargo build (fixes #2254)
- Record integrated scope for PR #2224
- Integrate signed v0.180.1 after PR #2262
- Integrate signed master after PR #2261
- Merge origin/master v0.179.1 (9510281d2) into PR #2224
- Merge origin/master 24bdcd3e7 (PR #2243) into PR #2224
- Refresh managed Dockerfile.decapod and manifest for v0.178.0
- Merge origin/master v0.178.0 (0f27ba589) into PR #2224
- Refresh .manifest.json for v0.177.0
- Refresh VALIDATION.md for v0.177.0
- Refresh SEMANTICS.md for v0.177.0
- Refresh SECURITY.md for v0.177.0
- Refresh README.md for v0.177.0
- Refresh OPERATIONS.md for v0.177.0
- Refresh INTERFACES.md for v0.177.0
- Refresh INTENT.md for v0.177.0
- Refresh ARCHITECTURE.md for v0.177.0
- Refresh Dockerfile.decapod for v0.177.0
- Record v0.177.0 reviews for PR #2224
- Record combined native workspace and provider fixture coverage
- Reconcile VALIDATION for signed v0.177.0
- Reconcile SECURITY for signed v0.177.0
- Reconcile INTERFACES for signed v0.177.0
- Reconcile ARCHITECTURE for signed v0.177.0
- Integrate verified mod.rs for PR #2224
- Integrate verified workspace.rs for PR #2224
- Record integrated scope for PR #2224
- Integrate signed v0.177.0 with the verified PR source
- Refresh .manifest.json for v0.176.0
- Refresh VALIDATION.md for v0.176.0
- Refresh SEMANTICS.md for v0.176.0
- Refresh SECURITY.md for v0.176.0
- Refresh README.md for v0.176.0
- Refresh OPERATIONS.md for v0.176.0
- Refresh INTERFACES.md for v0.176.0
- Refresh INTENT.md for v0.176.0
- Refresh ARCHITECTURE.md for v0.176.0
- Refresh Dockerfile.decapod for v0.176.0
- Record v0.176.0 reviews for PR #2224
- Reconcile VALIDATION for signed v0.176.0
- Reconcile SECURITY for signed v0.176.0
- Reconcile INTERFACES for signed v0.176.0
- Reconcile ARCHITECTURE for signed v0.176.0
- Integrate verified workspace.rs for PR #2224
- Integrate verified native_embedding_2214.rs for PR #2224
- Integrate verified lib.rs for PR #2224
- Integrate verified embedded_host.rs for PR #2224
- Integrate verified command-contracts.md for PR #2224
- Record integrated scope for PR #2224
- Integrate signed v0.176.0 with the verified PR source
- Refresh .manifest.json for v0.175.3
- Refresh VALIDATION.md for v0.175.3
- Refresh SEMANTICS.md for v0.175.3
- Refresh SECURITY.md for v0.175.3
- Refresh README.md for v0.175.3
- Refresh OPERATIONS.md for v0.175.3
- Refresh INTERFACES.md for v0.175.3
- Refresh INTENT.md for v0.175.3
- Refresh ARCHITECTURE.md for v0.175.3
- Refresh Dockerfile.decapod for v0.175.3
- Record the v0.175.3 native embedding specification reviews
- Reconcile the VALIDATION contract on v0.175.3
- Reconcile the SEMANTICS contract on v0.175.3
- Reconcile the SECURITY contract on v0.175.3
- Reconcile the README contract on v0.175.3
- Reconcile the OPERATIONS contract on v0.175.3
- Reconcile the INTERFACES contract on v0.175.3
- Reconcile the INTENT contract on v0.175.3
- Reconcile the ARCHITECTURE contract on v0.175.3
- Verify native session ownership across linked worktrees
- Preserve the current session under competing native callers
- Record the embedded session isolation scope
- Integrate signed v0.175.3 for native embedding
- *(governance)* refresh INTERFACES, ARCHITECTURE, and SECURITY spec reviews for v0.175.2 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh VALIDATION.md for v0.175.2 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh SEMANTICS.md for v0.175.2 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh SECURITY.md for v0.175.2 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh README.md for v0.175.2 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh OPERATIONS.md for v0.175.2 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh INTERFACES.md for v0.175.2 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh INTENT.md for v0.175.2 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh ARCHITECTURE.md for v0.175.2 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh .manifest.json for v0.175.2 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh Dockerfile.decapod for v0.175.2 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(merge)* integrate origin/master 2633f01f8 (v0.175.2)
- *(governance)* refresh INTERFACES, ARCHITECTURE, and SECURITY spec reviews post-#2210 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh VALIDATION.md after #2210 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh SEMANTICS.md after #2210 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh SECURITY.md after #2210 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh README.md after #2210 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh OPERATIONS.md after #2210 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh INTERFACES.md after #2210 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh INTENT.md after #2210 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh ARCHITECTURE.md after #2210 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh .manifest.json after #2210 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(merge)* integrate origin/master c112b3ba4 ([#2210](https://github.com/DecapodLabs/decapod/pull/2210))
- *(governance)* refresh INTERFACES, ARCHITECTURE, and SECURITY spec reviews for v0.175.1 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh VALIDATION.md for v0.175.1 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh SEMANTICS.md for v0.175.1 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh SECURITY.md for v0.175.1 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh README.md for v0.175.1 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh OPERATIONS.md for v0.175.1 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh INTERFACES.md for v0.175.1 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh INTENT.md for v0.175.1 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh ARCHITECTURE.md for v0.175.1 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh .manifest.json for v0.175.1 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh Dockerfile.decapod for v0.175.1 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(merge)* integrate origin/master 14cdfdd4d (v0.175.1)
- *(governance)* refresh INTERFACES, ARCHITECTURE, and SECURITY spec reviews post-#2209 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh VALIDATION.md after #2209 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh SEMANTICS.md after #2209 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh SECURITY.md after #2209 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh README.md after #2209 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh OPERATIONS.md after #2209 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh INTERFACES.md after #2209 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh INTENT.md after #2209 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh ARCHITECTURE.md after #2209 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh .manifest.json after #2209 merge ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(merge)* integrate origin/master 13ac0c3f7 ([#2209](https://github.com/DecapodLabs/decapod/pull/2209))
- *(governance)* record INTERFACES, ARCHITECTURE, and SECURITY spec reviews ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh Dockerfile.decapod pin for v0.175.0 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh VALIDATION.md for v0.175.0 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh SEMANTICS.md for v0.175.0 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh SECURITY.md for v0.175.0 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh README.md for v0.175.0 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh OPERATIONS.md for v0.175.0 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh INTERFACES.md for v0.175.0 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh INTENT.md for v0.175.0 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh ARCHITECTURE.md for v0.175.0 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh .manifest.json for v0.175.0 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(merge)* integrate origin/master a9ebe414f (v0.175.0)
- *(managed)* refresh VALIDATION.md after integrating origin/master 14303813a ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh SEMANTICS.md after integrating origin/master 14303813a ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh SECURITY.md after integrating origin/master 14303813a ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh README.md after integrating origin/master 14303813a ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh OPERATIONS.md after integrating origin/master 14303813a ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh INTERFACES.md after integrating origin/master 14303813a ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh INTENT.md after integrating origin/master 14303813a ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh ARCHITECTURE.md after integrating origin/master 14303813a ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(managed)* refresh .manifest.json after integrating origin/master 14303813a ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(merge)* integrate origin/master 14303813a ([#2182](https://github.com/DecapodLabs/decapod/pull/2182))
- *(managed)* refresh Dockerfile.decapod pin for v0.174.4 ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(specs)* update VALIDATION.md for native Rust library seam ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(specs)* update SEMANTICS.md for native Rust library seam ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(specs)* update SECURITY.md for native Rust library seam ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(specs)* update README.md for native Rust library seam ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(specs)* update OPERATIONS.md for native Rust library seam ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(specs)* update INTERFACES.md for native Rust library seam ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(specs)* update INTENT.md for native Rust library seam ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(specs)* update ARCHITECTURE.md for native Rust library seam ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(specs)* update .manifest.json for native Rust library seam ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(agent)* sync command-contracts for TodoAdd, TodoDone, and TodoList RPCs ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))
- *(native-embed)* add 6-scenario conformance, parity, and overhead suite ([#2214](https://github.com/DecapodLabs/decapod/pull/2214))

## [0.180.3](https://github.com/DecapodLabs/decapod/compare/v0.180.2...v0.180.3) - 2026-12-07

### Other

- Refresh .manifest.json for the reviewed inventory
- Record the reviewed dependency inventory and required checks
- Bind the reviewed serde_json inventory to the required proof profile
- Record the required dependency inventory reconciliation
- Review operations for the Cargo and Bazel lock refresh
- Refresh .manifest.json for the patched dependency
- Refresh VALIDATION.md for the patched dependency
- Refresh SEMANTICS.md for the patched dependency
- Refresh SECURITY.md for the patched dependency
- Refresh README.md for the patched dependency
- Refresh OPERATIONS.md for the patched dependency
- Refresh INTERFACES.md for the patched dependency
- Refresh INTENT.md for the patched dependency
- Refresh ARCHITECTURE.md for the patched dependency
- Refresh Dockerfile.decapod for the patched dependency
- Record the dependency audit and compatibility evidence
- Regenerate the Bazel lockfile for serde_json 1.0.157
- Document the patched JSON dependency floor
- Resolve serde_json 1.0.157 in the Cargo lockfile
- Require the patched serde_json minimum in every dependency section
- Record the scope of the serde_json advisory fix

## [0.180.2](https://github.com/DecapodLabs/decapod/compare/v0.180.1...v0.180.2) - 2026-12-07

### Other

- Refresh .manifest.json after PR #2262
- Refresh VALIDATION.md after PR #2262
- Refresh SEMANTICS.md after PR #2262
- Refresh SECURITY.md after PR #2262
- Refresh README.md after PR #2262
- Refresh OPERATIONS.md after PR #2262
- Refresh INTERFACES.md after PR #2262
- Refresh INTENT.md after PR #2262
- Refresh ARCHITECTURE.md after PR #2262
- Refresh Dockerfile.decapod after PR #2262
- Record rebased reviews for PR #2227
- Reconcile VALIDATION for signed v0.180.1
- Reconcile SECURITY for signed v0.180.1
- Reconcile INTERFACES for signed v0.180.1
- Reconcile ARCHITECTURE for signed v0.180.1
- Record integrated scope for PR #2227
- Integrate signed v0.180.1 after PR #2262
- Integrate signed master after PR #2261
- Record post-merge v0.179.1 diff-fingerprint-bound spec reviews for PR #2227
- Merge origin/master v0.179.1 (9510281d2) into PR #2227
- Refresh .manifest.json after PR #2252
- Refresh VALIDATION.md after PR #2252
- Refresh SEMANTICS.md after PR #2252
- Refresh SECURITY.md after PR #2252
- Refresh README.md after PR #2252
- Refresh OPERATIONS.md after PR #2252
- Refresh INTERFACES.md after PR #2252
- Refresh INTENT.md after PR #2252
- Refresh ARCHITECTURE.md after PR #2252
- Record rebased reviews for PR #2227
- Reconcile VALIDATION for signed v0.179.0
- Reconcile SECURITY for signed v0.179.0
- Reconcile INTERFACES for signed v0.179.0
- Reconcile ARCHITECTURE for signed v0.179.0
- Record integrated scope for PR #2227
- Integrate signed master after PR #2252
- Record diff-fingerprint-bound spec reviews for PR #2227 against 24bdcd3e7
- Merge origin/master 24bdcd3e7 (PR #2243) into PR #2227
- Refresh .manifest.json for v0.178.0
- Refresh VALIDATION.md for v0.178.0
- Refresh SEMANTICS.md for v0.178.0
- Refresh SECURITY.md for v0.178.0
- Refresh README.md for v0.178.0
- Refresh OPERATIONS.md for v0.178.0
- Refresh INTERFACES.md for v0.178.0
- Refresh INTENT.md for v0.178.0
- Refresh ARCHITECTURE.md for v0.178.0
- Refresh Dockerfile.decapod for v0.178.0
- Record v0.178.0 reviews for PR #2227
- Reconcile VALIDATION for signed v0.178.0
- Reconcile SECURITY for signed v0.178.0
- Reconcile INTERFACES for signed v0.178.0
- Reconcile ARCHITECTURE for signed v0.178.0
- Record integrated scope for PR #2227
- Integrate signed v0.178.0 with the verified PR source
- Refresh .manifest.json for v0.177.0
- Refresh VALIDATION.md for v0.177.0
- Refresh SEMANTICS.md for v0.177.0
- Refresh SECURITY.md for v0.177.0
- Refresh README.md for v0.177.0
- Refresh OPERATIONS.md for v0.177.0
- Refresh INTERFACES.md for v0.177.0
- Refresh INTENT.md for v0.177.0
- Refresh ARCHITECTURE.md for v0.177.0
- Refresh Dockerfile.decapod for v0.177.0
- Record v0.177.0 reviews for PR #2227
- Reconcile VALIDATION for signed v0.177.0
- Reconcile SECURITY for signed v0.177.0
- Reconcile INTERFACES for signed v0.177.0
- Reconcile ARCHITECTURE for signed v0.177.0
- Record integrated scope for PR #2227
- Integrate signed v0.177.0 with the verified PR source
- Bind living-spec reviews to the observed material diff
- Refresh .manifest.json for v0.176.0
- Refresh VALIDATION.md for v0.176.0
- Refresh SEMANTICS.md for v0.176.0
- Refresh SECURITY.md for v0.176.0
- Refresh README.md for v0.176.0
- Refresh OPERATIONS.md for v0.176.0
- Refresh INTERFACES.md for v0.176.0
- Refresh INTENT.md for v0.176.0
- Refresh ARCHITECTURE.md for v0.176.0
- Refresh Dockerfile.decapod for v0.176.0
- Record v0.176.0 reviews for PR #2227
- Reconcile VALIDATION for signed v0.176.0
- Reconcile SECURITY for signed v0.176.0
- Reconcile INTERFACES for signed v0.176.0
- Reconcile ARCHITECTURE for signed v0.176.0
- Integrate verified spec_materiality_2217.rs for PR #2227
- Integrate verified input.rs for PR #2227
- Integrate verified project_specs.rs for PR #2227
- Record integrated scope for PR #2227
- Integrate signed v0.176.0 with the verified PR source
- Record fresh v0.175.2 spec reviews for #2217
- Refresh .manifest.json for v0.175.2
- Refresh VALIDATION.md for v0.175.2
- Refresh SEMANTICS.md for v0.175.2
- Refresh SECURITY.md for v0.175.2
- Refresh README.md for v0.175.2
- Refresh OPERATIONS.md for v0.175.2
- Refresh INTERFACES.md for v0.175.2
- Refresh INTENT.md for v0.175.2
- Refresh ARCHITECTURE.md for v0.175.2
- Refresh Dockerfile.decapod for v0.175.2
- Integrate origin/master (v0.175.2)
- Record fresh spec reviews after origin/master integration (c112b3ba4)
- Refresh .manifest.json after origin/master integration (c112b3ba4)
- Refresh VALIDATION.md after origin/master integration (c112b3ba4)
- Refresh SEMANTICS.md after origin/master integration (c112b3ba4)
- Refresh SECURITY.md after origin/master integration (c112b3ba4)
- Refresh README.md after origin/master integration (c112b3ba4)
- Refresh OPERATIONS.md after origin/master integration (c112b3ba4)
- Refresh INTERFACES.md after origin/master integration (c112b3ba4)
- Refresh INTENT.md after origin/master integration (c112b3ba4)
- Refresh ARCHITECTURE.md after origin/master integration (c112b3ba4)
- Integrate origin/master (c112b3ba4)
- Record fresh v0.175.1 spec reviews for #2217
- Refresh .manifest.json for v0.175.1
- Refresh VALIDATION.md for v0.175.1
- Refresh SEMANTICS.md for v0.175.1
- Refresh SECURITY.md for v0.175.1
- Refresh README.md for v0.175.1
- Refresh OPERATIONS.md for v0.175.1
- Refresh INTERFACES.md for v0.175.1
- Refresh INTENT.md for v0.175.1
- Refresh ARCHITECTURE.md for v0.175.1
- Refresh Dockerfile.decapod for v0.175.1
- Integrate origin/master (v0.175.1)
- Record fresh spec reviews after origin/master integration (13ac0c3f7)
- Refresh .manifest.json after origin/master integration (13ac0c3f7)
- Refresh VALIDATION.md after origin/master integration (13ac0c3f7)
- Refresh SEMANTICS.md after origin/master integration (13ac0c3f7)
- Refresh SECURITY.md after origin/master integration (13ac0c3f7)
- Refresh README.md after origin/master integration (13ac0c3f7)
- Refresh OPERATIONS.md after origin/master integration (13ac0c3f7)
- Refresh INTERFACES.md after origin/master integration (13ac0c3f7)
- Refresh INTENT.md after origin/master integration (13ac0c3f7)
- Refresh ARCHITECTURE.md after origin/master integration (13ac0c3f7)
- Integrate origin/master (13ac0c3f7)
- Record spec reviews, supported claims, and trajectory evidence for #2217
- Refresh .manifest.json for v0.175.0
- Refresh SEMANTICS.md for v0.175.0
- Refresh SECURITY.md for v0.175.0
- Refresh README.md for v0.175.0
- Refresh OPERATIONS.md for v0.175.0
- Refresh INTENT.md for v0.175.0
- Document #2217 materiality and runbook retrieval verification results
- Document materiality review and scoped runbook capsule interfaces
- Document materiality evaluator and scoped runbook retrieval architecture
- Refresh Dockerfile.decapod for v0.175.0
- Add materiality, anti-falsification, staleness, and runbook capsule tests
- Record OPERATIONS.md review for provider material config fixture
- Update SpecReview unit test fixtures for reviewed_diff_fingerprint
- Permit specs, operations, and runbooks scopes in default capsule policy tiers
- Allow specs, operations, and runbooks scopes in context capsules
- Resolve scoped provenance-bound authored living spec and runbook sections
- Report fresh reviewed unchanged-with-reason attestations in intent reconciliation
- Wire remote publication and spec review checks to unified evaluator
- Wire workspace publication materiality gate to unified evaluator
- Wire validate material specs gate to unified materiality evaluator
- Wire pre-build validate to unified spec materiality evaluator
- Add unified spec materiality evaluator, contradiction guards, and section parser
- Add diff fingerprint and OPERATIONS.md review support to SpecReview
- Initialize governance journal for spec materiality ([#2217](https://github.com/DecapodLabs/decapod/pull/2217))

## [0.180.1](https://github.com/DecapodLabs/decapod/compare/v0.180.0...v0.180.1) - 2026-12-07

### Other

- Merge origin/master (PR #2250) and refresh v0.180.0 projections for #2255/#2256
- Refresh .manifest.json after PR #2242
- Refresh VALIDATION.md after PR #2242
- Refresh SEMANTICS.md after PR #2242
- Refresh SECURITY.md after PR #2242
- Refresh README.md after PR #2242
- Refresh OPERATIONS.md after PR #2242
- Refresh INTERFACES.md after PR #2242
- Refresh INTENT.md after PR #2242
- Refresh ARCHITECTURE.md after PR #2242
- Refresh Dockerfile.decapod after PR #2242
- Record rebased reviews for PR #2250
- Reconcile INTERFACES for signed v0.180.0
- Record integrated scope for PR #2250
- Integrate signed master after PR #2242
- Merge origin/master (v0.180.0) and refresh specs for #2255/#2256
- Format policy test and canonicalize CARGO_BIN_EXE_decapod for Bazel
- Merge origin/master and refresh specs for #2255/#2256
- Fix policy approval recovery operator context ([#2255](https://github.com/DecapodLabs/decapod/pull/2255)) and principal/--actor separation ([#2256](https://github.com/DecapodLabs/decapod/pull/2256))
- Refresh .manifest.json after release PR #2253
- Refresh VALIDATION.md after release PR #2253
- Refresh SEMANTICS.md after release PR #2253
- Refresh SECURITY.md after release PR #2253
- Refresh README.md after release PR #2253
- Refresh OPERATIONS.md after release PR #2253
- Refresh INTERFACES.md after release PR #2253
- Refresh INTENT.md after release PR #2253
- Refresh ARCHITECTURE.md after release PR #2253
- Refresh Dockerfile.decapod after release PR #2253
- Record rebased reviews for PR #2250
- Record integrated scope for PR #2250
- Integrate signed master after release PR #2253
- Refresh .manifest.json after PR #2252
- Refresh VALIDATION.md after PR #2252
- Refresh SEMANTICS.md after PR #2252
- Refresh SECURITY.md after PR #2252
- Refresh README.md after PR #2252
- Refresh OPERATIONS.md after PR #2252
- Refresh INTERFACES.md after PR #2252
- Refresh INTENT.md after PR #2252
- Refresh ARCHITECTURE.md after PR #2252
- Record rebased reviews for PR #2250
- Reconcile INTERFACES for signed v0.179.0
- Record integrated scope for PR #2250
- Integrate signed master after PR #2252
- Refresh .manifest.json for v0.179.0
- Refresh VALIDATION.md for v0.179.0
- Refresh SEMANTICS.md for v0.179.0
- Refresh SECURITY.md for v0.179.0
- Refresh README.md for v0.179.0
- Refresh OPERATIONS.md for v0.179.0
- Refresh INTERFACES.md for v0.179.0
- Refresh INTENT.md for v0.179.0
- Refresh ARCHITECTURE.md for v0.179.0
- Refresh Dockerfile.decapod for v0.179.0
- Record the v0.179.0 grant-readiness evidence and spec reviews
- Describe denied candidate grants in full workbranch validation
- Integrate signed v0.179.0 for publication grant readiness
- Refresh .manifest.json for v0.174.1
- Refresh VALIDATION.md for v0.174.1
- Refresh SEMANTICS.md for v0.174.1
- Refresh SECURITY.md for v0.174.1
- Refresh README.md for v0.174.1
- Refresh OPERATIONS.md for v0.174.1
- Refresh INTERFACES.md for v0.174.1
- Refresh INTENT.md for v0.174.1
- Refresh ARCHITECTURE.md for v0.174.1
- Refresh Dockerfile.decapod for v0.174.1
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.174.0
- Refresh VALIDATION.md for v0.174.0
- Refresh SEMANTICS.md for v0.174.0
- Refresh SECURITY.md for v0.174.0
- Refresh README.md for v0.174.0
- Refresh OPERATIONS.md for v0.174.0
- Refresh INTERFACES.md for v0.174.0
- Refresh INTENT.md for v0.174.0
- Refresh ARCHITECTURE.md for v0.174.0
- Refresh Dockerfile.decapod for v0.174.0
- Record the publication grant readiness spec reviews
- Document the full readiness publication grant blocker
- Exercise allowed and refused committed publication paths
- Check the effective grant before reporting publication readiness
- Record the verified publication grant readiness scope

## [0.180.0](https://github.com/DecapodLabs/decapod/compare/v0.179.1...v0.180.0) - 2026-12-06

### Other

- Refresh .manifest.json after release PR #2253
- Refresh VALIDATION.md after release PR #2253
- Refresh SEMANTICS.md after release PR #2253
- Refresh SECURITY.md after release PR #2253
- Refresh README.md after release PR #2253
- Refresh OPERATIONS.md after release PR #2253
- Refresh INTERFACES.md after release PR #2253
- Refresh INTENT.md after release PR #2253
- Refresh ARCHITECTURE.md after release PR #2253
- Refresh Dockerfile.decapod after release PR #2253
- Record rebased reviews for PR #2242
- Record integrated scope for PR #2242
- Integrate signed master after release PR #2253
- Refresh .manifest.json after PR #2252
- Refresh VALIDATION.md after PR #2252
- Refresh SEMANTICS.md after PR #2252
- Refresh SECURITY.md after PR #2252
- Refresh README.md after PR #2252
- Refresh OPERATIONS.md after PR #2252
- Refresh INTERFACES.md after PR #2252
- Refresh INTENT.md after PR #2252
- Refresh ARCHITECTURE.md after PR #2252
- Record rebased reviews for PR #2242
- Reconcile VALIDATION for signed v0.179.0
- Reconcile INTERFACES for signed v0.179.0
- Reconcile ARCHITECTURE for signed v0.179.0
- Record integrated scope for PR #2242
- Integrate signed master after PR #2252
- Refresh .manifest.json for v0.179.0
- Refresh VALIDATION.md for v0.179.0
- Refresh SEMANTICS.md for v0.179.0
- Refresh SECURITY.md for v0.179.0
- Refresh README.md for v0.179.0
- Refresh OPERATIONS.md for v0.179.0
- Refresh INTERFACES.md for v0.179.0
- Refresh INTENT.md for v0.179.0
- Refresh ARCHITECTURE.md for v0.179.0
- Refresh Dockerfile.decapod for v0.179.0
- Record v0.179.0 reviews for PR #2242
- Reconcile VALIDATION for signed v0.179.0
- Reconcile INTERFACES for signed v0.179.0
- Reconcile ARCHITECTURE for signed v0.179.0
- Record integrated scope for PR #2242
- Integrate signed v0.179.0 with the verified PR source
- Refresh .manifest.json for v0.178.0
- Refresh VALIDATION.md for v0.178.0
- Refresh SEMANTICS.md for v0.178.0
- Refresh SECURITY.md for v0.178.0
- Refresh README.md for v0.178.0
- Refresh OPERATIONS.md for v0.178.0
- Refresh INTERFACES.md for v0.178.0
- Refresh INTENT.md for v0.178.0
- Refresh ARCHITECTURE.md for v0.178.0
- Refresh Dockerfile.decapod for v0.178.0
- Record v0.178.0 reviews for PR #2242
- Reconcile VALIDATION for signed v0.178.0
- Reconcile INTERFACES for signed v0.178.0
- Reconcile ARCHITECTURE for signed v0.178.0
- Record integrated scope for PR #2242
- Integrate signed v0.178.0 with the verified PR source
- Refresh .manifest.json for v0.177.0
- Refresh VALIDATION.md for v0.177.0
- Refresh SEMANTICS.md for v0.177.0
- Refresh SECURITY.md for v0.177.0
- Refresh README.md for v0.177.0
- Refresh OPERATIONS.md for v0.177.0
- Refresh INTERFACES.md for v0.177.0
- Refresh INTENT.md for v0.177.0
- Refresh ARCHITECTURE.md for v0.177.0
- Refresh Dockerfile.decapod for v0.177.0
- Record v0.177.0 reviews for PR #2242
- Reconcile VALIDATION for signed v0.177.0
- Reconcile INTERFACES for signed v0.177.0
- Reconcile ARCHITECTURE for signed v0.177.0
- Record integrated scope for PR #2242
- Integrate signed v0.177.0 with the verified PR source
- Record tested evidence for #2194
- Refresh .manifest.json for v0.176.0
- Refresh VALIDATION.md for v0.176.0
- Refresh SEMANTICS.md for v0.176.0
- Refresh SECURITY.md for v0.176.0
- Refresh README.md for v0.176.0
- Refresh OPERATIONS.md for v0.176.0
- Refresh INTERFACES.md for v0.176.0
- Refresh INTENT.md for v0.176.0
- Refresh ARCHITECTURE.md for v0.176.0
- Refresh Dockerfile.decapod for v0.176.0
- Record health living-spec reviews
- Document health in VALIDATION
- Document health in INTERFACES
- Document health in ARCHITECTURE
- Apply tested health change to health_inspection_2194.rs
- Apply tested health change to lib.rs
- Apply tested health change to health.rs
- Record scoped work for health

## [0.179.1](https://github.com/DecapodLabs/decapod/compare/v0.179.0...v0.179.1) - 2026-12-06

### Fixed

- *(cloud)* keep native_task_version distinct from task_revision in custody checks ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))

### Other

- *(specs)* refresh managed spec manifest after origin/master 53e94f586 merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh VALIDATION.md attestation after origin/master 53e94f586 merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh SEMANTICS.md attestation after origin/master 53e94f586 merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh README.md attestation after origin/master 53e94f586 merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh OPERATIONS.md attestation after origin/master 53e94f586 merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh INTENT.md attestation after origin/master 53e94f586 merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh INTERFACES.md attestation after origin/master 53e94f586 merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh SECURITY.md attestation after origin/master 53e94f586 merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh ARCHITECTURE.md and spec reviews after origin/master 53e94f586 merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- Merge origin/master (53e94f586, PR #2240) into #2235
- *(specs)* refresh managed spec manifest for v0.179.0 ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh VALIDATION.md attestation for v0.179.0 ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh SEMANTICS.md attestation for v0.179.0 ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh README.md attestation for v0.179.0 ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh OPERATIONS.md attestation for v0.179.0 ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh INTENT.md attestation for v0.179.0 ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh INTERFACES.md attestation for v0.179.0 ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh SECURITY.md attestation for v0.179.0 ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh ARCHITECTURE.md attestation for v0.179.0 ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(release)* pin Dockerfile.decapod and spec reviews to v0.179.0 ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- Refresh .manifest.json for v0.179.0
- Refresh VALIDATION.md for v0.179.0
- Refresh SEMANTICS.md for v0.179.0
- Refresh SECURITY.md for v0.179.0
- Refresh README.md for v0.179.0
- Refresh OPERATIONS.md for v0.179.0
- Refresh INTERFACES.md for v0.179.0
- Refresh INTENT.md for v0.179.0
- Refresh ARCHITECTURE.md for v0.179.0
- Refresh Dockerfile.decapod for v0.179.0
- Record v0.179.0 reviews for PR #2240
- Reconcile VALIDATION for signed v0.179.0
- Reconcile INTERFACES for signed v0.179.0
- Reconcile ARCHITECTURE for signed v0.179.0
- Record integrated scope for PR #2240
- Integrate signed v0.179.0 with the verified PR source
- Merge origin/master (839a20520, v0.179.0) into #2235
- *(specs)* refresh managed spec manifest after origin/master merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh VALIDATION.md attestation after origin/master merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh SEMANTICS.md attestation after origin/master merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh README.md attestation after origin/master merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh OPERATIONS.md attestation after origin/master merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh INTENT.md attestation after origin/master merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh INTERFACES.md attestation after origin/master merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh SECURITY.md attestation after origin/master merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh ARCHITECTURE.md and spec reviews after origin/master merge ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- Merge origin/master (24bdcd3e7, PR #2243) into #2235
- *(specs)* refresh managed spec manifest for v0.178.0 ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(release)* pin Dockerfile.decapod to v0.178.0 ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh codebase attestation in VALIDATION.md ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh codebase attestation in SEMANTICS.md ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh codebase attestation in README.md ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh codebase attestation in OPERATIONS.md ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* refresh codebase attestation in INTENT.md ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* document CLOUD_CUSTODY_DRIFT counter diagnostics in INTERFACES.md ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* document fail-closed Cloud custody counter boundaries in SECURITY.md ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(specs)* document distinct Cloud native_task_version and task_revision counters in ARCHITECTURE.md ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- *(cloud)* cover distinct native_task_version and task_revision custody counters ([#2235](https://github.com/DecapodLabs/decapod/pull/2235))
- Refresh .manifest.json for v0.178.0
- Refresh VALIDATION.md for v0.178.0
- Refresh SEMANTICS.md for v0.178.0
- Refresh SECURITY.md for v0.178.0
- Refresh README.md for v0.178.0
- Refresh OPERATIONS.md for v0.178.0
- Refresh INTERFACES.md for v0.178.0
- Refresh INTENT.md for v0.178.0
- Refresh ARCHITECTURE.md for v0.178.0
- Refresh Dockerfile.decapod for v0.178.0
- Record v0.178.0 reviews for PR #2240
- Reconcile VALIDATION for signed v0.178.0
- Reconcile INTERFACES for signed v0.178.0
- Reconcile ARCHITECTURE for signed v0.178.0
- Record integrated scope for PR #2240
- Integrate signed v0.178.0 with the verified PR source
- Refresh .manifest.json for v0.177.0
- Refresh VALIDATION.md for v0.177.0
- Refresh SEMANTICS.md for v0.177.0
- Refresh SECURITY.md for v0.177.0
- Refresh README.md for v0.177.0
- Refresh OPERATIONS.md for v0.177.0
- Refresh INTERFACES.md for v0.177.0
- Refresh INTENT.md for v0.177.0
- Refresh ARCHITECTURE.md for v0.177.0
- Refresh Dockerfile.decapod for v0.177.0
- Record v0.177.0 reviews for PR #2240
- Reconcile VALIDATION for signed v0.177.0
- Reconcile INTERFACES for signed v0.177.0
- Reconcile ARCHITECTURE for signed v0.177.0
- Integrate verified lib.rs for PR #2240
- Integrate verified workspace.rs for PR #2240
- Record integrated scope for PR #2240
- Integrate signed v0.177.0 with the verified PR source
- Record the exercised contention proof claim
- Refresh .manifest.json for v0.176.0
- Refresh VALIDATION.md for v0.176.0
- Refresh SEMANTICS.md for v0.176.0
- Refresh SECURITY.md for v0.176.0
- Refresh README.md for v0.176.0
- Refresh OPERATIONS.md for v0.176.0
- Refresh INTERFACES.md for v0.176.0
- Refresh INTENT.md for v0.176.0
- Refresh ARCHITECTURE.md for v0.176.0
- Refresh Dockerfile.decapod for v0.176.0
- Record v0.176.0 reviews for PR #contention
- Reconcile VALIDATION for signed v0.176.0
- Reconcile INTERFACES for signed v0.176.0
- Reconcile ARCHITECTURE for signed v0.176.0
- Integrate signed v0.176.0 for the contention workstream
- Refresh .manifest.json for v0.175.4
- Refresh VALIDATION.md for v0.175.4
- Refresh SEMANTICS.md for v0.175.4
- Refresh SECURITY.md for v0.175.4
- Refresh README.md for v0.175.4
- Refresh OPERATIONS.md for v0.175.4
- Refresh INTERFACES.md for v0.175.4
- Refresh INTENT.md for v0.175.4
- Refresh ARCHITECTURE.md for v0.175.4
- Refresh Dockerfile.decapod for v0.175.4
- Record contention living-spec reviews
- Document verified contention scenarios
- Document contention interface behavior
- Update architecture for contention behavior
- Apply verified contention correction to concurrent_worktree_integration_1469.rs
- Apply verified contention correction to lib.rs
- Apply verified contention correction to workspace.rs
- Apply verified contention correction to migration.rs
- Apply verified contention correction to authoring.rs
- Record scope for contention fixes

## [0.179.0](https://github.com/DecapodLabs/decapod/compare/v0.178.0...v0.179.0) - 2026-12-06

### Other

- Refresh .manifest.json for v0.178.0
- Refresh VALIDATION.md for v0.178.0
- Refresh SEMANTICS.md for v0.178.0
- Refresh SECURITY.md for v0.178.0
- Refresh README.md for v0.178.0
- Refresh OPERATIONS.md for v0.178.0
- Refresh INTERFACES.md for v0.178.0
- Refresh INTENT.md for v0.178.0
- Refresh ARCHITECTURE.md for v0.178.0
- Refresh Dockerfile.decapod for v0.178.0
- Record v0.178.0 reviews for PR #2243
- Reconcile VALIDATION for signed v0.178.0
- Reconcile SECURITY for signed v0.178.0
- Reconcile INTERFACES for signed v0.178.0
- Reconcile INTENT for signed v0.178.0
- Reconcile ARCHITECTURE for signed v0.178.0
- Integrate verified cloud_client.rs for PR #2243
- Record the reviewed Cloud CLI inventory on the accepted release
- Record integrated scope for PR #2243
- Integrate signed v0.178.0 with the verified PR source
- Refresh .manifest.json for v0.177.0
- Refresh VALIDATION.md for v0.177.0
- Refresh SEMANTICS.md for v0.177.0
- Refresh SECURITY.md for v0.177.0
- Refresh README.md for v0.177.0
- Refresh OPERATIONS.md for v0.177.0
- Refresh INTERFACES.md for v0.177.0
- Refresh INTENT.md for v0.177.0
- Refresh ARCHITECTURE.md for v0.177.0
- Refresh Dockerfile.decapod for v0.177.0
- Record v0.177.0 reviews for PR #2243
- Reconcile VALIDATION for signed v0.177.0
- Reconcile SECURITY for signed v0.177.0
- Reconcile INTERFACES for signed v0.177.0
- Reconcile INTENT for signed v0.177.0
- Reconcile ARCHITECTURE for signed v0.177.0
- Record the reviewed Cloud CLI inventory on the accepted release
- Record integrated scope for PR #2243
- Integrate signed v0.177.0 with the verified PR source
- Refresh .manifest.json for v0.176.0
- Refresh VALIDATION.md for v0.176.0
- Refresh SEMANTICS.md for v0.176.0
- Refresh SECURITY.md for v0.176.0
- Refresh README.md for v0.176.0
- Refresh OPERATIONS.md for v0.176.0
- Refresh INTERFACES.md for v0.176.0
- Refresh INTENT.md for v0.176.0
- Refresh ARCHITECTURE.md for v0.176.0
- Refresh Dockerfile.decapod for v0.176.0
- Record v0.176.0 reviews for PR #2166
- Reconcile VALIDATION for signed v0.176.0
- Reconcile SECURITY for signed v0.176.0
- Reconcile INTERFACES for signed v0.176.0
- Reconcile INTENT for signed v0.176.0
- Reconcile ARCHITECTURE for signed v0.176.0
- Review exact GitHub Actions source inventory on v0.176.0
- Integrate signed v0.176.0 for the 2166 workstream
- Refresh .manifest.json for v0.175.3
- Refresh VALIDATION.md for v0.175.3
- Refresh SEMANTICS.md for v0.175.3
- Refresh SECURITY.md for v0.175.3
- Refresh README.md for v0.175.3
- Refresh OPERATIONS.md for v0.175.3
- Refresh INTERFACES.md for v0.175.3
- Refresh INTENT.md for v0.175.3
- Refresh ARCHITECTURE.md for v0.175.3
- Refresh Dockerfile.decapod for v0.175.3
- Record scope and specification reviews against v0.175.3
- Reapply the reviewed VALIDATION content on v0.175.3
- Reapply the reviewed SECURITY content on v0.175.3
- Reapply the reviewed INTERFACES content on v0.175.3
- Reapply the reviewed INTENT content on v0.175.3
- Reapply the reviewed ARCHITECTURE content on v0.175.3
- Review the v0.175.3 proof input inventory
- Integrate signed v0.175.3
- Refresh .manifest.json for the scoped Cloud CLI candidate
- Refresh VALIDATION.md for the scoped Cloud CLI candidate
- Refresh SEMANTICS.md for the scoped Cloud CLI candidate
- Refresh SECURITY.md for the scoped Cloud CLI candidate
- Refresh README.md for the scoped Cloud CLI candidate
- Refresh OPERATIONS.md for the scoped Cloud CLI candidate
- Refresh INTERFACES.md for the scoped Cloud CLI candidate
- Refresh INTENT.md for the scoped Cloud CLI candidate
- Refresh ARCHITECTURE.md for the scoped Cloud CLI candidate
- Refresh Dockerfile.decapod for the scoped Cloud CLI candidate
- Record the reviewed Cloud CLI specification and task grant
- Preserve the verified Cloud CLI specification in VALIDATION.md
- Preserve the verified Cloud CLI specification in SECURITY.md
- Preserve the verified Cloud CLI specification in INTERFACES.md
- Preserve the verified Cloud CLI specification in INTENT.md
- Preserve the verified Cloud CLI specification in ARCHITECTURE.md
- Carry reviewed Cloud CLI changes in cloud_admin_boundary.rs
- Carry reviewed Cloud CLI changes in lib.rs
- Carry reviewed Cloud CLI changes in rpc.rs
- Carry reviewed Cloud CLI changes in error.rs
- Carry reviewed Cloud CLI changes in cloud_client.rs
- Carry reviewed Cloud CLI changes in cloud_admin.rs
- Carry reviewed Cloud CLI changes in cli.rs
- Carry reviewed Cloud CLI changes in command-contracts.md
- Review the exact Cloud CLI proof source inventory
- Record verified Cloud CLI source and scoped publication intent

## [0.178.0](https://github.com/DecapodLabs/decapod/compare/v0.177.0...v0.178.0) - 2026-12-06

### Fixed

- *(test)* isolate XDG_DATA_HOME in cloud_cli_boundary for Linux CI runners ([#2234](https://github.com/DecapodLabs/decapod/pull/2234))
- *(policy,cloud)* add legacy repo-contract bootstrap recovery ([#2231](https://github.com/DecapodLabs/decapod/pull/2231)) and fix UUID-routed Cloud DPoP custody ([#2037](https://github.com/DecapodLabs/decapod/pull/2037))

### Other

- *(release)* refresh v0.177.0 Dockerfile pin and spec attestations ([#2234](https://github.com/DecapodLabs/decapod/pull/2234))
- Merge remote-tracking branch 'origin/master' into agent/antigravity-dm-v4/code_01m94ej25vy425hy-bootstrap-and-cloud-dpop
- Merge remote-tracking branch 'origin/master' into agent/antigravity-dm-v4/code_01m94ej25vy425hy-bootstrap-and-cloud-dpop
- *(specs)* refresh spec attestation after cloud_cli_boundary test isolation ([#2234](https://github.com/DecapodLabs/decapod/pull/2234))
- Merge origin/master (v0.176.0) and enforce cross-UUID Cloud custody, signer, and container relay isolation ([#2234](https://github.com/DecapodLabs/decapod/pull/2234))
- *(specs)* refresh 0.175.4 projections and spec reviews
- *(merge)* integrate origin/master v0.175.4 with spec reviews and checkpoint

## [0.177.0](https://github.com/DecapodLabs/decapod/compare/v0.176.0...v0.177.0) - 2026-12-06

### Other

- Refresh .manifest.json for v0.176.0
- Refresh VALIDATION.md for v0.176.0
- Refresh SEMANTICS.md for v0.176.0
- Refresh SECURITY.md for v0.176.0
- Refresh README.md for v0.176.0
- Refresh OPERATIONS.md for v0.176.0
- Refresh INTERFACES.md for v0.176.0
- Refresh INTENT.md for v0.176.0
- Refresh ARCHITECTURE.md for v0.176.0
- Refresh Dockerfile.decapod for v0.176.0
- Record v0.176.0 reviews for PR #2228
- Reconcile SECURITY for signed v0.176.0
- Reconcile INTERFACES for signed v0.176.0
- Reconcile ARCHITECTURE for signed v0.176.0
- Integrate verified external_workspace_2215.rs for PR #2228
- Integrate verified workspace.rs for PR #2228
- Integrate verified authoring.rs for PR #2228
- Record integrated scope for PR #2228
- Integrate signed v0.176.0 with the verified PR source
- Record updated spec reviews for v0.175.2
- Refresh .manifest.json for v0.175.2
- Refresh Dockerfile.decapod for v0.175.2
- Record updated spec reviews after 2633f01f8 merge
- Refresh .manifest.json after 2633f01f8 merge
- Refresh VALIDATION.md after 2633f01f8 merge
- Refresh SEMANTICS.md after 2633f01f8 merge
- Refresh SECURITY.md after 2633f01f8 merge
- Refresh README.md after 2633f01f8 merge
- Refresh OPERATIONS.md after 2633f01f8 merge
- Refresh INTERFACES.md after 2633f01f8 merge
- Refresh INTENT.md after 2633f01f8 merge
- Refresh ARCHITECTURE.md after 2633f01f8 merge
- Integrate signed v0.175.2
- Record updated spec reviews after c112b3ba4 merge
- Refresh .manifest.json after c112b3ba4 merge
- Refresh VALIDATION.md after c112b3ba4 merge
- Refresh SEMANTICS.md after c112b3ba4 merge
- Refresh SECURITY.md after c112b3ba4 merge
- Refresh README.md after c112b3ba4 merge
- Refresh OPERATIONS.md after c112b3ba4 merge
- Refresh INTERFACES.md after c112b3ba4 merge
- Refresh INTENT.md after c112b3ba4 merge
- Refresh ARCHITECTURE.md after c112b3ba4 merge
- Integrate origin/master c112b3ba4
- Record updated spec reviews for v0.175.1
- Refresh .manifest.json for v0.175.1
- Refresh VALIDATION.md for v0.175.1
- Refresh SEMANTICS.md for v0.175.1
- Refresh SECURITY.md for v0.175.1
- Refresh README.md for v0.175.1
- Refresh OPERATIONS.md for v0.175.1
- Refresh INTERFACES.md for v0.175.1
- Refresh INTENT.md for v0.175.1
- Refresh ARCHITECTURE.md for v0.175.1
- Refresh Dockerfile.decapod for v0.175.1
- Integrate signed v0.175.1
- Record updated spec reviews after 13ac0c3f7 merge
- Refresh .manifest.json attestation after 13ac0c3f7 merge
- Refresh VALIDATION.md attestation after 13ac0c3f7 merge
- Refresh SEMANTICS.md attestation after 13ac0c3f7 merge
- Refresh SECURITY.md attestation after 13ac0c3f7 merge
- Refresh README.md attestation after 13ac0c3f7 merge
- Refresh OPERATIONS.md attestation after 13ac0c3f7 merge
- Refresh INTERFACES.md attestation after 13ac0c3f7 merge
- Refresh INTENT.md attestation after 13ac0c3f7 merge
- Refresh ARCHITECTURE.md attestation after 13ac0c3f7 merge
- Integrate origin/master 13ac0c3f7
- Refresh VALIDATION.md fingerprint to 0146b96a ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Refresh SEMANTICS.md fingerprint to 0146b96a ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Refresh SECURITY.md fingerprint to 0146b96a ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Refresh README.md fingerprint to 0146b96a ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Refresh OPERATIONS.md fingerprint to 0146b96a ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Refresh INTERFACES.md fingerprint to 0146b96a ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Refresh INTENT.md fingerprint to 0146b96a ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Refresh ARCHITECTURE.md fingerprint to 0146b96a ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Refresh .manifest.json fingerprint to 0146b96a ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Record spec reviews for ARCHITECTURE, INTERFACES, and SECURITY ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Refresh managed specs manifest for v0.175.0 ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Refresh VALIDATION.md spec fingerprint for v0.175.0 ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Refresh SEMANTICS.md spec fingerprint for v0.175.0 ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Refresh README.md spec fingerprint for v0.175.0 ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Refresh OPERATIONS.md spec fingerprint for v0.175.0 ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Refresh INTENT.md spec fingerprint for v0.175.0 ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Document external workspace non-delegation and identity pinning invariants in SECURITY.md ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Document workspace attach/detach CLI and supported isolation modes in INTERFACES.md ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Document externally provisioned workspace custody and retirement boundaries in ARCHITECTURE.md ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Refresh Dockerfile.decapod for v0.175.0 ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Sync generated docs/agent/command-contracts.md via decapod docs build ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Add comprehensive positive and negative #2215 external workspace conformance tests
- Reconcile external_tracker_compatibility tests with explicit actor and [repo].external_tracker custody ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Add ownership_kind field to WorkspaceStatus fixture in verify_tests ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Align workspace diagnose authoring eligibility with admitted isolated workspaces ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Resolve bound worktree task from authoring_bindings before branch-name fallback ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Admit explicitly attached external worktrees in validate while failing closed on unattached ones ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Wire admitted external workspace predicate into CLI/RPC interlocks and dispatch ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Expose workspace attach and detach CLI subcommands ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Add external workspace attach/detach, admitted predicate, and prune ownership guardrail ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Add admit_external_authoring, detach_external_authoring, and binding-aware check_authoring ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Add ownership_kind and external_ref migrations to authoring_bindings ([#2215](https://github.com/DecapodLabs/decapod/pull/2215))
- Start #2215 PR governance journal bound to secu_01m92vspj3bnx811

## [0.176.0](https://github.com/DecapodLabs/decapod/compare/v0.175.4...v0.176.0) - 2026-12-06

### Other

- Refresh .manifest.json for v0.175.4
- Refresh VALIDATION.md for v0.175.4
- Refresh SEMANTICS.md for v0.175.4
- Refresh SECURITY.md for v0.175.4
- Refresh README.md for v0.175.4
- Refresh OPERATIONS.md for v0.175.4
- Refresh INTERFACES.md for v0.175.4
- Refresh INTENT.md for v0.175.4
- Refresh ARCHITECTURE.md for v0.175.4
- Refresh Dockerfile.decapod for v0.175.4
- Record v0.175.4 reviews for PR #2223
- Reconcile VALIDATION for signed v0.175.4
- Reconcile SEMANTICS for signed v0.175.4
- Reconcile SECURITY for signed v0.175.4
- Reconcile README for signed v0.175.4
- Reconcile OPERATIONS for signed v0.175.4
- Reconcile INTERFACES for signed v0.175.4
- Reconcile INTENT for signed v0.175.4
- Reconcile ARCHITECTURE for signed v0.175.4
- Integrate signed v0.175.4 with the verified PR source
- Refresh .manifest.json for v0.175.3
- Refresh VALIDATION.md for v0.175.3
- Refresh SEMANTICS.md for v0.175.3
- Refresh SECURITY.md for v0.175.3
- Refresh README.md for v0.175.3
- Refresh OPERATIONS.md for v0.175.3
- Refresh INTERFACES.md for v0.175.3
- Refresh INTENT.md for v0.175.3
- Refresh ARCHITECTURE.md for v0.175.3
- Refresh Dockerfile.decapod for v0.175.3
- Record the v0.175.3 headless delivery specification reviews
- Reconcile the VALIDATION contract on v0.175.3
- Reconcile the SEMANTICS contract on v0.175.3
- Reconcile the SECURITY contract on v0.175.3
- Reconcile the README contract on v0.175.3
- Reconcile the OPERATIONS contract on v0.175.3
- Reconcile the INTERFACES contract on v0.175.3
- Reconcile the INTENT contract on v0.175.3
- Reconcile the ARCHITECTURE contract on v0.175.3
- Verify that bare Git delivery refuses an unbound remote
- Require an accepted endpoint for bare Git delivery
- Record the accepted endpoint correction scope
- Integrate signed v0.175.3 for headless governance
- Record post-merge spec reviews for v0.175.2 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/specs/VALIDATION.md for v0.175.2 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/specs/SEMANTICS.md for v0.175.2 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/specs/SECURITY.md for v0.175.2 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/specs/README.md for v0.175.2 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/specs/OPERATIONS.md for v0.175.2 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/specs/INTERFACES.md for v0.175.2 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/specs/INTENT.md for v0.175.2 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/specs/ARCHITECTURE.md for v0.175.2 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/.manifest.json for v0.175.2 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Align managed Dockerfile.decapod pin to v0.175.2 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Merge origin/master 2633f01f8 (v0.175.2) into #2216
- Record post-merge spec reviews for c112b3ba4 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/specs/VALIDATION.md after merging c112b3ba4 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/specs/SEMANTICS.md after merging c112b3ba4 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/specs/SECURITY.md after merging c112b3ba4 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/specs/README.md after merging c112b3ba4 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/specs/OPERATIONS.md after merging c112b3ba4 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/specs/INTERFACES.md after merging c112b3ba4 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/specs/INTENT.md after merging c112b3ba4 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/specs/ARCHITECTURE.md after merging c112b3ba4 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Refresh .decapod/managed/.manifest.json after merging c112b3ba4 ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Merge origin/master c112b3ba4 ([#2210](https://github.com/DecapodLabs/decapod/pull/2210)) into #2216
- Record final content-bound spec reviews for ARCHITECTURE, INTERFACES, and SECURITY ([#2216](https://github.com/DecapodLabs/decapod/pull/2216))
- Update .decapod/managed/.manifest.json for #2216 on v0.175.1
- Update .decapod/managed/specs/VALIDATION.md for #2216 on v0.175.1
- Update .decapod/managed/specs/SEMANTICS.md for #2216 on v0.175.1
- Update .decapod/managed/specs/README.md for #2216 on v0.175.1
- Update .decapod/managed/specs/INTENT.md for #2216 on v0.175.1
- Update .decapod/managed/specs/OPERATIONS.md for #2216 on v0.175.1
- Update .decapod/managed/specs/SECURITY.md for #2216 on v0.175.1
- Update .decapod/managed/specs/INTERFACES.md for #2216 on v0.175.1
- Update .decapod/managed/specs/ARCHITECTURE.md for #2216 on v0.175.1
- Update docs/agent/command-contracts.md for #2216 on v0.175.1
- Update tests/headless_forge_interop_2216.rs for #2216 on v0.175.1
- Update tests/unit/core/validation_history_integration_tests.rs for #2216 on v0.175.1
- Update src/decapod/lib.rs for #2216 on v0.175.1
- Update src/decapod/core/interop.rs for #2216 on v0.175.1
- Update src/decapod/core/rpc.rs for #2216 on v0.175.1
- Update src/decapod/core/validate.rs for #2216 on v0.175.1
- Update src/decapod/core/validation_history.rs for #2216 on v0.175.1
- Update src/decapod/core/validation_runtime/repository_host.rs for #2216 on v0.175.1
- Update src/decapod/core/workspace.rs for #2216 on v0.175.1
- Update src/decapod/cli.rs for #2216 on v0.175.1
- Update .decapod/managed/Dockerfile.decapod for #2216 on v0.175.1
- Initialize governance plan and claims for #2216 on v0.175.1

## [0.175.4](https://github.com/DecapodLabs/decapod/compare/v0.175.3...v0.175.4) - 2026-12-06

### Other

- Refresh .manifest.json for v0.175.3
- Refresh VALIDATION.md for v0.175.3
- Refresh SEMANTICS.md for v0.175.3
- Refresh SECURITY.md for v0.175.3
- Refresh README.md for v0.175.3
- Refresh OPERATIONS.md for v0.175.3
- Refresh INTERFACES.md for v0.175.3
- Refresh INTENT.md for v0.175.3
- Refresh ARCHITECTURE.md for v0.175.3
- Refresh Dockerfile.decapod for v0.175.3
- Record v0.175.3 reviews for independent hosted consumer and library proof
- Review the v0.175.3 offline fixture workflow inputs
- Integrate signed v0.175.3
- Refresh .manifest.json for v0.175.2
- Refresh VALIDATION.md for v0.175.2
- Refresh SEMANTICS.md for v0.175.2
- Refresh SECURITY.md for v0.175.2
- Refresh README.md for v0.175.2
- Refresh OPERATIONS.md for v0.175.2
- Refresh INTERFACES.md for v0.175.2
- Refresh INTENT.md for v0.175.2
- Refresh ARCHITECTURE.md for v0.175.2
- Refresh Dockerfile.decapod for v0.175.2
- Record v0.175.2 reviews for independent hosted consumer and library proof
- Review the v0.175.2 offline fixture workflow inputs
- Integrate signed v0.175.2
- Refresh .manifest.json for v0.174.3
- Refresh VALIDATION.md for v0.174.3
- Refresh SEMANTICS.md for v0.174.3
- Refresh SECURITY.md for v0.174.3
- Refresh README.md for v0.174.3
- Refresh OPERATIONS.md for v0.174.3
- Refresh INTERFACES.md for v0.174.3
- Refresh INTENT.md for v0.174.3
- Refresh ARCHITECTURE.md for v0.174.3
- Refresh Dockerfile.decapod for v0.174.3
- Record v0.174.3 reviews for independent hosted consumer and library proof
- Review the v0.174.3 offline fixture workflow inputs
- Integrate signed v0.174.3
- Refresh .manifest.json for v0.174.1
- Refresh VALIDATION.md for v0.174.1
- Refresh SEMANTICS.md for v0.174.1
- Refresh SECURITY.md for v0.174.1
- Refresh README.md for v0.174.1
- Refresh OPERATIONS.md for v0.174.1
- Refresh INTERFACES.md for v0.174.1
- Refresh INTENT.md for v0.174.1
- Refresh ARCHITECTURE.md for v0.174.1
- Refresh Dockerfile.decapod for v0.174.1
- Record governance after accepted strict workbranch review
- Review the independent consumer proof inventory on v0.174.1
- Integrate current signed master
- Refresh .manifest.json for v0.174.0
- Refresh VALIDATION.md for v0.174.0
- Refresh SEMANTICS.md for v0.174.0
- Refresh SECURITY.md for v0.174.0
- Refresh README.md for v0.174.0
- Refresh OPERATIONS.md for v0.174.0
- Refresh INTERFACES.md for v0.174.0
- Refresh INTENT.md for v0.174.0
- Refresh ARCHITECTURE.md for v0.174.0
- Refresh Dockerfile.decapod for v0.174.0
- Record reviews for independent consumer proof
- Document independent Cloud consumer and Rust library checks
- Record the reviewed consumer workflow inventory
- Run Cloud consumer fixtures and full library proof independently
- Record the reviewed consumer proof activation

## [0.175.3](https://github.com/DecapodLabs/decapod/compare/v0.175.2...v0.175.3) - 2026-12-05

### Other

- Refresh .manifest.json for v0.175.2
- Refresh VALIDATION.md for v0.175.2
- Refresh SEMANTICS.md for v0.175.2
- Refresh SECURITY.md for v0.175.2
- Refresh README.md for v0.175.2
- Refresh OPERATIONS.md for v0.175.2
- Refresh INTERFACES.md for v0.175.2
- Refresh INTENT.md for v0.175.2
- Refresh ARCHITECTURE.md for v0.175.2
- Refresh Dockerfile.decapod for v0.175.2
- Record reviews for the GNU integration custody fixture
- Document GNU host requirements for the custody fixture
- Mark the GNU integration custody fixture on non-Linux hosts
- Record Apple Silicon and Linux custody fixture evidence

## [0.175.2](https://github.com/DecapodLabs/decapod/compare/v0.175.1...v0.175.2) - 2026-12-05

### Other

- Refresh .manifest.json for v0.175.1
- Refresh VALIDATION.md for v0.175.1
- Refresh SEMANTICS.md for v0.175.1
- Refresh SECURITY.md for v0.175.1
- Refresh README.md for v0.175.1
- Refresh OPERATIONS.md for v0.175.1
- Refresh INTERFACES.md for v0.175.1
- Refresh INTENT.md for v0.175.1
- Refresh ARCHITECTURE.md for v0.175.1
- Refresh Dockerfile.decapod for v0.175.1
- Record v0.175.1 reviews for the native proof fixture fix
- Review native proof fixture inputs on v0.175.1
- Integrate signed v0.175.1
- Refresh .manifest.json for v0.174.3
- Refresh VALIDATION.md for v0.174.3
- Refresh SEMANTICS.md for v0.174.3
- Refresh SECURITY.md for v0.174.3
- Refresh README.md for v0.174.3
- Refresh OPERATIONS.md for v0.174.3
- Refresh INTERFACES.md for v0.174.3
- Refresh INTENT.md for v0.174.3
- Refresh ARCHITECTURE.md for v0.174.3
- Refresh Dockerfile.decapod for v0.174.3
- Record v0.174.3 reviews for the native proof fixture fix
- Review native proof fixture inputs on v0.174.3
- Integrate signed v0.174.3
- Refresh .manifest.json for v0.174.2
- Refresh VALIDATION.md for v0.174.2
- Refresh SEMANTICS.md for v0.174.2
- Refresh SECURITY.md for v0.174.2
- Refresh README.md for v0.174.2
- Refresh OPERATIONS.md for v0.174.2
- Refresh INTERFACES.md for v0.174.2
- Refresh INTENT.md for v0.174.2
- Refresh ARCHITECTURE.md for v0.174.2
- Refresh Dockerfile.decapod for v0.174.2
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.174.1
- Refresh VALIDATION.md for v0.174.1
- Refresh SEMANTICS.md for v0.174.1
- Refresh SECURITY.md for v0.174.1
- Refresh README.md for v0.174.1
- Refresh OPERATIONS.md for v0.174.1
- Refresh INTERFACES.md for v0.174.1
- Refresh INTENT.md for v0.174.1
- Refresh ARCHITECTURE.md for v0.174.1
- Refresh Dockerfile.decapod for v0.174.1
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.174.0
- Refresh VALIDATION.md for v0.174.0
- Refresh SEMANTICS.md for v0.174.0
- Refresh SECURITY.md for v0.174.0
- Refresh README.md for v0.174.0
- Refresh OPERATIONS.md for v0.174.0
- Refresh INTERFACES.md for v0.174.0
- Refresh INTENT.md for v0.174.0
- Refresh ARCHITECTURE.md for v0.174.0
- Refresh Dockerfile.decapod for v0.174.0
- Record the native proof fixture spec reviews
- Document canonical temporary roots for native proof tests
- Canonicalize native proof fixture temporary roots
- Record the scoped native proof fixture recovery

## [0.175.1](https://github.com/DecapodLabs/decapod/compare/v0.175.0...v0.175.1) - 2026-12-05

### Other

- Refresh .manifest.json for v0.175.0
- Refresh VALIDATION.md for v0.175.0
- Refresh SEMANTICS.md for v0.175.0
- Refresh SECURITY.md for v0.175.0
- Refresh README.md for v0.175.0
- Refresh OPERATIONS.md for v0.175.0
- Refresh INTERFACES.md for v0.175.0
- Refresh INTENT.md for v0.175.0
- Refresh ARCHITECTURE.md for v0.175.0
- Refresh Dockerfile.decapod for v0.175.0
- Record v0.175.0 reviews for hosted concurrency fixtures
- Review hosted concurrency fixture inputs on v0.175.0
- Integrate signed v0.175.0
- Refresh .manifest.json for v0.174.3
- Refresh VALIDATION.md for v0.174.3
- Refresh SEMANTICS.md for v0.174.3
- Refresh SECURITY.md for v0.174.3
- Refresh README.md for v0.174.3
- Refresh OPERATIONS.md for v0.174.3
- Refresh INTERFACES.md for v0.174.3
- Refresh INTENT.md for v0.174.3
- Refresh ARCHITECTURE.md for v0.174.3
- Refresh Dockerfile.decapod for v0.174.3
- Record v0.174.3 reviews for hosted concurrency fixtures
- Review hosted concurrency fixture inputs on v0.174.3
- Integrate signed v0.174.3
- Refresh .manifest.json for v0.174.2
- Refresh VALIDATION.md for v0.174.2
- Refresh SEMANTICS.md for v0.174.2
- Refresh SECURITY.md for v0.174.2
- Refresh README.md for v0.174.2
- Refresh OPERATIONS.md for v0.174.2
- Refresh INTERFACES.md for v0.174.2
- Refresh INTENT.md for v0.174.2
- Refresh ARCHITECTURE.md for v0.174.2
- Refresh Dockerfile.decapod for v0.174.2
- Record governance after accepted strict workbranch review
- Review the hosted Gatling proof inventory on v0.174.2
- Integrate current signed master
- Declare the concurrency module in Gatling Bazel inputs
- Refresh .manifest.json for v0.174.1
- Refresh VALIDATION.md for v0.174.1
- Refresh SEMANTICS.md for v0.174.1
- Refresh SECURITY.md for v0.174.1
- Refresh README.md for v0.174.1
- Refresh OPERATIONS.md for v0.174.1
- Refresh INTERFACES.md for v0.174.1
- Refresh INTENT.md for v0.174.1
- Refresh ARCHITECTURE.md for v0.174.1
- Refresh Dockerfile.decapod for v0.174.1
- Record governance after accepted strict workbranch review
- Review the hosted Gatling proof inventory on v0.174.1
- Integrate current signed master
- Refresh .manifest.json for v0.174.0
- Refresh VALIDATION.md for v0.174.0
- Refresh SEMANTICS.md for v0.174.0
- Refresh SECURITY.md for v0.174.0
- Refresh README.md for v0.174.0
- Refresh OPERATIONS.md for v0.174.0
- Refresh INTERFACES.md for v0.174.0
- Refresh INTENT.md for v0.174.0
- Refresh ARCHITECTURE.md for v0.174.0
- Refresh Dockerfile.decapod for v0.174.0
- Record reviews for hosted concurrency qualification
- Document the hosted concurrency qualification path
- Record the reviewed Gatling source inventory
- Verify that model-only changes select every Gatling shard
- Select Gatling when the bounded concurrency model changes
- Declare the Gatling concurrency test source to Bazel
- Run the bounded concurrency cases through Gatling
- Tie model availability and retention assumptions to Local broker source
- Record the bounded concurrency hosted-proof plan

## [0.175.0](https://github.com/DecapodLabs/decapod/compare/v0.174.4...v0.175.0) - 2026-12-05

### Added

- *(cli/rpc)* align CloudAuthDiagnostic failure_class and DactylError mapping across CLI and RPC ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(rpc)* distinguish resource_limit, maintenance, service_unavailable, state_conflict, and unknown_mutation_outcome ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(cloud_todo_operation)* attach CloudFailureClass, retry_after_seconds, and readback_required diagnostics ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(cloud_workspace)* separate read retry budget and operation-aware errors on Cloud relay ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(cloud_proof)* wire ReadRetryPolicy on read_control and CloudResponseMetadata diagnostics ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(dactyl)* attach bounded read retry budget on managed Cloud connections ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(propodus)* parse bounded Retry-After, distinguish maintenance/limits, and bound GET retries ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(cloud_project)* preserve read/write classification and stable request ID on unknown creation outcomes ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(cloud_admin)* thread CloudResponseMetadata into admin transport diagnostics ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(cloud)* wire dactyl-db 0.25.0 outcome classes, metadata, ReadRetryPolicy, and session preservation ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(error)* add CloudFailureClass and compact bounded retry diagnostics ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))

### Fixed

- *(propodus)* preserve machine session phrasing in 401 authentication diagnostic ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))

### Other

- Refresh .manifest.json for v0.174.4
- Refresh VALIDATION.md for v0.174.4
- Refresh SEMANTICS.md for v0.174.4
- Refresh SECURITY.md for v0.174.4
- Refresh README.md for v0.174.4
- Refresh OPERATIONS.md for v0.174.4
- Refresh INTERFACES.md for v0.174.4
- Refresh INTENT.md for v0.174.4
- Refresh ARCHITECTURE.md for v0.174.4
- Refresh Dockerfile.decapod for v0.174.4
- Record Cloud resilience reviews on v0.174.4
- Review Cloud resilience proof inputs on v0.174.4
- Integrate signed v0.174.4
- Refresh .manifest.json for v0.174.3
- Refresh VALIDATION.md for v0.174.3
- Refresh SEMANTICS.md for v0.174.3
- Refresh SECURITY.md for v0.174.3
- Refresh README.md for v0.174.3
- Refresh OPERATIONS.md for v0.174.3
- Refresh INTERFACES.md for v0.174.3
- Refresh INTENT.md for v0.174.3
- Refresh ARCHITECTURE.md for v0.174.3
- Refresh Dockerfile.decapod for v0.174.3
- Record the Cloud resilience specification reviews
- Review Cloud resilience proof inventory on v0.174.3
- Record Cloud resilience against accepted task resource handling
- Integrate current signed master
- Refresh .manifest.json for v0.174.2
- Refresh VALIDATION.md for v0.174.2
- Refresh SEMANTICS.md for v0.174.2
- Refresh SECURITY.md for v0.174.2
- Refresh README.md for v0.174.2
- Refresh OPERATIONS.md for v0.174.2
- Refresh INTERFACES.md for v0.174.2
- Refresh INTENT.md for v0.174.2
- Refresh ARCHITECTURE.md for v0.174.2
- Refresh Dockerfile.decapod for v0.174.2
- Record the Cloud resilience specification reviews
- Exercise ambiguous results from transient Cloud responses
- Preserve readback for uncertain Cloud effects
- Review the Dactyl Cloud proof inventory on v0.174.2
- Record the uncertain Cloud mutation reconciliation proof
- Integrate current signed master
- *(governance)* update spec reviews and checkpoint after #2077 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh VALIDATION.md after #2077 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh SEMANTICS.md after #2077 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh SECURITY.md after #2077 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh README.md after #2077 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh OPERATIONS.md after #2077 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh INTERFACES.md after #2077 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh INTENT.md after #2077 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh ARCHITECTURE.md after #2077 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh .manifest.json after #2077 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(merge)* integrate origin/master cc8659cca ([#2077](https://github.com/DecapodLabs/decapod/pull/2077))
- *(governance)* update spec reviews and checkpoint after supabase-consumer fixes ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh VALIDATION.md after supabase-consumer fixes ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh SEMANTICS.md after supabase-consumer fixes ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh SECURITY.md after supabase-consumer fixes ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh README.md after supabase-consumer fixes ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh OPERATIONS.md after supabase-consumer fixes ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh INTERFACES.md after supabase-consumer fixes ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh INTENT.md after supabase-consumer fixes ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh ARCHITECTURE.md after supabase-consumer fixes ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh .manifest.json after supabase-consumer fixes ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(release)* update dactyl-db 0.25.0 version and lockfile checksum in release_dependency_policy ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(governance)* update spec reviews and checkpoint for v0.173.10 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh VALIDATION.md for v0.173.10 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh SEMANTICS.md for v0.173.10 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh SECURITY.md for v0.173.10 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh README.md for v0.173.10 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh OPERATIONS.md for v0.173.10 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh INTERFACES.md for v0.173.10 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh INTENT.md for v0.173.10 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh ARCHITECTURE.md for v0.173.10 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh Dockerfile.decapod for v0.173.10 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh .manifest.json for v0.173.10 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(config)* update reviewed_sources_digest for v0.173.10 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(merge)* integrate origin/master b3dc52a09 (v0.173.10)
- *(governance)* update spec reviews and checkpoint after #2134 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh VALIDATION.md after #2134 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh SEMANTICS.md after #2134 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh SECURITY.md after #2134 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh README.md after #2134 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh OPERATIONS.md after #2134 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh INTERFACES.md after #2134 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh INTENT.md after #2134 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh ARCHITECTURE.md after #2134 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh .manifest.json after #2134 merge ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(merge)* integrate origin/master 74011cad4 ([#2134](https://github.com/DecapodLabs/decapod/pull/2134))
- *(governance)* record spec reviews and final #2163 checkpoint on v0.173.9
- *(managed)* refresh .manifest.json for v0.173.9 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh SEMANTICS.md attestation for v0.173.9 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(managed)* refresh README.md attestation for v0.173.9 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(specs)* update VALIDATION.md for #2163 cloud resilience and v0.173.9
- *(specs)* update SECURITY.md for #2163 cloud resilience and v0.173.9
- *(specs)* update OPERATIONS.md for #2163 cloud resilience and v0.173.9
- *(specs)* update INTERFACES.md for #2163 cloud resilience and v0.173.9
- *(specs)* update ARCHITECTURE.md for #2163 cloud resilience and v0.173.9
- *(specs)* update INTENT.md for #2163 cloud resilience and v0.173.9
- *(managed)* refresh Dockerfile.decapod for v0.173.9 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(config)* update reviewed_sources_digest for dactyl-db 0.25.0 on v0.173.9 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(cloud)* add cloud_resilience_2163 integration suite ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(cloud)* document temporary Cloud unavailability, failure classes, and recovery contract ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(bazel)* sync MODULE.bazel.lock for dactyl-db 0.25.0 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(deps)* lock dactyl-db 0.25.0 for v0.173.9 ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(deps)* bump dactyl-db to =0.25.0 for cloud resilience ([#2163](https://github.com/DecapodLabs/decapod/pull/2163))
- *(governance)* initialize #2163 workstream journal on v0.173.9

## [0.174.4](https://github.com/DecapodLabs/decapod/compare/v0.174.3...v0.174.4) - 2026-12-05

### Other

- Refresh .manifest.json for v0.174.3
- Refresh VALIDATION.md for v0.174.3
- Refresh SEMANTICS.md for v0.174.3
- Refresh SECURITY.md for v0.174.3
- Refresh README.md for v0.174.3
- Refresh OPERATIONS.md for v0.174.3
- Refresh INTERFACES.md for v0.174.3
- Refresh INTENT.md for v0.174.3
- Refresh ARCHITECTURE.md for v0.174.3
- Refresh Dockerfile.decapod for v0.174.3
- Record v0.174.3 reviews for the macOS Bazel build fix
- Review macOS Bazel build inputs on v0.174.3
- Integrate signed v0.174.3
- Refresh .manifest.json for v0.174.2
- Refresh VALIDATION.md for v0.174.2
- Refresh SEMANTICS.md for v0.174.2
- Refresh SECURITY.md for v0.174.2
- Refresh README.md for v0.174.2
- Refresh OPERATIONS.md for v0.174.2
- Refresh INTERFACES.md for v0.174.2
- Refresh INTENT.md for v0.174.2
- Refresh ARCHITECTURE.md for v0.174.2
- Refresh Dockerfile.decapod for v0.174.2
- Record reviews for macOS Bazel Rust tools
- Review macOS Bazel build inventory on v0.174.2
- Integrate signed v0.174.2
- Document the macOS Bazel Rust tool settings
- Review the macOS Bazel build inventory
- Preserve debug sections in macOS Bazel Rust tools
- Record the macOS Bazel build repair scope

## [0.174.3](https://github.com/DecapodLabs/decapod/compare/v0.174.2...v0.174.3) - 2026-12-05

### Other

- Refresh .manifest.json for v0.174.2
- Refresh VALIDATION.md for v0.174.2
- Refresh SEMANTICS.md for v0.174.2
- Refresh SECURITY.md for v0.174.2
- Refresh README.md for v0.174.2
- Refresh OPERATIONS.md for v0.174.2
- Refresh INTERFACES.md for v0.174.2
- Refresh INTENT.md for v0.174.2
- Refresh ARCHITECTURE.md for v0.174.2
- Refresh Dockerfile.decapod for v0.174.2
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.174.1
- Refresh VALIDATION.md for v0.174.1
- Refresh SEMANTICS.md for v0.174.1
- Refresh SECURITY.md for v0.174.1
- Refresh README.md for v0.174.1
- Refresh OPERATIONS.md for v0.174.1
- Refresh INTERFACES.md for v0.174.1
- Refresh INTENT.md for v0.174.1
- Refresh ARCHITECTURE.md for v0.174.1
- Refresh Dockerfile.decapod for v0.174.1
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.174.0
- Refresh VALIDATION.md for v0.174.0
- Refresh SEMANTICS.md for v0.174.0
- Refresh SECURITY.md for v0.174.0
- Refresh README.md for v0.174.0
- Refresh OPERATIONS.md for v0.174.0
- Refresh INTERFACES.md for v0.174.0
- Refresh INTENT.md for v0.174.0
- Refresh ARCHITECTURE.md for v0.174.0
- Refresh Dockerfile.decapod for v0.174.0
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.173.18
- Refresh VALIDATION.md for v0.173.18
- Refresh SEMANTICS.md for v0.173.18
- Refresh SECURITY.md for v0.173.18
- Refresh README.md for v0.173.18
- Refresh OPERATIONS.md for v0.173.18
- Refresh INTERFACES.md for v0.173.18
- Refresh INTENT.md for v0.173.18
- Refresh ARCHITECTURE.md for v0.173.18
- Refresh Dockerfile.decapod for v0.173.18
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.173.3
- Refresh VALIDATION.md for v0.173.3
- Refresh SEMANTICS.md for v0.173.3
- Refresh SECURITY.md for v0.173.3
- Refresh README.md for v0.173.3
- Refresh OPERATIONS.md for v0.173.3
- Refresh INTERFACES.md for v0.173.3
- Refresh INTENT.md for v0.173.3
- Refresh ARCHITECTURE.md for v0.173.3
- Refresh Dockerfile.decapod for v0.173.3
- Integrate current signed master
- Refresh .manifest.json for v0.173.2
- Refresh VALIDATION.md for v0.173.2
- Refresh SEMANTICS.md for v0.173.2
- Refresh SECURITY.md for v0.173.2
- Refresh README.md for v0.173.2
- Refresh OPERATIONS.md for v0.173.2
- Refresh INTERFACES.md for v0.173.2
- Refresh INTENT.md for v0.173.2
- Refresh ARCHITECTURE.md for v0.173.2
- Refresh Dockerfile.decapod for v0.173.2
- Integrate current signed master
- Integrate current signed master
- Refresh .manifest.json for v0.173.0
- Refresh VALIDATION.md for v0.173.0
- Refresh SEMANTICS.md for v0.173.0
- Refresh SECURITY.md for v0.173.0
- Refresh README.md for v0.173.0
- Refresh OPERATIONS.md for v0.173.0
- Refresh INTERFACES.md for v0.173.0
- Refresh INTENT.md for v0.173.0
- Refresh ARCHITECTURE.md for v0.173.0
- Integrate current signed master
- Refresh the Cloud claim proof in VALIDATION.md
- Refresh the Cloud claim proof in SEMANTICS.md
- Refresh the Cloud claim proof in SECURITY.md
- Refresh the Cloud claim proof in README.md
- Refresh the Cloud claim proof in OPERATIONS.md
- Refresh the Cloud claim proof in INTERFACES.md
- Refresh the Cloud claim proof in INTENT.md
- Refresh the Cloud claim proof in ARCHITECTURE.md
- Refresh the Cloud claim proof in .manifest.json
- Refresh the Cloud claim workspace image for 0.173.0
- Integrate signed Decapod 0.173.0 for Cloud claim diagnostics
- Refresh the accepted-base proof projection for .decapod/managed/specs/VALIDATION.md
- Refresh the accepted-base proof projection for .decapod/managed/specs/SEMANTICS.md
- Refresh the accepted-base proof projection for .decapod/managed/specs/SECURITY.md
- Refresh the accepted-base proof projection for .decapod/managed/specs/README.md
- Refresh the accepted-base proof projection for .decapod/managed/specs/OPERATIONS.md
- Refresh the accepted-base proof projection for .decapod/managed/specs/INTERFACES.md
- Refresh the accepted-base proof projection for .decapod/managed/specs/INTENT.md
- Refresh the accepted-base proof projection for .decapod/managed/specs/ARCHITECTURE.md
- Refresh the accepted-base proof projection for .decapod/managed/.manifest.json
- Integrate the accepted snapshot projection preflight
- Refresh the Cloud claim proof in VALIDATION.md
- Refresh the Cloud claim proof in SEMANTICS.md
- Refresh the Cloud claim proof in SECURITY.md
- Refresh the Cloud claim proof in README.md
- Refresh the Cloud claim proof in OPERATIONS.md
- Refresh the Cloud claim proof in INTERFACES.md
- Refresh the Cloud claim proof in INTENT.md
- Refresh the Cloud claim proof in ARCHITECTURE.md
- Refresh the Cloud claim proof in .manifest.json
- Refresh the Cloud claim workspace image for 0.172.3
- Integrate signed Decapod 0.172.3 for Cloud claim diagnostics
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Integrate current signed master
- Record current Cloud claim refusal spec reviews
- Refresh claim refusal proof in .manifest.json
- Refresh claim refusal proof in SEMANTICS.md
- Refresh claim refusal proof in README.md
- Refresh claim refusal proof in OPERATIONS.md
- Refresh claim refusal proof in INTENT.md
- Refresh claim refusal proof in VALIDATION.md
- Refresh claim refusal proof in SECURITY.md
- Refresh claim refusal proof in INTERFACES.md
- Refresh claim refusal proof in ARCHITECTURE.md
- Refresh managed specification inventory
- Refresh managed semantics attestation
- Refresh managed contract map attestation
- Refresh managed operations attestation
- Refresh managed intent attestation
- Align the managed workspace image with the accepted release
- Record the ordinary claimant regression
- Preserve repository scope on contention
- Document the Cloud claim contention diagnostic
- Describe managed resource claim diagnostics
- Prove known resource contention through the ordinary CLI
- Preserve typed resource refusal in the Cloud claim path

## [0.174.2](https://github.com/DecapodLabs/decapod/compare/v0.174.1...v0.174.2) - 2026-12-05

### Other

- Record spec reviews for #2191 against v0.174.1 (966fcd14f)
- Refresh GEMINI.md for v0.174.1
- Refresh CODEX.md for v0.174.1
- Refresh CLAUDE.md for v0.174.1
- Refresh AGENTS.md for v0.174.1
- Refresh VALIDATION.md for v0.174.1
- Refresh SEMANTICS.md for v0.174.1
- Refresh SECURITY.md for v0.174.1
- Refresh README.md for v0.174.1
- Refresh OPERATIONS.md for v0.174.1
- Refresh INTERFACES.md for v0.174.1
- Refresh INTENT.md for v0.174.1
- Refresh ARCHITECTURE.md for v0.174.1
- Refresh Dockerfile.decapod for v0.174.1
- Refresh .manifest.json for v0.174.1
- Integrate current signed master (966fcd14f, v0.174.1)
- Record spec reviews for #2191 against af045f5e8 (v0.174.0)
- Refresh VALIDATION.md after merging origin/master (af045f5e8)
- Refresh SEMANTICS.md after merging origin/master (af045f5e8)
- Refresh SECURITY.md after merging origin/master (af045f5e8)
- Refresh README.md after merging origin/master (af045f5e8)
- Refresh OPERATIONS.md after merging origin/master (af045f5e8)
- Refresh INTERFACES.md after merging origin/master (af045f5e8)
- Refresh INTENT.md after merging origin/master (af045f5e8)
- Refresh ARCHITECTURE.md after merging origin/master (af045f5e8)
- Refresh .manifest.json after merging origin/master (af045f5e8)
- Integrate current signed master (af045f5e8)
- Record spec reviews for #2191 against v0.174.0 (1a64a6c27)
- Refresh GEMINI.md for v0.174.0
- Refresh CODEX.md for v0.174.0
- Refresh CLAUDE.md for v0.174.0
- Refresh AGENTS.md for v0.174.0
- Refresh VALIDATION.md for v0.174.0
- Refresh SEMANTICS.md for v0.174.0
- Refresh SECURITY.md for v0.174.0
- Refresh README.md for v0.174.0
- Refresh OPERATIONS.md for v0.174.0
- Refresh INTERFACES.md for v0.174.0
- Refresh INTENT.md for v0.174.0
- Refresh ARCHITECTURE.md for v0.174.0
- Refresh Dockerfile.decapod for v0.174.0
- Refresh .manifest.json for v0.174.0
- Integrate current signed master (1a64a6c27, v0.174.0)
- Record spec reviews for #2191 against v0.173.18 (54097bd66)
- Refresh GEMINI.md for v0.173.18
- Refresh CODEX.md for v0.173.18
- Refresh CLAUDE.md for v0.173.18
- Refresh AGENTS.md for v0.173.18
- Refresh VALIDATION.md for v0.173.18
- Refresh SEMANTICS.md for v0.173.18
- Refresh SECURITY.md for v0.173.18
- Refresh README.md for v0.173.18
- Refresh OPERATIONS.md for v0.173.18
- Refresh INTERFACES.md for v0.173.18
- Refresh INTENT.md for v0.173.18
- Refresh ARCHITECTURE.md for v0.173.18
- Refresh Dockerfile.decapod for v0.173.18
- Refresh .manifest.json for v0.173.18
- Integrate current signed master (54097bd66, v0.173.18)
- Record post-merge spec reviews for #2191 against 983e46d6c
- Refresh VALIDATION.md after merging origin/master (983e46d6c)
- Refresh SEMANTICS.md after merging origin/master (983e46d6c)
- Refresh SECURITY.md after merging origin/master (983e46d6c)
- Refresh README.md after merging origin/master (983e46d6c)
- Refresh OPERATIONS.md after merging origin/master (983e46d6c)
- Refresh INTERFACES.md after merging origin/master (983e46d6c)
- Refresh INTENT.md after merging origin/master (983e46d6c)
- Refresh ARCHITECTURE.md after merging origin/master (983e46d6c)
- Refresh .manifest.json after merging origin/master (983e46d6c)
- Integrate current signed master (983e46d6c)
- Record spec reviews and trajectory evidence for #2191
- Refresh .manifest.json for v0.173.17 ([#2191](https://github.com/DecapodLabs/decapod/pull/2191))
- Refresh SEMANTICS.md attestation for v0.173.17
- Refresh SECURITY.md attestation for v0.173.17
- Refresh specs README.md attestation for v0.173.17
- Refresh OPERATIONS.md attestation for v0.173.17
- Refresh INTENT.md attestation for v0.173.17
- Update VALIDATION.md for #2191 contract and test proofs
- Update INTERFACES.md for #2191 managed AGENTS.md contract
- Update ARCHITECTURE.md for #2191 shared-substrate AGENTS.md template
- Refresh Dockerfile.decapod for v0.173.17
- Regenerate CODEX.md for v0.173.17
- Regenerate GEMINI.md for v0.173.17
- Regenerate CLAUDE.md for v0.173.17
- Regenerate AGENTS.md for v0.173.17 ([#2191](https://github.com/DecapodLabs/decapod/pull/2191))
- Align entrypoint_correctness living-specs phrasing assertion with #2191
- Update canonical AGENTS.md template for shared-substrate consultation ([#2191](https://github.com/DecapodLabs/decapod/pull/2191))
- Initialize PR governance plan, trajectory, and claim for #2191

## [0.174.1](https://github.com/DecapodLabs/decapod/compare/v0.174.0...v0.174.1) - 2026-12-05

### Other

- Refresh .manifest.json for v0.174.0
- Refresh VALIDATION.md for v0.174.0
- Refresh SEMANTICS.md for v0.174.0
- Refresh SECURITY.md for v0.174.0
- Refresh README.md for v0.174.0
- Refresh OPERATIONS.md for v0.174.0
- Refresh INTERFACES.md for v0.174.0
- Refresh INTENT.md for v0.174.0
- Refresh ARCHITECTURE.md for v0.174.0
- Refresh Dockerfile.decapod for v0.174.0
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.173.18
- Refresh VALIDATION.md for v0.173.18
- Refresh SEMANTICS.md for v0.173.18
- Refresh SECURITY.md for v0.173.18
- Refresh README.md for v0.173.18
- Refresh OPERATIONS.md for v0.173.18
- Refresh INTERFACES.md for v0.173.18
- Refresh INTENT.md for v0.173.18
- Refresh ARCHITECTURE.md for v0.173.18
- Refresh Dockerfile.decapod for v0.173.18
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.173.17
- Refresh VALIDATION.md for v0.173.17
- Refresh SEMANTICS.md for v0.173.17
- Refresh SECURITY.md for v0.173.17
- Refresh README.md for v0.173.17
- Refresh OPERATIONS.md for v0.173.17
- Refresh INTERFACES.md for v0.173.17
- Refresh INTENT.md for v0.173.17
- Refresh ARCHITECTURE.md for v0.173.17
- Refresh Dockerfile.decapod for v0.173.17
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.173.16
- Refresh VALIDATION.md for v0.173.16
- Refresh SEMANTICS.md for v0.173.16
- Refresh SECURITY.md for v0.173.16
- Refresh README.md for v0.173.16
- Refresh OPERATIONS.md for v0.173.16
- Refresh INTERFACES.md for v0.173.16
- Refresh INTENT.md for v0.173.16
- Refresh ARCHITECTURE.md for v0.173.16
- Refresh Dockerfile.decapod for v0.173.16
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.173.15
- Refresh VALIDATION.md for v0.173.15
- Refresh SEMANTICS.md for v0.173.15
- Refresh SECURITY.md for v0.173.15
- Refresh README.md for v0.173.15
- Refresh OPERATIONS.md for v0.173.15
- Refresh INTERFACES.md for v0.173.15
- Refresh INTENT.md for v0.173.15
- Refresh ARCHITECTURE.md for v0.173.15
- Refresh Dockerfile.decapod for v0.173.15
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.173.14
- Refresh VALIDATION.md for v0.173.14
- Refresh SEMANTICS.md for v0.173.14
- Refresh SECURITY.md for v0.173.14
- Refresh README.md for v0.173.14
- Refresh OPERATIONS.md for v0.173.14
- Refresh INTERFACES.md for v0.173.14
- Refresh INTENT.md for v0.173.14
- Refresh ARCHITECTURE.md for v0.173.14
- Refresh Dockerfile.decapod for v0.173.14
- Record the Local lease reconciliation spec reviews
- Document regressions for expired and revoked leases
- Document lease readbacks for unassigned tasks
- Describe the session cleanup lease transition
- Document the Local session lease outcome
- Cover historical work claims with orphaned deadlines
- Verify persisted lease transitions during session cleanup
- Omit stale deadlines on unassigned work claims
- Clear Local lease metadata during session cleanup
- Record the scoped Local session lease repair

## [0.174.0](https://github.com/DecapodLabs/decapod/compare/v0.173.18...v0.174.0) - 2026-12-05

### Added

- *(native_proof)* add Budget::git_stream_stdout for bounded Git blob streaming
- *(bounded_process)* stream bounded stdout with strict EOF drain

### Fixed

- *(native_proof)* stream large Git blobs in prepare_snapshot with bounded memory

### Other

- *(governance)* record v0.173.18 spec reviews for consolidated PR #2187
- *(decapod)* refresh VALIDATION.md for Decapod 0.173.18
- *(decapod)* refresh SEMANTICS.md for Decapod 0.173.18
- *(decapod)* refresh SECURITY.md for Decapod 0.173.18
- *(decapod)* refresh README.md for Decapod 0.173.18
- *(decapod)* refresh OPERATIONS.md for Decapod 0.173.18
- *(decapod)* refresh INTERFACES.md for Decapod 0.173.18
- *(decapod)* refresh INTENT.md for Decapod 0.173.18
- *(decapod)* refresh ARCHITECTURE.md for Decapod 0.173.18
- *(decapod)* refresh Dockerfile.decapod for Decapod 0.173.18
- *(decapod)* refresh .manifest.json for Decapod 0.173.18
- integrate accepted origin/master v0.173.18 (54097bd66)
- *(governance)* record post-983e46d6c spec reviews for consolidated PR #2187
- *(specs)* refresh VALIDATION.md projection after 983e46d6c merge
- *(specs)* refresh SEMANTICS.md projection after 983e46d6c merge
- *(specs)* refresh SECURITY.md projection after 983e46d6c merge
- *(specs)* refresh README.md projection after 983e46d6c merge
- *(specs)* refresh OPERATIONS.md projection after 983e46d6c merge
- *(specs)* refresh INTERFACES.md projection after 983e46d6c merge
- *(specs)* refresh INTENT.md projection after 983e46d6c merge
- *(specs)* refresh ARCHITECTURE.md projection after 983e46d6c merge
- *(specs)* refresh .manifest.json projection after 983e46d6c merge
- integrate accepted origin/master (983e46d6c)
- *(governance)* record v0.173.17 spec reviews for consolidated PR #2187
- *(decapod)* refresh VALIDATION.md for Decapod 0.173.17
- *(decapod)* refresh SEMANTICS.md for Decapod 0.173.17
- *(decapod)* refresh SECURITY.md for Decapod 0.173.17
- *(decapod)* refresh README.md for Decapod 0.173.17
- *(decapod)* refresh OPERATIONS.md for Decapod 0.173.17
- *(decapod)* refresh INTERFACES.md for Decapod 0.173.17
- *(decapod)* refresh INTENT.md for Decapod 0.173.17
- *(decapod)* refresh ARCHITECTURE.md for Decapod 0.173.17
- *(decapod)* refresh Dockerfile.decapod for Decapod 0.173.17
- *(decapod)* refresh .manifest.json for Decapod 0.173.17
- integrate accepted origin/master v0.173.17 (9d2ae1de5)
- *(governance)* record post-f99afa25c spec reviews for consolidated PR #2187
- *(specs)* refresh VALIDATION.md projection after f99afa25c merge
- *(specs)* refresh SEMANTICS.md projection after f99afa25c merge
- *(specs)* refresh SECURITY.md projection after f99afa25c merge
- *(specs)* refresh README.md projection after f99afa25c merge
- *(specs)* refresh OPERATIONS.md projection after f99afa25c merge
- *(specs)* refresh INTERFACES.md projection after f99afa25c merge
- *(specs)* refresh INTENT.md projection after f99afa25c merge
- *(specs)* refresh ARCHITECTURE.md projection after f99afa25c merge
- *(specs)* refresh .manifest.json projection after f99afa25c merge
- integrate accepted origin/master (f99afa25c)
- *(governance)* record consolidated #2174 claim, v0.173.16 spec reviews, and verification trajectory
- *(decapod)* refresh VALIDATION.md for Decapod 0.173.16
- *(decapod)* refresh SEMANTICS.md for Decapod 0.173.16
- *(decapod)* refresh SECURITY.md for Decapod 0.173.16
- *(decapod)* refresh README.md for Decapod 0.173.16
- *(decapod)* refresh OPERATIONS.md for Decapod 0.173.16
- *(decapod)* refresh INTERFACES.md for Decapod 0.173.16
- *(decapod)* refresh INTENT.md for Decapod 0.173.16
- *(decapod)* refresh ARCHITECTURE.md for Decapod 0.173.16
- *(decapod)* refresh Dockerfile.decapod for Decapod 0.173.16
- *(decapod)* refresh .manifest.json for Decapod 0.173.16
- *(specs)* document blob streaming and #2174 concurrency verification in VALIDATION.md
- *(specs)* document composed concurrency safety invariants in SECURITY.md ([#2174](https://github.com/DecapodLabs/decapod/pull/2174))
- *(specs)* document concurrency qualification interface in INTERFACES.md ([#2174](https://github.com/DecapodLabs/decapod/pull/2174))
- *(specs)* document bounded executable concurrency qualification model in ARCHITECTURE.md ([#2174](https://github.com/DecapodLabs/decapod/pull/2174))
- integrate accepted origin/master v0.173.16 (62e532506)
- *(concurrency)* qualify composed governance transitions with bounded state-machine checks ([#2174](https://github.com/DecapodLabs/decapod/pull/2174))
- integrate accepted origin/master v0.173.15 (b3a090003)
- *(governance)* record v0.173.13 spec reviews for snapshot blob streaming
- *(decapod)* refresh VALIDATION.md for Decapod 0.173.13
- *(decapod)* refresh SEMANTICS.md for Decapod 0.173.13
- *(decapod)* refresh SECURITY.md for Decapod 0.173.13
- *(decapod)* refresh README.md for Decapod 0.173.13
- *(decapod)* refresh OPERATIONS.md for Decapod 0.173.13
- *(decapod)* refresh INTERFACES.md for Decapod 0.173.13
- *(decapod)* refresh INTENT.md for Decapod 0.173.13
- *(decapod)* refresh ARCHITECTURE.md for Decapod 0.173.13
- *(decapod)* refresh Dockerfile.decapod for Decapod 0.173.13
- *(decapod)* refresh .manifest.json for Decapod 0.173.13
- integrate accepted origin/master v0.173.13 (681c64476)
- *(governance)* record post-13c58d261 spec reviews for snapshot blob streaming
- *(specs)* refresh VALIDATION.md projection after 13c58d261 merge
- *(specs)* refresh SEMANTICS.md projection after 13c58d261 merge
- *(specs)* refresh SECURITY.md projection after 13c58d261 merge
- *(specs)* refresh README.md projection after 13c58d261 merge
- *(specs)* refresh OPERATIONS.md projection after 13c58d261 merge
- *(specs)* refresh INTERFACES.md projection after 13c58d261 merge
- *(specs)* refresh INTENT.md projection after 13c58d261 merge
- *(specs)* refresh ARCHITECTURE.md projection after 13c58d261 merge
- *(specs)* refresh .manifest.json projection after 13c58d261 merge
- integrate accepted origin/master (13c58d261)
- *(governance)* record v0.173.12 spec reviews for snapshot blob streaming
- *(decapod)* refresh VALIDATION.md for Decapod 0.173.12
- *(decapod)* refresh SEMANTICS.md for Decapod 0.173.12
- *(decapod)* refresh SECURITY.md for Decapod 0.173.12
- *(decapod)* refresh README.md for Decapod 0.173.12
- *(decapod)* refresh OPERATIONS.md for Decapod 0.173.12
- *(decapod)* refresh INTERFACES.md for Decapod 0.173.12
- *(decapod)* refresh INTENT.md for Decapod 0.173.12
- *(decapod)* refresh ARCHITECTURE.md for Decapod 0.173.12
- *(decapod)* refresh Dockerfile.decapod for Decapod 0.173.12
- *(decapod)* refresh .manifest.json for Decapod 0.173.12
- integrate accepted origin/master v0.173.12 (6c64f633a)
- *(governance)* record post-merge spec reviews for snapshot blob streaming
- *(specs)* refresh VALIDATION.md projection after origin/master merge
- *(specs)* refresh SEMANTICS.md projection after origin/master merge
- *(specs)* refresh SECURITY.md projection after origin/master merge
- *(specs)* refresh README.md projection after origin/master merge
- *(specs)* refresh OPERATIONS.md projection after origin/master merge
- *(specs)* refresh INTERFACES.md projection after origin/master merge
- *(specs)* refresh INTENT.md projection after origin/master merge
- *(specs)* refresh ARCHITECTURE.md projection after origin/master merge
- *(specs)* refresh .manifest.json projection after origin/master merge
- integrate accepted origin/master (83330722d) into snapshot blob streaming
- *(decapod)* refresh Dockerfile.decapod for Decapod 0.173.11
- *(governance)* record spec reviews, supported claim, and local verification trajectory
- *(specs)* refresh VALIDATION.md projection
- *(specs)* refresh SEMANTICS.md projection
- *(specs)* refresh README.md projection
- *(specs)* refresh OPERATIONS.md projection
- *(specs)* refresh INTENT.md projection
- *(specs)* refresh .manifest.json projection
- *(specs)* document fail-closed blob streaming guarantees in SECURITY.md
- *(specs)* document streaming interfaces in INTERFACES.md
- *(specs)* document bounded snapshot blob streaming in ARCHITECTURE.md
- *(native_proof)* verify large blob streaming, overlap secret scan, budget, and truncated read fail-closed
- *(governance)* initialize PR plan, claim, and trajectory for snapshot blob streaming

## [0.173.18](https://github.com/DecapodLabs/decapod/compare/v0.173.17...v0.173.18) - 2026-12-05

### Other

- Refresh .manifest.json for v0.173.17
- Refresh VALIDATION.md for v0.173.17
- Refresh SEMANTICS.md for v0.173.17
- Refresh SECURITY.md for v0.173.17
- Refresh README.md for v0.173.17
- Refresh OPERATIONS.md for v0.173.17
- Refresh INTERFACES.md for v0.173.17
- Refresh INTENT.md for v0.173.17
- Refresh ARCHITECTURE.md for v0.173.17
- Refresh Dockerfile.decapod for v0.173.17
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.173.3
- Refresh VALIDATION.md for v0.173.3
- Refresh SEMANTICS.md for v0.173.3
- Refresh SECURITY.md for v0.173.3
- Refresh README.md for v0.173.3
- Refresh OPERATIONS.md for v0.173.3
- Refresh INTERFACES.md for v0.173.3
- Refresh INTENT.md for v0.173.3
- Refresh ARCHITECTURE.md for v0.173.3
- Refresh Dockerfile.decapod for v0.173.3
- Integrate current signed master
- Refresh .manifest.json for v0.173.2
- Refresh VALIDATION.md for v0.173.2
- Refresh SEMANTICS.md for v0.173.2
- Refresh SECURITY.md for v0.173.2
- Refresh README.md for v0.173.2
- Refresh OPERATIONS.md for v0.173.2
- Refresh INTERFACES.md for v0.173.2
- Refresh INTENT.md for v0.173.2
- Refresh ARCHITECTURE.md for v0.173.2
- Refresh Dockerfile.decapod for v0.173.2
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Refresh Dockerfile.decapod for v0.171.7
- Integrate the accepted v0.171.7 baseline
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile PR #2087 with accepted Local knowledge custody
- Refresh the managed specification manifest for v0.171.3
- Refresh the semantics contract snapshot
- Refresh the security contract snapshot
- Refresh the specification overview snapshot
- Refresh the operations contract snapshot
- Refresh the interfaces contract snapshot
- Refresh the intent contract snapshot
- Refresh the architecture contract snapshot
- Refresh the managed Dockerfile for v0.171.3
- Refresh the validation contract snapshot for v0.171.3
- Review v0.171.3 proof sources for selective Local knowledge retrieval
- Reconcile selective Local knowledge retrieval with accepted v0.171.3
- Record the candidate spec review against current master
- Reconcile the candidate with the accepted task-branch fix
- Record exact Local retrieval spec and evidence review
- Attest .manifest.json for Local knowledge filtering
- Attest VALIDATION.md for Local knowledge filtering
- Attest SEMANTICS.md for Local knowledge filtering
- Attest SECURITY.md for Local knowledge filtering
- Attest README.md for Local knowledge filtering
- Attest OPERATIONS.md for Local knowledge filtering
- Attest INTENT.md for Local knowledge filtering
- Attest ARCHITECTURE.md for Local knowledge filtering
- Document explicit no-term Local retrieval
- Test explicit no-term and omitted knowledge queries
- Keep explicit no-term knowledge queries selective

## [0.173.17](https://github.com/DecapodLabs/decapod/compare/v0.173.16...v0.173.17) - 2026-12-04

### Other

- Refresh .manifest.json for v0.173.16
- Refresh VALIDATION.md for v0.173.16
- Refresh SEMANTICS.md for v0.173.16
- Refresh SECURITY.md for v0.173.16
- Refresh README.md for v0.173.16
- Refresh OPERATIONS.md for v0.173.16
- Refresh INTERFACES.md for v0.173.16
- Refresh INTENT.md for v0.173.16
- Refresh ARCHITECTURE.md for v0.173.16
- Refresh Dockerfile.decapod for v0.173.16
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.173.3
- Refresh VALIDATION.md for v0.173.3
- Refresh SEMANTICS.md for v0.173.3
- Refresh SECURITY.md for v0.173.3
- Refresh README.md for v0.173.3
- Refresh OPERATIONS.md for v0.173.3
- Refresh INTERFACES.md for v0.173.3
- Refresh INTENT.md for v0.173.3
- Refresh ARCHITECTURE.md for v0.173.3
- Refresh Dockerfile.decapod for v0.173.3
- Integrate current signed master
- Refresh .manifest.json for v0.173.2
- Refresh VALIDATION.md for v0.173.2
- Refresh SEMANTICS.md for v0.173.2
- Refresh SECURITY.md for v0.173.2
- Refresh README.md for v0.173.2
- Refresh OPERATIONS.md for v0.173.2
- Refresh INTERFACES.md for v0.173.2
- Refresh INTENT.md for v0.173.2
- Refresh ARCHITECTURE.md for v0.173.2
- Refresh Dockerfile.decapod for v0.173.2
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Refresh Dockerfile.decapod for v0.171.7
- Integrate the accepted v0.171.7 baseline
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile PR #2092 with accepted Local knowledge custody
- Refresh the managed specification manifest for v0.171.3
- Refresh the semantics contract snapshot
- Refresh the security contract snapshot
- Refresh the specification overview snapshot
- Refresh the operations contract snapshot
- Refresh the interfaces contract snapshot
- Refresh the intent contract snapshot
- Refresh the architecture contract snapshot
- Refresh the managed Dockerfile for v0.171.3
- Refresh the validation contract snapshot for v0.171.3
- Review v0.171.3 proof sources for typed advisory-context expiry
- Reconcile typed advisory-context expiry with accepted v0.171.3
- Record the candidate spec review against current master
- Reconcile the candidate with the accepted task-branch fix
- Record current Local temporal context verification
- Reconcile Local temporal context with accepted master
- Record Local context deadline verification
- Attest .manifest.json for Local context deadlines
- Attest VALIDATION.md for Local context deadlines
- Attest SEMANTICS.md for Local context deadlines
- Attest SECURITY.md for Local context deadlines
- Attest README.md for Local context deadlines
- Attest OPERATIONS.md for Local context deadlines
- Attest INTERFACES.md for Local context deadlines
- Attest INTENT.md for Local context deadlines
- Attest ARCHITECTURE.md for Local context deadlines
- Specify the Local context temporal freshness bound
- Describe the effective bounds used in Local context
- Record the Local context freshness intent
- Verify context refresh at scoped temporal transitions
- Bound Local context freshness by effective decision windows

## [0.173.16](https://github.com/DecapodLabs/decapod/compare/v0.173.15...v0.173.16) - 2026-12-04

### Other

- Refresh .manifest.json for v0.173.15
- Refresh VALIDATION.md for v0.173.15
- Refresh SEMANTICS.md for v0.173.15
- Refresh SECURITY.md for v0.173.15
- Refresh README.md for v0.173.15
- Refresh OPERATIONS.md for v0.173.15
- Refresh INTERFACES.md for v0.173.15
- Refresh INTENT.md for v0.173.15
- Refresh ARCHITECTURE.md for v0.173.15
- Refresh Dockerfile.decapod for v0.173.15
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.173.3
- Refresh VALIDATION.md for v0.173.3
- Refresh SEMANTICS.md for v0.173.3
- Refresh SECURITY.md for v0.173.3
- Refresh README.md for v0.173.3
- Refresh OPERATIONS.md for v0.173.3
- Refresh INTERFACES.md for v0.173.3
- Refresh INTENT.md for v0.173.3
- Refresh ARCHITECTURE.md for v0.173.3
- Refresh Dockerfile.decapod for v0.173.3
- Integrate current signed master
- Refresh .manifest.json for v0.173.2
- Refresh VALIDATION.md for v0.173.2
- Refresh SEMANTICS.md for v0.173.2
- Refresh SECURITY.md for v0.173.2
- Refresh README.md for v0.173.2
- Refresh OPERATIONS.md for v0.173.2
- Refresh INTERFACES.md for v0.173.2
- Refresh INTENT.md for v0.173.2
- Refresh ARCHITECTURE.md for v0.173.2
- Refresh Dockerfile.decapod for v0.173.2
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Refresh Dockerfile.decapod for v0.171.7
- Integrate the accepted v0.171.7 baseline
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile PR #2086 with accepted Local knowledge custody
- Refresh the managed specification manifest for v0.171.3
- Refresh the semantics contract snapshot
- Refresh the security contract snapshot
- Refresh the specification overview snapshot
- Refresh the operations contract snapshot
- Refresh the interfaces contract snapshot
- Refresh the intent contract snapshot
- Refresh the architecture contract snapshot
- Refresh the managed Dockerfile for v0.171.3
- Refresh the validation contract snapshot for v0.171.3
- Review v0.171.3 proof sources for exclusive claim RPC conflicts
- Reconcile exclusive claim RPC conflicts with accepted v0.171.3
- Record the candidate spec review against current master
- Reconcile the candidate with the accepted task-branch fix
- Record the exclusive claim RPC custody proof
- Record exclusive RPC claim spec review and verification
- Attest .manifest.json for exclusive RPC claims
- Attest VALIDATION.md for exclusive RPC claims
- Attest SEMANTICS.md for exclusive RPC claims
- Attest SECURITY.md for exclusive RPC claims
- Attest README.md for exclusive RPC claims
- Attest OPERATIONS.md for exclusive RPC claims
- Attest INTERFACES.md for exclusive RPC claims
- Attest INTENT.md for exclusive RPC claims
- Attest ARCHITECTURE.md for exclusive RPC claims
- Document typed RPC claim outcomes
- Document RPC session and custody admission
- Specify exclusive claim recovery through RPC
- Exercise exclusive RPC claims from a protected checkout
- Route authenticated RPC claims through the CLI custody transition
- Define typed exclusive claim RPC parameters and refusals
- Register the exclusive todo claim RPC operation

## [0.173.15](https://github.com/DecapodLabs/decapod/compare/v0.173.14...v0.173.15) - 2026-12-04

### Other

- Refresh .manifest.json for v0.173.14
- Refresh VALIDATION.md for v0.173.14
- Refresh SEMANTICS.md for v0.173.14
- Refresh SECURITY.md for v0.173.14
- Refresh README.md for v0.173.14
- Refresh OPERATIONS.md for v0.173.14
- Refresh INTERFACES.md for v0.173.14
- Refresh INTENT.md for v0.173.14
- Refresh ARCHITECTURE.md for v0.173.14
- Refresh Dockerfile.decapod for v0.173.14
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.173.3
- Refresh VALIDATION.md for v0.173.3
- Refresh SEMANTICS.md for v0.173.3
- Refresh SECURITY.md for v0.173.3
- Refresh README.md for v0.173.3
- Refresh OPERATIONS.md for v0.173.3
- Refresh INTERFACES.md for v0.173.3
- Refresh INTENT.md for v0.173.3
- Refresh ARCHITECTURE.md for v0.173.3
- Refresh Dockerfile.decapod for v0.173.3
- Integrate current signed master
- Refresh .manifest.json for v0.173.2
- Refresh VALIDATION.md for v0.173.2
- Refresh SEMANTICS.md for v0.173.2
- Refresh SECURITY.md for v0.173.2
- Refresh README.md for v0.173.2
- Refresh OPERATIONS.md for v0.173.2
- Refresh INTERFACES.md for v0.173.2
- Refresh INTENT.md for v0.173.2
- Refresh ARCHITECTURE.md for v0.173.2
- Refresh Dockerfile.decapod for v0.173.2
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Refresh Dockerfile.decapod for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Integrate the accepted artifact download fix
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Refresh Dockerfile.decapod for v0.171.7
- Integrate the accepted v0.171.7 baseline
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile PR #2078 with accepted Local knowledge custody
- Refresh the managed specification manifest for v0.171.3
- Refresh the semantics contract snapshot
- Refresh the security contract snapshot
- Refresh the specification overview snapshot
- Refresh the operations contract snapshot
- Refresh the interfaces contract snapshot
- Refresh the intent contract snapshot
- Refresh the architecture contract snapshot
- Refresh the managed Dockerfile for v0.171.3
- Refresh the validation contract snapshot for v0.171.3
- Review v0.171.3 proof sources for draft publication feedback
- Reconcile draft publication feedback with accepted v0.171.3
- Record the candidate spec review against current master
- Reconcile the candidate with the accepted task-branch fix
- Record draft feedback spec review for the accepted target
- Reconcile publication feedback against the accepted target
- Record verified draft publication tests
- Attest .manifest.json for verified draft feedback
- Attest VALIDATION.md for verified draft feedback
- Attest SEMANTICS.md for verified draft feedback
- Attest SECURITY.md for verified draft feedback
- Attest README.md for verified draft feedback
- Attest OPERATIONS.md for verified draft feedback
- Attest INTERFACES.md for verified draft feedback
- Attest INTENT.md for verified draft feedback
- Attest ARCHITECTURE.md for verified draft feedback
- Specify the publication draft warning
- Describe reuse of the verified PR readback
- Record the intent of verified draft feedback
- Test the final observed PR draft state
- Report verified GitHub drafts in publication warnings
- Carry draft state from final publication readback

## [0.173.14](https://github.com/DecapodLabs/decapod/compare/v0.173.13...v0.173.14) - 2026-12-04

### Other

- Refresh .manifest.json for v0.173.13
- Refresh VALIDATION.md for v0.173.13
- Refresh SEMANTICS.md for v0.173.13
- Refresh SECURITY.md for v0.173.13
- Refresh README.md for v0.173.13
- Refresh OPERATIONS.md for v0.173.13
- Refresh INTERFACES.md for v0.173.13
- Refresh INTENT.md for v0.173.13
- Refresh ARCHITECTURE.md for v0.173.13
- Refresh Dockerfile.decapod for v0.173.13
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.173.4
- Refresh VALIDATION.md for v0.173.4
- Refresh SEMANTICS.md for v0.173.4
- Refresh SECURITY.md for v0.173.4
- Refresh README.md for v0.173.4
- Refresh OPERATIONS.md for v0.173.4
- Refresh INTERFACES.md for v0.173.4
- Refresh INTENT.md for v0.173.4
- Refresh ARCHITECTURE.md for v0.173.4
- Refresh Dockerfile.decapod for v0.173.4
- Integrate current signed master
- Refresh .manifest.json for v0.173.3
- Refresh VALIDATION.md for v0.173.3
- Refresh SEMANTICS.md for v0.173.3
- Refresh SECURITY.md for v0.173.3
- Refresh README.md for v0.173.3
- Refresh OPERATIONS.md for v0.173.3
- Refresh INTERFACES.md for v0.173.3
- Refresh INTENT.md for v0.173.3
- Refresh ARCHITECTURE.md for v0.173.3
- Refresh Dockerfile.decapod for v0.173.3
- Integrate current signed master
- Refresh .manifest.json for v0.173.2
- Refresh VALIDATION.md for v0.173.2
- Refresh SEMANTICS.md for v0.173.2
- Refresh SECURITY.md for v0.173.2
- Refresh README.md for v0.173.2
- Refresh OPERATIONS.md for v0.173.2
- Refresh INTERFACES.md for v0.173.2
- Refresh INTENT.md for v0.173.2
- Refresh ARCHITECTURE.md for v0.173.2
- Refresh Dockerfile.decapod for v0.173.2
- Integrate current signed master
- Refresh .manifest.json for v0.173.1
- Refresh VALIDATION.md for v0.173.1
- Refresh SEMANTICS.md for v0.173.1
- Refresh SECURITY.md for v0.173.1
- Refresh README.md for v0.173.1
- Refresh OPERATIONS.md for v0.173.1
- Refresh INTERFACES.md for v0.173.1
- Refresh INTENT.md for v0.173.1
- Refresh ARCHITECTURE.md for v0.173.1
- Refresh Dockerfile.decapod for v0.173.1
- Integrate current signed master
- Refresh .manifest.json for v0.173.0
- Refresh VALIDATION.md for v0.173.0
- Refresh SEMANTICS.md for v0.173.0
- Refresh SECURITY.md for v0.173.0
- Refresh README.md for v0.173.0
- Refresh OPERATIONS.md for v0.173.0
- Refresh INTERFACES.md for v0.173.0
- Refresh INTENT.md for v0.173.0
- Refresh ARCHITECTURE.md for v0.173.0
- Integrate current signed master
- Refresh .manifest.json for v0.173.0
- Refresh VALIDATION.md for v0.173.0
- Refresh SEMANTICS.md for v0.173.0
- Refresh SECURITY.md for v0.173.0
- Refresh README.md for v0.173.0
- Refresh OPERATIONS.md for v0.173.0
- Refresh INTERFACES.md for v0.173.0
- Refresh INTENT.md for v0.173.0
- Refresh ARCHITECTURE.md for v0.173.0
- Refresh Dockerfile.decapod for v0.173.0
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Refresh Dockerfile.decapod for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Integrate the accepted artifact download fix
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Refresh Dockerfile.decapod for v0.171.7
- Integrate the accepted v0.171.7 baseline
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile PR #2096 with accepted Local knowledge custody
- Refresh the managed specification manifest for v0.171.3
- Refresh the semantics contract snapshot
- Refresh the security contract snapshot
- Refresh the specification overview snapshot
- Refresh the operations contract snapshot
- Refresh the interfaces contract snapshot
- Refresh the intent contract snapshot
- Refresh the architecture contract snapshot
- Refresh the managed Dockerfile for v0.171.3
- Refresh the validation contract snapshot for v0.171.3
- Review v0.171.3 proof sources for Local verification session horizon
- Reconcile Local verification session horizon with accepted v0.171.3
- Record the candidate spec review against current master
- Reconcile the candidate with the accepted task-branch fix
- Record hosted macOS capacity failure for the lease warning proof
- Record publication session horizon spec and evidence review
- Attest .manifest.json for the publication session horizon
- Attest VALIDATION.md for the publication session horizon
- Attest SEMANTICS.md for the publication session horizon
- Attest SECURITY.md for the publication session horizon
- Attest README.md for the publication session horizon
- Attest OPERATIONS.md for the publication session horizon
- Attest INTERFACES.md for the publication session horizon
- Attest INTENT.md for the publication session horizon
- Attest ARCHITECTURE.md for the publication session horizon
- Document the Local publication session advisory
- Report the Local publication session budget

## [0.173.13](https://github.com/DecapodLabs/decapod/compare/v0.173.12...v0.173.13) - 2026-12-04

### Other

- Refresh .manifest.json for v0.173.12
- Refresh VALIDATION.md for v0.173.12
- Refresh SEMANTICS.md for v0.173.12
- Refresh SECURITY.md for v0.173.12
- Refresh README.md for v0.173.12
- Refresh OPERATIONS.md for v0.173.12
- Refresh INTERFACES.md for v0.173.12
- Refresh INTENT.md for v0.173.12
- Refresh ARCHITECTURE.md for v0.173.12
- Refresh Dockerfile.decapod for v0.173.12
- Record governance after accepted strict workbranch review
- Preserve GitHub timing alongside reviewed proof timeout handling
- Integrate current signed master
- Refresh .manifest.json for v0.173.3
- Refresh VALIDATION.md for v0.173.3
- Refresh SEMANTICS.md for v0.173.3
- Refresh SECURITY.md for v0.173.3
- Refresh README.md for v0.173.3
- Refresh OPERATIONS.md for v0.173.3
- Refresh INTERFACES.md for v0.173.3
- Refresh INTENT.md for v0.173.3
- Refresh ARCHITECTURE.md for v0.173.3
- Refresh Dockerfile.decapod for v0.173.3
- Integrate current signed master
- Refresh .manifest.json for v0.173.2
- Refresh VALIDATION.md for v0.173.2
- Refresh SEMANTICS.md for v0.173.2
- Refresh SECURITY.md for v0.173.2
- Refresh README.md for v0.173.2
- Refresh OPERATIONS.md for v0.173.2
- Refresh INTERFACES.md for v0.173.2
- Refresh INTENT.md for v0.173.2
- Refresh ARCHITECTURE.md for v0.173.2
- Refresh Dockerfile.decapod for v0.173.2
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Refresh Dockerfile.decapod for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Refresh Dockerfile.decapod for v0.171.7
- Integrate the accepted v0.171.7 baseline
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile PR #2100 with accepted Local knowledge custody
- Refresh the generated manifest for v0.171.3
- Refresh the managed Dockerfile for v0.171.3
- Record the GitHub timing specification review
- Refresh the reviewed source inventory for the release
- Merge accepted release source into GitHub stage timing
- Record the candidate spec review against current master
- Reconcile the candidate with the accepted task-branch fix
- Record GitHub stage timing spec review for the accepted target
- Reconcile GitHub stage timings against the accepted target
- Reconcile the accepted shard and historical completion fixes
- Refresh .manifest.json for GitHub timing diagnostics
- Refresh VALIDATION.md for GitHub timing diagnostics
- Refresh SEMANTICS.md for GitHub timing diagnostics
- Refresh README.md for GitHub timing diagnostics
- Refresh OPERATIONS.md for GitHub timing diagnostics
- Refresh SECURITY.md for GitHub timing diagnostics
- Refresh INTERFACES.md for GitHub timing diagnostics
- Refresh ARCHITECTURE.md for GitHub timing diagnostics
- Refresh INTENT.md for GitHub timing diagnostics
- Verify GitHub timing alongside rejected custody
- Retain GitHub timing in readiness evidence
- Measure GitHub provider wait and custody stages

## [0.173.12](https://github.com/DecapodLabs/decapod/compare/v0.173.11...v0.173.12) - 2026-12-04

### Other

- Refresh .manifest.json for v0.173.11
- Refresh VALIDATION.md for v0.173.11
- Refresh SEMANTICS.md for v0.173.11
- Refresh SECURITY.md for v0.173.11
- Refresh README.md for v0.173.11
- Refresh OPERATIONS.md for v0.173.11
- Refresh INTERFACES.md for v0.173.11
- Refresh INTENT.md for v0.173.11
- Refresh ARCHITECTURE.md for v0.173.11
- Refresh Dockerfile.decapod for v0.173.11
- Record governance after accepted strict workbranch review
- Bind the reviewed source CI inventory for v0.173.11
- Integrate current signed master
- Refresh .manifest.json for v0.173.3
- Refresh VALIDATION.md for v0.173.3
- Refresh SEMANTICS.md for v0.173.3
- Refresh SECURITY.md for v0.173.3
- Refresh README.md for v0.173.3
- Refresh OPERATIONS.md for v0.173.3
- Refresh INTERFACES.md for v0.173.3
- Refresh INTENT.md for v0.173.3
- Refresh ARCHITECTURE.md for v0.173.3
- Refresh Dockerfile.decapod for v0.173.3
- Bind the reviewed consumer proof source inventory to v0.173.3
- Preserve the consumer proof admission alongside the accepted workflow transitions
- Integrate current signed master
- Refresh .manifest.json for v0.173.2
- Refresh VALIDATION.md for v0.173.2
- Refresh SEMANTICS.md for v0.173.2
- Refresh SECURITY.md for v0.173.2
- Refresh README.md for v0.173.2
- Refresh OPERATIONS.md for v0.173.2
- Refresh INTERFACES.md for v0.173.2
- Refresh INTENT.md for v0.173.2
- Refresh ARCHITECTURE.md for v0.173.2
- Refresh Dockerfile.decapod for v0.173.2
- Bind the reviewed consumer proof source inventory to v0.173.2
- Preserve the exact consumer proof regression alongside Release coverage
- Preserve the consumer proof admission alongside the Release transition
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Bind reviewed consumer proof inputs to v0.172.1
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Refresh Dockerfile.decapod for v0.171.7
- Record reviewed consumer and library proof inputs for v0.171.7
- Integrate the accepted v0.171.7 baseline
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile independent consumer proof with accepted Local knowledge custody
- Refresh the generated manifest for v0.171.3
- Refresh the managed Dockerfile for v0.171.3
- Refresh the consumer proof source inventory after the release
- Record the consumer and library proof spec review
- Merge accepted release source into consumer proof controller
- Record the consumer proof controller specification review
- Refresh the generated VALIDATION.md projection
- Refresh the generated SEMANTICS.md projection
- Refresh the generated SECURITY.md projection
- Refresh the generated README.md projection
- Refresh the generated OPERATIONS.md projection
- Refresh the generated INTERFACES.md projection
- Refresh the generated INTENT.md projection
- Refresh the generated ARCHITECTURE.md projection
- Refresh the generated .manifest.json projection
- Define the independent consumer and library receipt interfaces
- Document the separately measured library and fixture jobs
- Record the intent of independent Cloud fixture proof
- Reconcile the source inventory for the consumer proof controller
- Preserve the exact next-hop consumer workflow patch
- Verify independent Cargo scopes and release coverage
- Test the exact next-hop consumer and library proof graph
- Bind the Core aggregate to the independent Rust library receipt
- Admit the exact reviewed consumer split workflow digest
- Define separate consumer fixture and full library source checks

## [0.173.11](https://github.com/DecapodLabs/decapod/compare/v0.173.10...v0.173.11) - 2026-12-04

### Other

- Refresh .manifest.json for v0.173.10
- Refresh VALIDATION.md for v0.173.10
- Refresh SEMANTICS.md for v0.173.10
- Refresh SECURITY.md for v0.173.10
- Refresh README.md for v0.173.10
- Refresh OPERATIONS.md for v0.173.10
- Refresh INTERFACES.md for v0.173.10
- Refresh INTENT.md for v0.173.10
- Refresh ARCHITECTURE.md for v0.173.10
- Refresh Dockerfile.decapod for v0.173.10
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.173.3
- Refresh VALIDATION.md for v0.173.3
- Refresh SEMANTICS.md for v0.173.3
- Refresh SECURITY.md for v0.173.3
- Refresh README.md for v0.173.3
- Refresh OPERATIONS.md for v0.173.3
- Refresh INTERFACES.md for v0.173.3
- Refresh INTENT.md for v0.173.3
- Refresh ARCHITECTURE.md for v0.173.3
- Refresh Dockerfile.decapod for v0.173.3
- Integrate current signed master
- Refresh .manifest.json for v0.173.2
- Refresh VALIDATION.md for v0.173.2
- Refresh SEMANTICS.md for v0.173.2
- Refresh SECURITY.md for v0.173.2
- Refresh README.md for v0.173.2
- Refresh OPERATIONS.md for v0.173.2
- Refresh INTERFACES.md for v0.173.2
- Refresh INTENT.md for v0.173.2
- Refresh ARCHITECTURE.md for v0.173.2
- Refresh Dockerfile.decapod for v0.173.2
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Integrate current signed master
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile PR #2077 with accepted Local knowledge custody
- Refresh the managed specification manifest for v0.171.3
- Refresh the semantics contract snapshot
- Refresh the security contract snapshot
- Refresh the specification overview snapshot
- Refresh the operations contract snapshot
- Refresh the interfaces contract snapshot
- Refresh the intent contract snapshot
- Refresh the architecture contract snapshot
- Refresh the managed Dockerfile for v0.171.3
- Refresh the validation contract snapshot for v0.171.3
- Review v0.171.3 proof sources for exact PR review diagnostics
- Reconcile exact PR review diagnostics with accepted v0.171.3
- Record the candidate spec review against current master
- Reconcile the candidate with the accepted task-branch fix
- Attest VALIDATION.md for the GitHub update dependency
- Attest SEMANTICS.md for the GitHub update dependency
- Attest SECURITY.md for the GitHub update dependency
- Attest README.md for the GitHub update dependency
- Attest OPERATIONS.md for the GitHub update dependency
- Attest INTERFACES.md for the GitHub update dependency
- Attest INTENT.md for the GitHub update dependency
- Attest ARCHITECTURE.md for the GitHub update dependency
- Attest .manifest.json for the GitHub update dependency
- Specify INTERFACES.md for the GitHub update dependency
- Specify ARCHITECTURE.md for the GitHub update dependency
- Specify INTENT.md for the GitHub update dependency
- Report active GitHub protected ref update restrictions
- Merge the accepted validation reporting into GitHub diagnostics
- Attest .manifest.json after the PR number lint repair
- Attest VALIDATION.md after the PR number lint repair
- Attest SEMANTICS.md after the PR number lint repair
- Attest SECURITY.md after the PR number lint repair
- Attest README.md after the PR number lint repair
- Attest OPERATIONS.md after the PR number lint repair
- Attest INTERFACES.md after the PR number lint repair
- Attest INTENT.md after the PR number lint repair
- Attest ARCHITECTURE.md after the PR number lint repair
- Simplify the positive PR number check
- Record exact live GitHub review verification
- Attest .manifest.json after PR review freshness repair
- Attest VALIDATION.md after PR review freshness repair
- Attest SEMANTICS.md after PR review freshness repair
- Attest README.md after PR review freshness repair
- Attest OPERATIONS.md after PR review freshness repair
- Attest SECURITY.md after PR review freshness repair
- Attest INTERFACES.md after PR review freshness repair
- Attest ARCHITECTURE.md after PR review freshness repair
- Attest INTENT.md after PR review freshness repair
- Evaluate review after checkout and policy freshness checks
- Refresh .manifest.json for exact PR review diagnostics
- Refresh VALIDATION.md for exact PR review diagnostics
- Refresh SEMANTICS.md for exact PR review diagnostics
- Refresh README.md for exact PR review diagnostics
- Refresh OPERATIONS.md for exact PR review diagnostics
- Refresh SECURITY.md for exact PR review diagnostics
- Refresh INTERFACES.md for exact PR review diagnostics
- Refresh ARCHITECTURE.md for exact PR review diagnostics
- Refresh INTENT.md for exact PR review diagnostics
- Report exact independent GitHub review in workspace diagnosis

## [0.173.10](https://github.com/DecapodLabs/decapod/compare/v0.173.9...v0.173.10) - 2026-12-04

### Other

- Refresh .manifest.json for v0.173.9
- Refresh VALIDATION.md for v0.173.9
- Refresh SEMANTICS.md for v0.173.9
- Refresh SECURITY.md for v0.173.9
- Refresh README.md for v0.173.9
- Refresh OPERATIONS.md for v0.173.9
- Refresh INTERFACES.md for v0.173.9
- Refresh INTENT.md for v0.173.9
- Refresh ARCHITECTURE.md for v0.173.9
- Refresh Dockerfile.decapod for v0.173.9
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.173.8
- Refresh VALIDATION.md for v0.173.8
- Refresh SEMANTICS.md for v0.173.8
- Refresh SECURITY.md for v0.173.8
- Refresh README.md for v0.173.8
- Refresh OPERATIONS.md for v0.173.8
- Refresh INTERFACES.md for v0.173.8
- Refresh INTENT.md for v0.173.8
- Refresh ARCHITECTURE.md for v0.173.8
- Refresh Dockerfile.decapod for v0.173.8
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.173.4
- Refresh VALIDATION.md for v0.173.4
- Refresh SEMANTICS.md for v0.173.4
- Refresh SECURITY.md for v0.173.4
- Refresh README.md for v0.173.4
- Refresh OPERATIONS.md for v0.173.4
- Refresh INTERFACES.md for v0.173.4
- Refresh INTENT.md for v0.173.4
- Refresh ARCHITECTURE.md for v0.173.4
- Refresh Dockerfile.decapod for v0.173.4
- Integrate current signed master
- Refresh .manifest.json for v0.173.3
- Refresh VALIDATION.md for v0.173.3
- Refresh SEMANTICS.md for v0.173.3
- Refresh SECURITY.md for v0.173.3
- Refresh README.md for v0.173.3
- Refresh OPERATIONS.md for v0.173.3
- Refresh INTERFACES.md for v0.173.3
- Refresh INTENT.md for v0.173.3
- Refresh ARCHITECTURE.md for v0.173.3
- Refresh Dockerfile.decapod for v0.173.3
- Integrate current signed master
- Refresh .manifest.json for v0.173.2
- Refresh VALIDATION.md for v0.173.2
- Refresh SEMANTICS.md for v0.173.2
- Refresh SECURITY.md for v0.173.2
- Refresh README.md for v0.173.2
- Refresh OPERATIONS.md for v0.173.2
- Refresh INTERFACES.md for v0.173.2
- Refresh INTENT.md for v0.173.2
- Refresh ARCHITECTURE.md for v0.173.2
- Refresh Dockerfile.decapod for v0.173.2
- Integrate current signed master
- Integrate current signed master
- Refresh .manifest.json for v0.173.0
- Refresh VALIDATION.md for v0.173.0
- Refresh SEMANTICS.md for v0.173.0
- Refresh SECURITY.md for v0.173.0
- Refresh README.md for v0.173.0
- Refresh OPERATIONS.md for v0.173.0
- Refresh INTERFACES.md for v0.173.0
- Refresh INTENT.md for v0.173.0
- Refresh ARCHITECTURE.md for v0.173.0
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Integrate current signed master
- Record current nested workspace custody reviews
- Refresh accepted release projection in .manifest.json
- Refresh accepted release projection in VALIDATION.md
- Refresh accepted release projection in SEMANTICS.md
- Refresh accepted release projection in SECURITY.md
- Refresh accepted release projection in README.md
- Refresh accepted release projection in OPERATIONS.md
- Refresh accepted release projection in INTERFACES.md
- Refresh accepted release projection in INTENT.md
- Refresh accepted release projection in ARCHITECTURE.md
- Refresh accepted release projection in Dockerfile.decapod
- Isolate worktree test fixtures from ambient Podman
- Integrate accepted action admission and release source
- Record release-aligned custody specification reviews
- Refresh accepted-version projection in .manifest.json
- Refresh managed workspace image to Decapod 0.171.8
- Record source-bound nested custody reviews
- Refresh release-bound custody proof in .manifest.json
- Refresh release-bound custody proof in VALIDATION.md
- Refresh release-bound custody proof in SEMANTICS.md
- Refresh release-bound custody proof in SECURITY.md
- Refresh release-bound custody proof in README.md
- Refresh release-bound custody proof in OPERATIONS.md
- Refresh release-bound custody proof in INTERFACES.md
- Refresh release-bound custody proof in INTENT.md
- Refresh release-bound custody proof in ARCHITECTURE.md
- Integrate the accepted v0.171.8 release source
- Refresh isolated worktree fixture proof in .manifest.json
- Refresh isolated worktree fixture proof in VALIDATION.md
- Refresh isolated worktree fixture proof in SEMANTICS.md
- Refresh isolated worktree fixture proof in SECURITY.md
- Refresh isolated worktree fixture proof in README.md
- Refresh isolated worktree fixture proof in OPERATIONS.md
- Refresh isolated worktree fixture proof in INTERFACES.md
- Refresh isolated worktree fixture proof in INTENT.md
- Refresh isolated worktree fixture proof in ARCHITECTURE.md
- Keep workspace interlock fixture out of container storage
- Refresh nested checkout proof in VALIDATION.md
- Refresh nested checkout proof in SEMANTICS.md
- Refresh nested checkout proof in SECURITY.md
- Refresh nested checkout proof in README.md
- Refresh nested checkout proof in OPERATIONS.md
- Refresh nested checkout proof in INTERFACES.md
- Refresh nested checkout proof in INTENT.md
- Refresh nested checkout proof in ARCHITECTURE.md
- Refresh nested checkout proof in .manifest.json
- Integrate current master into nested checkout custody
- Refresh nested checkout proof in .manifest.json
- Refresh nested checkout proof in VALIDATION.md
- Refresh nested checkout proof in SEMANTICS.md
- Refresh nested checkout proof in SECURITY.md
- Refresh nested checkout proof in README.md
- Refresh nested checkout proof in OPERATIONS.md
- Refresh nested checkout proof in INTERFACES.md
- Refresh nested checkout proof in INTENT.md
- Refresh nested checkout proof in ARCHITECTURE.md
- Refresh the managed workspace manifest
- Refresh the governed workspace image pin
- Record the nested checkout regression
- Refresh custody semantics evidence
- Preserve fail-closed nested Git custody
- Refresh the workspace specification index
- Refresh operational proof projection
- Document CLI and RPC behavior from child directories
- Define nested authoring intent
- Describe nested checkout resolution
- Prove nested invocation preserves task ownership
- Use the observed checkout for CLI and RPC custody
- Discover the nearest Git checkout for workspace status

## [0.173.9](https://github.com/DecapodLabs/decapod/compare/v0.173.8...v0.173.9) - 2026-12-04

### Other

- Refresh .manifest.json for v0.173.8
- Refresh VALIDATION.md for v0.173.8
- Refresh SEMANTICS.md for v0.173.8
- Refresh SECURITY.md for v0.173.8
- Refresh README.md for v0.173.8
- Refresh OPERATIONS.md for v0.173.8
- Refresh INTERFACES.md for v0.173.8
- Refresh INTENT.md for v0.173.8
- Refresh ARCHITECTURE.md for v0.173.8
- Refresh Dockerfile.decapod for v0.173.8
- Record governance after accepted strict workbranch review
- Bind the reviewed release workflow to v0.173.8
- Integrate current signed master
- Refresh .manifest.json for v0.173.7
- Refresh VALIDATION.md for v0.173.7
- Refresh SEMANTICS.md for v0.173.7
- Refresh SECURITY.md for v0.173.7
- Refresh README.md for v0.173.7
- Refresh OPERATIONS.md for v0.173.7
- Refresh INTERFACES.md for v0.173.7
- Refresh INTENT.md for v0.173.7
- Refresh ARCHITECTURE.md for v0.173.7
- Refresh Dockerfile.decapod for v0.173.7
- Record governance after accepted strict workbranch review
- Bind the reviewed release workflow to v0.173.7
- Integrate current signed master
- Refresh .manifest.json for v0.173.6
- Refresh VALIDATION.md for v0.173.6
- Refresh SEMANTICS.md for v0.173.6
- Refresh SECURITY.md for v0.173.6
- Refresh README.md for v0.173.6
- Refresh OPERATIONS.md for v0.173.6
- Refresh INTERFACES.md for v0.173.6
- Refresh INTENT.md for v0.173.6
- Refresh ARCHITECTURE.md for v0.173.6
- Refresh Dockerfile.decapod for v0.173.6
- Bind the reviewed release workflow to v0.173.6
- Integrate current signed master
- Refresh .manifest.json for v0.173.5
- Refresh VALIDATION.md for v0.173.5
- Refresh SEMANTICS.md for v0.173.5
- Refresh SECURITY.md for v0.173.5
- Refresh README.md for v0.173.5
- Refresh OPERATIONS.md for v0.173.5
- Refresh INTERFACES.md for v0.173.5
- Refresh INTENT.md for v0.173.5
- Refresh ARCHITECTURE.md for v0.173.5
- Refresh Dockerfile.decapod for v0.173.5
- Bind the reviewed release workflow to v0.173.5
- Integrate current signed master
- Refresh .manifest.json for v0.173.4
- Refresh VALIDATION.md for v0.173.4
- Refresh SEMANTICS.md for v0.173.4
- Refresh SECURITY.md for v0.173.4
- Refresh README.md for v0.173.4
- Refresh OPERATIONS.md for v0.173.4
- Refresh INTERFACES.md for v0.173.4
- Refresh INTENT.md for v0.173.4
- Refresh ARCHITECTURE.md for v0.173.4
- Refresh Dockerfile.decapod for v0.173.4
- Bind the reviewed release workflow to v0.173.4
- Integrate current signed master
- Bind release research verification to the replacement task
- Refresh .manifest.json for v0.173.3
- Record the release research fixture boundary
- Keep the research fixture aligned with the reviewed Release artifacts
- Refresh .manifest.json for v0.173.3
- Refresh VALIDATION.md for v0.173.3
- Refresh SEMANTICS.md for v0.173.3
- Refresh SECURITY.md for v0.173.3
- Refresh README.md for v0.173.3
- Refresh OPERATIONS.md for v0.173.3
- Refresh INTERFACES.md for v0.173.3
- Refresh INTENT.md for v0.173.3
- Refresh ARCHITECTURE.md for v0.173.3
- Refresh Dockerfile.decapod for v0.173.3
- Bind the reviewed release workflow to v0.173.3
- Integrate current signed master
- Refresh .manifest.json for v0.173.2
- Refresh SEMANTICS.md for v0.173.2
- Refresh SECURITY.md for v0.173.2
- Refresh README.md for v0.173.2
- Refresh OPERATIONS.md for v0.173.2
- Refresh INTERFACES.md for v0.173.2
- Refresh INTENT.md for v0.173.2
- Refresh ARCHITECTURE.md for v0.173.2
- Refresh Dockerfile.decapod for v0.173.2
- Document reviewed release workflow transition proof
- Record the reviewed release workflow inventory
- Stage the final release manifest from verified local outputs
- Use reviewed path-bound workflow admission in the runtime fixture

## [0.173.8](https://github.com/DecapodLabs/decapod/compare/v0.173.7...v0.173.8) - 2026-12-04

### Other

- Refresh .manifest.json for v0.173.7
- Refresh VALIDATION.md for v0.173.7
- Refresh SEMANTICS.md for v0.173.7
- Refresh SECURITY.md for v0.173.7
- Refresh README.md for v0.173.7
- Refresh OPERATIONS.md for v0.173.7
- Refresh INTERFACES.md for v0.173.7
- Refresh INTENT.md for v0.173.7
- Refresh ARCHITECTURE.md for v0.173.7
- Refresh Dockerfile.decapod for v0.173.7
- Record governance after accepted strict workbranch review
- Integrate current signed master
- Refresh .manifest.json for v0.173.3
- Refresh VALIDATION.md for v0.173.3
- Refresh SEMANTICS.md for v0.173.3
- Refresh SECURITY.md for v0.173.3
- Refresh README.md for v0.173.3
- Refresh OPERATIONS.md for v0.173.3
- Refresh INTERFACES.md for v0.173.3
- Refresh INTENT.md for v0.173.3
- Refresh ARCHITECTURE.md for v0.173.3
- Refresh Dockerfile.decapod for v0.173.3
- Integrate current signed master
- Refresh .manifest.json for v0.173.2
- Refresh VALIDATION.md for v0.173.2
- Refresh SEMANTICS.md for v0.173.2
- Refresh SECURITY.md for v0.173.2
- Refresh README.md for v0.173.2
- Refresh OPERATIONS.md for v0.173.2
- Refresh INTERFACES.md for v0.173.2
- Refresh INTENT.md for v0.173.2
- Refresh ARCHITECTURE.md for v0.173.2
- Refresh Dockerfile.decapod for v0.173.2
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Refresh Dockerfile.decapod for v0.172.1
- Integrate signed v0.172.1 release metadata
- Refresh .manifest.json for v0.172.0
- Refresh VALIDATION.md for v0.172.0
- Refresh SEMANTICS.md for v0.172.0
- Refresh SECURITY.md for v0.172.0
- Refresh README.md for v0.172.0
- Refresh OPERATIONS.md for v0.172.0
- Refresh INTERFACES.md for v0.172.0
- Refresh INTENT.md for v0.172.0
- Refresh ARCHITECTURE.md for v0.172.0
- Integrate current signed master
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Refresh Dockerfile.decapod for v0.171.7
- Integrate the accepted v0.171.7 baseline
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile worktree inventory with accepted Local knowledge custody
- Refresh the managed specification manifest for v0.171.3
- Refresh the semantics contract snapshot
- Refresh the security contract snapshot
- Refresh the specification overview snapshot
- Refresh the operations contract snapshot
- Refresh the interfaces contract snapshot
- Refresh the intent contract snapshot
- Refresh the architecture contract snapshot
- Refresh the managed Dockerfile for v0.171.3
- Refresh the validation contract snapshot for v0.171.3
- Review v0.171.3 proof sources for managed worktree prune indexing
- Reconcile managed worktree prune indexing with accepted v0.171.3
- Reconcile the accepted shard and historical completion fixes
- Record mixed workspace inventory verification
- Attest .manifest.json after inventory parser repair
- Attest VALIDATION.md after inventory parser repair
- Attest SEMANTICS.md after inventory parser repair
- Attest README.md after inventory parser repair
- Attest OPERATIONS.md after inventory parser repair
- Attest SECURITY.md after inventory parser repair
- Attest INTERFACES.md after inventory parser repair
- Attest ARCHITECTURE.md after inventory parser repair
- Attest INTENT.md after inventory parser repair
- Normalize paths when reading Git inventory records
- Refresh .manifest.json for workspace inventory indexing
- Refresh VALIDATION.md for workspace inventory indexing
- Refresh SEMANTICS.md for workspace inventory indexing
- Refresh README.md for workspace inventory indexing
- Refresh OPERATIONS.md for workspace inventory indexing
- Refresh SECURITY.md for workspace inventory indexing
- Refresh INTERFACES.md for workspace inventory indexing
- Refresh ARCHITECTURE.md for workspace inventory indexing
- Refresh INTENT.md for workspace inventory indexing
- Exercise mixed workspace inventory preservation
- Index registered worktrees once during prune

## [0.173.7](https://github.com/DecapodLabs/decapod/compare/v0.173.6...v0.173.7) - 2026-12-04

### Other

- Refresh .manifest.json for v0.173.6
- Refresh VALIDATION.md for v0.173.6
- Refresh SEMANTICS.md for v0.173.6
- Refresh SECURITY.md for v0.173.6
- Refresh README.md for v0.173.6
- Refresh OPERATIONS.md for v0.173.6
- Refresh INTERFACES.md for v0.173.6
- Refresh INTENT.md for v0.173.6
- Refresh ARCHITECTURE.md for v0.173.6
- Refresh Dockerfile.decapod for v0.173.6
- Integrate current signed master
- Refresh .manifest.json for v0.173.3
- Refresh VALIDATION.md for v0.173.3
- Refresh SEMANTICS.md for v0.173.3
- Refresh SECURITY.md for v0.173.3
- Refresh README.md for v0.173.3
- Refresh OPERATIONS.md for v0.173.3
- Refresh INTERFACES.md for v0.173.3
- Refresh INTENT.md for v0.173.3
- Refresh ARCHITECTURE.md for v0.173.3
- Refresh Dockerfile.decapod for v0.173.3
- Integrate current signed master
- Refresh .manifest.json for v0.173.2
- Refresh VALIDATION.md for v0.173.2
- Refresh SEMANTICS.md for v0.173.2
- Refresh SECURITY.md for v0.173.2
- Refresh README.md for v0.173.2
- Refresh OPERATIONS.md for v0.173.2
- Refresh INTERFACES.md for v0.173.2
- Refresh INTENT.md for v0.173.2
- Refresh ARCHITECTURE.md for v0.173.2
- Refresh Dockerfile.decapod for v0.173.2
- Integrate current signed master
- Refresh .manifest.json for v0.173.1
- Refresh VALIDATION.md for v0.173.1
- Refresh SEMANTICS.md for v0.173.1
- Refresh SECURITY.md for v0.173.1
- Refresh README.md for v0.173.1
- Refresh OPERATIONS.md for v0.173.1
- Refresh INTERFACES.md for v0.173.1
- Refresh INTENT.md for v0.173.1
- Refresh ARCHITECTURE.md for v0.173.1
- Refresh Dockerfile.decapod for v0.173.1
- Integrate current signed master
- Refresh .manifest.json for v0.173.0
- Refresh VALIDATION.md for v0.173.0
- Refresh SEMANTICS.md for v0.173.0
- Refresh SECURITY.md for v0.173.0
- Refresh README.md for v0.173.0
- Refresh OPERATIONS.md for v0.173.0
- Refresh INTERFACES.md for v0.173.0
- Refresh INTENT.md for v0.173.0
- Refresh ARCHITECTURE.md for v0.173.0
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Refresh Dockerfile.decapod for v0.171.7
- Integrate the accepted v0.171.7 baseline
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile PR #2068 with accepted Local knowledge custody
- Record the one-file checkpoint spec review
- Merge accepted task lineage into one-file checkpoint proof
- Record the candidate spec review against current master
- Reconcile the candidate with the accepted task-branch fix
- Record the hosted macOS capacity failure before retry
- Review one-file checkpoint specs against the updated base
- Merge the accepted validation provider diagnostics into one-file proof
- Reconcile the accepted shard and historical completion fixes
- Refresh .manifest.json after the checkpoint fixture repair
- Refresh VALIDATION.md after the checkpoint fixture repair
- Refresh SEMANTICS.md after the checkpoint fixture repair
- Refresh README.md after the checkpoint fixture repair
- Refresh OPERATIONS.md after the checkpoint fixture repair
- Refresh SECURITY.md after the checkpoint fixture repair
- Refresh INTERFACES.md after the checkpoint fixture repair
- Refresh ARCHITECTURE.md after the checkpoint fixture repair
- Refresh INTENT.md after the checkpoint fixture repair
- Use a claimed worktree for the checkpoint trailer integration test
- Generate the checkpoint trailer documentation from the CLI source
- Refresh .manifest.json for exact one-file checkpoints
- Refresh VALIDATION.md for exact one-file checkpoints
- Refresh SEMANTICS.md for exact one-file checkpoints
- Refresh README.md for exact one-file checkpoints
- Refresh OPERATIONS.md for exact one-file checkpoints
- Refresh SECURITY.md for exact one-file checkpoints
- Refresh INTERFACES.md for exact one-file checkpoints
- Refresh ARCHITECTURE.md for exact one-file checkpoints
- Refresh INTENT.md for exact one-file checkpoints
- Pin Git output used to verify checkpoint trailers
- Document checkpoint trailers for one-file commits
- Exercise exact one-file checkpoints through the CLI
- Cover one-file checkpoints and reject stale or forged metadata
- Route checkpoint trailer requests through the governed CLI
- Add a checkpoint trailer CLI option
- Expose the one-file checkpoint producer
- Verify immutable checkpoints for exact one-file commits

## [0.173.6](https://github.com/DecapodLabs/decapod/compare/v0.173.5...v0.173.6) - 2026-12-04

### Other

- Refresh .manifest.json for v0.173.5
- Refresh VALIDATION.md for v0.173.5
- Refresh SEMANTICS.md for v0.173.5
- Refresh SECURITY.md for v0.173.5
- Refresh README.md for v0.173.5
- Refresh OPERATIONS.md for v0.173.5
- Refresh INTERFACES.md for v0.173.5
- Refresh INTENT.md for v0.173.5
- Refresh ARCHITECTURE.md for v0.173.5
- Refresh Dockerfile.decapod for v0.173.5
- Integrate current signed master
- Refresh .manifest.json for v0.173.4
- Refresh VALIDATION.md for v0.173.4
- Refresh SEMANTICS.md for v0.173.4
- Refresh SECURITY.md for v0.173.4
- Refresh README.md for v0.173.4
- Refresh OPERATIONS.md for v0.173.4
- Refresh INTERFACES.md for v0.173.4
- Refresh INTENT.md for v0.173.4
- Refresh ARCHITECTURE.md for v0.173.4
- Refresh Dockerfile.decapod for v0.173.4
- Integrate current signed master
- Refresh .manifest.json for v0.173.3
- Refresh VALIDATION.md for v0.173.3
- Refresh SEMANTICS.md for v0.173.3
- Refresh SECURITY.md for v0.173.3
- Refresh README.md for v0.173.3
- Refresh OPERATIONS.md for v0.173.3
- Refresh INTERFACES.md for v0.173.3
- Refresh INTENT.md for v0.173.3
- Refresh ARCHITECTURE.md for v0.173.3
- Refresh Dockerfile.decapod for v0.173.3
- Integrate current signed master
- Refresh .manifest.json after fixture spec review
- Document custody and assertions for the synthetic curl fixtures
- Refresh .manifest.json for v0.173.2
- Refresh VALIDATION.md for v0.173.2
- Refresh SEMANTICS.md for v0.173.2
- Refresh SECURITY.md for v0.173.2
- Refresh README.md for v0.173.2
- Refresh OPERATIONS.md for v0.173.2
- Refresh INTERFACES.md for v0.173.2
- Refresh INTENT.md for v0.173.2
- Refresh ARCHITECTURE.md for v0.173.2
- Refresh Dockerfile.decapod for v0.173.2
- Stabilize synthetic curl launches in the GitHub offline suite
- Reuse the shared writer in GitHub quota fixtures
- Share the child-process synthetic curl fixture writer

## [0.173.5](https://github.com/DecapodLabs/decapod/compare/v0.173.4...v0.173.5) - 2026-12-04

### Other

- Refresh .manifest.json for v0.173.4
- Refresh VALIDATION.md for v0.173.4
- Refresh SEMANTICS.md for v0.173.4
- Refresh SECURITY.md for v0.173.4
- Refresh README.md for v0.173.4
- Refresh OPERATIONS.md for v0.173.4
- Refresh INTERFACES.md for v0.173.4
- Refresh INTENT.md for v0.173.4
- Refresh ARCHITECTURE.md for v0.173.4
- Refresh Dockerfile.decapod for v0.173.4
- Integrate current signed master
- Refresh .manifest.json for v0.173.3
- Refresh VALIDATION.md for v0.173.3
- Refresh SEMANTICS.md for v0.173.3
- Refresh SECURITY.md for v0.173.3
- Refresh README.md for v0.173.3
- Refresh OPERATIONS.md for v0.173.3
- Refresh INTERFACES.md for v0.173.3
- Refresh INTENT.md for v0.173.3
- Refresh ARCHITECTURE.md for v0.173.3
- Refresh Dockerfile.decapod for v0.173.3
- Integrate current signed master
- Refresh .manifest.json for v0.173.2
- Refresh VALIDATION.md for v0.173.2
- Refresh SEMANTICS.md for v0.173.2
- Refresh SECURITY.md for v0.173.2
- Refresh README.md for v0.173.2
- Refresh OPERATIONS.md for v0.173.2
- Refresh INTERFACES.md for v0.173.2
- Refresh INTENT.md for v0.173.2
- Refresh ARCHITECTURE.md for v0.173.2
- Refresh Dockerfile.decapod for v0.173.2
- Integrate current signed master
- Refresh .manifest.json for v0.173.1
- Refresh VALIDATION.md for v0.173.1
- Refresh SEMANTICS.md for v0.173.1
- Refresh SECURITY.md for v0.173.1
- Refresh README.md for v0.173.1
- Refresh OPERATIONS.md for v0.173.1
- Refresh INTERFACES.md for v0.173.1
- Refresh INTENT.md for v0.173.1
- Refresh ARCHITECTURE.md for v0.173.1
- Refresh Dockerfile.decapod for v0.173.1
- Integrate current signed master
- Refresh .manifest.json for v0.173.0
- Refresh VALIDATION.md for v0.173.0
- Refresh SEMANTICS.md for v0.173.0
- Refresh SECURITY.md for v0.173.0
- Refresh README.md for v0.173.0
- Refresh OPERATIONS.md for v0.173.0
- Refresh INTERFACES.md for v0.173.0
- Refresh INTENT.md for v0.173.0
- Refresh ARCHITECTURE.md for v0.173.0
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Refresh Dockerfile.decapod for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Integrate the accepted artifact download fix
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Refresh Dockerfile.decapod for v0.171.7
- Integrate the accepted v0.171.7 baseline
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile PR #2104 with accepted Local knowledge custody
- Refresh the managed specification manifest for v0.171.3
- Refresh the semantics contract snapshot
- Refresh the security contract snapshot
- Refresh the specification overview snapshot
- Refresh the operations contract snapshot
- Refresh the interfaces contract snapshot
- Refresh the intent contract snapshot
- Refresh the architecture contract snapshot
- Refresh the managed Dockerfile for v0.171.3
- Refresh the validation contract snapshot for v0.171.3
- Review v0.171.3 proof sources for GitHub resume guidance
- Reconcile GitHub snapshot resume guidance with accepted v0.171.3
- Count generated projections in the snapshot guidance plan
- Record the snapshot deadline guidance specification review
- Refresh the generated VALIDATION.md projection
- Refresh the generated SEMANTICS.md projection
- Refresh the generated SECURITY.md projection
- Refresh the generated README.md projection
- Refresh the generated OPERATIONS.md projection
- Refresh the generated INTERFACES.md projection
- Refresh the generated INTENT.md projection
- Refresh the generated ARCHITECTURE.md projection
- Refresh the generated .manifest.json projection
- Document GitHub snapshot deadline recovery
- Exercise GitHub snapshot deadline recovery and refusal
- Require the current exact private handoff on GitHub deadlines
- Expose typed GitHub validation resume guidance

## [0.173.4](https://github.com/DecapodLabs/decapod/compare/v0.173.3...v0.173.4) - 2026-12-04

### Other

- Refresh .manifest.json for v0.173.3
- Refresh VALIDATION.md for v0.173.3
- Refresh SEMANTICS.md for v0.173.3
- Refresh SECURITY.md for v0.173.3
- Refresh README.md for v0.173.3
- Refresh OPERATIONS.md for v0.173.3
- Refresh INTERFACES.md for v0.173.3
- Refresh INTENT.md for v0.173.3
- Refresh ARCHITECTURE.md for v0.173.3
- Refresh Dockerfile.decapod for v0.173.3
- Integrate current signed master
- Refresh .manifest.json for v0.173.2
- Refresh VALIDATION.md for v0.173.2
- Refresh SEMANTICS.md for v0.173.2
- Refresh SECURITY.md for v0.173.2
- Refresh README.md for v0.173.2
- Refresh OPERATIONS.md for v0.173.2
- Refresh INTERFACES.md for v0.173.2
- Refresh INTENT.md for v0.173.2
- Refresh ARCHITECTURE.md for v0.173.2
- Refresh Dockerfile.decapod for v0.173.2
- Integrate current signed master
- Refresh .manifest.json for v0.173.1
- Refresh VALIDATION.md for v0.173.1
- Refresh SEMANTICS.md for v0.173.1
- Refresh SECURITY.md for v0.173.1
- Refresh README.md for v0.173.1
- Refresh OPERATIONS.md for v0.173.1
- Refresh INTERFACES.md for v0.173.1
- Refresh INTENT.md for v0.173.1
- Refresh ARCHITECTURE.md for v0.173.1
- Refresh Dockerfile.decapod for v0.173.1
- Integrate current signed master
- Refresh .manifest.json for v0.173.0
- Refresh VALIDATION.md for v0.173.0
- Refresh SEMANTICS.md for v0.173.0
- Refresh SECURITY.md for v0.173.0
- Refresh README.md for v0.173.0
- Refresh OPERATIONS.md for v0.173.0
- Refresh INTERFACES.md for v0.173.0
- Refresh INTENT.md for v0.173.0
- Refresh ARCHITECTURE.md for v0.173.0
- Integrate current signed master
- Refresh .manifest.json for v0.173.0
- Refresh VALIDATION.md for v0.173.0
- Refresh SEMANTICS.md for v0.173.0
- Refresh SECURITY.md for v0.173.0
- Refresh README.md for v0.173.0
- Refresh OPERATIONS.md for v0.173.0
- Refresh INTERFACES.md for v0.173.0
- Refresh INTENT.md for v0.173.0
- Refresh ARCHITECTURE.md for v0.173.0
- Refresh Dockerfile.decapod for v0.173.0
- Integrate current signed master
- Refresh .manifest.json for v0.172.4
- Refresh VALIDATION.md for v0.172.4
- Refresh SEMANTICS.md for v0.172.4
- Refresh SECURITY.md for v0.172.4
- Refresh README.md for v0.172.4
- Refresh OPERATIONS.md for v0.172.4
- Refresh INTERFACES.md for v0.172.4
- Refresh INTENT.md for v0.172.4
- Refresh ARCHITECTURE.md for v0.172.4
- Refresh Dockerfile.decapod for v0.172.4
- Integrate current signed master
- Refresh .manifest.json for worktree disk floor
- Refresh VALIDATION.md for worktree disk floor
- Refresh SEMANTICS.md for worktree disk floor
- Refresh README.md for worktree disk floor
- Refresh OPERATIONS.md for worktree disk floor
- Document the accepted disk policy authority
- Document the workspace disk setting and errors
- Record workspace disk capacity intent
- Document disk policy in workspace allocation
- Document linked worktree free-space policy
- Test the committed floor and reuse of established worktrees
- Preserve the configured free-space floor during init
- Check committed disk headroom before allocating a worktree
- Describe the optional disk floor in config schema output
- Deserialize the configured workspace free-space floor

## [0.173.3](https://github.com/DecapodLabs/decapod/compare/v0.173.2...v0.173.3) - 2026-12-04

### Other

- Refresh .manifest.json for v0.173.2
- Refresh VALIDATION.md for v0.173.2
- Refresh SEMANTICS.md for v0.173.2
- Refresh SECURITY.md for v0.173.2
- Refresh README.md for v0.173.2
- Refresh OPERATIONS.md for v0.173.2
- Refresh INTERFACES.md for v0.173.2
- Refresh INTENT.md for v0.173.2
- Refresh ARCHITECTURE.md for v0.173.2
- Refresh Dockerfile.decapod for v0.173.2
- Verify mdBook admission alongside the accepted release workflow
- Admit the reviewed mdBook workflow at its exact path
- Integrate current signed master
- Refresh .manifest.json for v0.173.1
- Refresh VALIDATION.md for v0.173.1
- Refresh SEMANTICS.md for v0.173.1
- Refresh SECURITY.md for v0.173.1
- Refresh README.md for v0.173.1
- Refresh OPERATIONS.md for v0.173.1
- Refresh INTERFACES.md for v0.173.1
- Refresh INTENT.md for v0.173.1
- Refresh ARCHITECTURE.md for v0.173.1
- Refresh Dockerfile.decapod for v0.173.1
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Refresh Dockerfile.decapod for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Integrate the accepted artifact download fix
- Refresh managed Dockerfile for v0.171.7
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Integrate accepted v0.171.7 release metadata
- Record spec reviews on the current accepted base
- Refresh .manifest.json after strict workbranch review
- Refresh VALIDATION.md after strict workbranch review
- Refresh SEMANTICS.md after strict workbranch review
- Refresh SECURITY.md after strict workbranch review
- Refresh README.md after strict workbranch review
- Refresh OPERATIONS.md after strict workbranch review
- Refresh INTERFACES.md after strict workbranch review
- Refresh INTENT.md after strict workbranch review
- Refresh ARCHITECTURE.md after strict workbranch review
- Integrate accepted strict workbranch review
- Refresh .manifest.json for v0.171.6
- Refresh VALIDATION.md for v0.171.6
- Refresh SEMANTICS.md for v0.171.6
- Refresh SECURITY.md for v0.171.6
- Refresh README.md for v0.171.6
- Refresh OPERATIONS.md for v0.171.6
- Refresh INTERFACES.md for v0.171.6
- Refresh INTENT.md for v0.171.6
- Refresh ARCHITECTURE.md for v0.171.6
- Refresh Dockerfile.decapod for v0.171.6
- Record the reviewed v0.171.6 proof source inventory
- Integrate current master into mdBook workflow admission
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile PR #2106 with accepted Local knowledge custody
- Refresh the managed specification manifest for v0.171.3
- Refresh the semantics contract snapshot
- Refresh the security contract snapshot
- Refresh the specification overview snapshot
- Refresh the operations contract snapshot
- Refresh the interfaces contract snapshot
- Refresh the intent contract snapshot
- Refresh the architecture contract snapshot
- Refresh the managed Dockerfile for v0.171.3
- Review the v0.171.3 proof source inventory
- Document the reviewed Deploy Docs installer transition
- Verify the mdBook digest preserves required checks and stays path-bound
- Admit the reviewed mdBook installer workflow digest

## [0.173.2](https://github.com/DecapodLabs/decapod/compare/v0.173.1...v0.173.2) - 2026-12-03

### Other

- Refresh .manifest.json for v0.173.1
- Refresh VALIDATION.md for v0.173.1
- Refresh SEMANTICS.md for v0.173.1
- Refresh SECURITY.md for v0.173.1
- Refresh README.md for v0.173.1
- Refresh OPERATIONS.md for v0.173.1
- Refresh INTERFACES.md for v0.173.1
- Refresh INTENT.md for v0.173.1
- Refresh ARCHITECTURE.md for v0.173.1
- Refresh Dockerfile.decapod for v0.173.1
- Integrate current signed master
- Refresh .manifest.json for v0.173.0
- Refresh VALIDATION.md for v0.173.0
- Refresh SEMANTICS.md for v0.173.0
- Refresh SECURITY.md for v0.173.0
- Refresh README.md for v0.173.0
- Refresh OPERATIONS.md for v0.173.0
- Refresh INTERFACES.md for v0.173.0
- Refresh INTENT.md for v0.173.0
- Refresh ARCHITECTURE.md for v0.173.0
- Integrate current signed master
- Refresh .manifest.json for v0.173.0
- Refresh VALIDATION.md for v0.173.0
- Refresh SEMANTICS.md for v0.173.0
- Refresh SECURITY.md for v0.173.0
- Refresh README.md for v0.173.0
- Refresh OPERATIONS.md for v0.173.0
- Refresh INTERFACES.md for v0.173.0
- Refresh INTENT.md for v0.173.0
- Refresh ARCHITECTURE.md for v0.173.0
- Refresh Dockerfile.decapod for v0.173.0
- Integrate current signed master
- Refresh .manifest.json for v0.172.4
- Refresh VALIDATION.md for v0.172.4
- Refresh SEMANTICS.md for v0.172.4
- Refresh SECURITY.md for v0.172.4
- Refresh README.md for v0.172.4
- Refresh OPERATIONS.md for v0.172.4
- Refresh INTERFACES.md for v0.172.4
- Refresh INTENT.md for v0.172.4
- Refresh ARCHITECTURE.md for v0.172.4
- Refresh Dockerfile.decapod for v0.172.4
- Integrate current signed master
- Refresh .manifest.json for v0.172.3
- Refresh VALIDATION.md for v0.172.3
- Refresh SEMANTICS.md for v0.172.3
- Refresh SECURITY.md for v0.172.3
- Refresh README.md for v0.172.3
- Refresh OPERATIONS.md for v0.172.3
- Refresh INTERFACES.md for v0.172.3
- Refresh INTENT.md for v0.172.3
- Refresh ARCHITECTURE.md for v0.172.3
- Refresh Dockerfile.decapod for v0.172.3
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Refresh Dockerfile.decapod for v0.172.1
- Integrate signed v0.172.1 release metadata
- Refresh .manifest.json for v0.172.0
- Refresh VALIDATION.md for v0.172.0
- Refresh SEMANTICS.md for v0.172.0
- Refresh SECURITY.md for v0.172.0
- Refresh README.md for v0.172.0
- Refresh OPERATIONS.md for v0.172.0
- Refresh INTERFACES.md for v0.172.0
- Refresh INTENT.md for v0.172.0
- Refresh ARCHITECTURE.md for v0.172.0
- Integrate current signed master
- Refresh .manifest.json for v0.172.0
- Refresh VALIDATION.md for v0.172.0
- Refresh SEMANTICS.md for v0.172.0
- Refresh SECURITY.md for v0.172.0
- Refresh README.md for v0.172.0
- Refresh OPERATIONS.md for v0.172.0
- Refresh INTERFACES.md for v0.172.0
- Refresh INTENT.md for v0.172.0
- Refresh ARCHITECTURE.md for v0.172.0
- Refresh Dockerfile.decapod for v0.172.0
- Integrate current signed master
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Integrate the accepted artifact download fix
- Refresh managed Dockerfile for v0.171.7
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Integrate accepted v0.171.7 release metadata
- Record spec reviews on the current accepted base
- Refresh .manifest.json after strict workbranch review
- Refresh VALIDATION.md after strict workbranch review
- Refresh SEMANTICS.md after strict workbranch review
- Refresh SECURITY.md after strict workbranch review
- Refresh README.md after strict workbranch review
- Refresh OPERATIONS.md after strict workbranch review
- Refresh INTERFACES.md after strict workbranch review
- Refresh INTENT.md after strict workbranch review
- Refresh ARCHITECTURE.md after strict workbranch review
- Integrate accepted strict workbranch review
- Refresh .manifest.json for v0.171.6
- Refresh VALIDATION.md for v0.171.6
- Refresh SEMANTICS.md for v0.171.6
- Refresh SECURITY.md for v0.171.6
- Refresh README.md for v0.171.6
- Refresh OPERATIONS.md for v0.171.6
- Refresh INTERFACES.md for v0.171.6
- Refresh INTENT.md for v0.171.6
- Refresh ARCHITECTURE.md for v0.171.6
- Refresh Dockerfile.decapod for v0.171.6
- Record the reviewed controller proof source inventory
- Document release host workflow admission proof
- Verify path-bound release host workflow admission
- Admit the reviewed release host workflow digest

## [0.173.1](https://github.com/DecapodLabs/decapod/compare/v0.173.0...v0.173.1) - 2026-12-03

### Other

- Refresh .manifest.json for v0.173.0
- Refresh VALIDATION.md for v0.173.0
- Refresh SEMANTICS.md for v0.173.0
- Refresh SECURITY.md for v0.173.0
- Refresh README.md for v0.173.0
- Refresh OPERATIONS.md for v0.173.0
- Refresh INTERFACES.md for v0.173.0
- Refresh INTENT.md for v0.173.0
- Refresh ARCHITECTURE.md for v0.173.0
- Refresh Dockerfile.decapod for v0.173.0
- Integrate current signed master
- Refresh .manifest.json for v0.172.4
- Refresh VALIDATION.md for v0.172.4
- Refresh SEMANTICS.md for v0.172.4
- Refresh SECURITY.md for v0.172.4
- Refresh README.md for v0.172.4
- Refresh OPERATIONS.md for v0.172.4
- Refresh INTERFACES.md for v0.172.4
- Refresh INTENT.md for v0.172.4
- Refresh ARCHITECTURE.md for v0.172.4
- Refresh Dockerfile.decapod for v0.172.4
- Integrate signed v0.172.4 metadata
- Refresh .manifest.json for v0.172.3
- Refresh VALIDATION.md for v0.172.3
- Refresh SEMANTICS.md for v0.172.3
- Refresh SECURITY.md for v0.172.3
- Refresh README.md for v0.172.3
- Refresh OPERATIONS.md for v0.172.3
- Refresh INTERFACES.md for v0.172.3
- Refresh INTENT.md for v0.172.3
- Refresh ARCHITECTURE.md for v0.172.3
- Integrate current signed master
- Refresh .manifest.json for v0.172.3
- Refresh VALIDATION.md for v0.172.3
- Refresh SEMANTICS.md for v0.172.3
- Refresh SECURITY.md for v0.172.3
- Refresh README.md for v0.172.3
- Refresh OPERATIONS.md for v0.172.3
- Refresh INTERFACES.md for v0.172.3
- Refresh INTENT.md for v0.172.3
- Refresh ARCHITECTURE.md for v0.172.3
- Refresh Dockerfile.decapod for v0.172.3
- Integrate signed v0.172.3 metadata
- Refresh .manifest.json for v0.172.2
- Refresh VALIDATION.md for v0.172.2
- Refresh SEMANTICS.md for v0.172.2
- Refresh SECURITY.md for v0.172.2
- Refresh README.md for v0.172.2
- Refresh OPERATIONS.md for v0.172.2
- Refresh INTERFACES.md for v0.172.2
- Refresh INTENT.md for v0.172.2
- Refresh ARCHITECTURE.md for v0.172.2
- Integrate current signed master
- Refresh .manifest.json for broker liveness fixture
- Refresh SEMANTICS.md for broker liveness fixture
- Refresh SECURITY.md for broker liveness fixture
- Refresh README.md for broker liveness fixture
- Refresh OPERATIONS.md for broker liveness fixture
- Refresh INTERFACES.md for broker liveness fixture
- Refresh INTENT.md for broker liveness fixture
- Refresh ARCHITECTURE.md for broker liveness fixture
- Refresh Dockerfile.decapod for broker liveness fixture
- Document the controlled broker liveness fixture
- Control the broker probe child lifetime with its input pipe

## [0.173.0](https://github.com/DecapodLabs/decapod/compare/v0.172.4...v0.173.0) - 2026-12-03

### Added

- *(security)* integrate causal execution witnesses, lifecycle security profiles, and dactyl-db 0.23.0 ([#2145](https://github.com/DecapodLabs/decapod/pull/2145))

### Other

- *(docker)* restore v0.172.4 managed Dockerfile.decapod pin
- Refresh .manifest.json for v0.172.4
- Refresh VALIDATION.md for v0.172.4
- Refresh SEMANTICS.md for v0.172.4
- Refresh SECURITY.md for v0.172.4
- Refresh README.md for v0.172.4
- Refresh OPERATIONS.md for v0.172.4
- Refresh INTERFACES.md for v0.172.4
- Refresh INTENT.md for v0.172.4
- Refresh ARCHITECTURE.md for v0.172.4
- Refresh Dockerfile.decapod for v0.172.4
- Integrate signed v0.172.4 metadata
- Refresh .manifest.json for v0.172.3
- Refresh VALIDATION.md for v0.172.3
- Refresh SEMANTICS.md for v0.172.3
- Refresh SECURITY.md for v0.172.3
- Refresh README.md for v0.172.3
- Refresh OPERATIONS.md for v0.172.3
- Refresh INTERFACES.md for v0.172.3
- Refresh INTENT.md for v0.172.3
- Refresh ARCHITECTURE.md for v0.172.3
- Integrate current signed master
- Refresh .manifest.json for v0.172.3
- Refresh VALIDATION.md for v0.172.3
- Refresh SEMANTICS.md for v0.172.3
- Refresh SECURITY.md for v0.172.3
- Refresh README.md for v0.172.3
- Refresh OPERATIONS.md for v0.172.3
- Refresh INTERFACES.md for v0.172.3
- Refresh INTENT.md for v0.172.3
- Refresh ARCHITECTURE.md for v0.172.3
- Refresh Dockerfile.decapod for v0.172.3
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Refresh Dockerfile.decapod for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Integrate the accepted artifact download fix
- Refresh managed Dockerfile for v0.171.7
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Integrate the accepted v0.171.7 baseline
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile PR #2103 with accepted Local knowledge custody
- Refresh the managed specification manifest for v0.171.3
- Refresh the semantics contract snapshot
- Refresh the security contract snapshot
- Refresh the specification overview snapshot
- Refresh the operations contract snapshot
- Refresh the interfaces contract snapshot
- Refresh the intent contract snapshot
- Refresh the architecture contract snapshot
- Refresh the managed Dockerfile for v0.171.3
- Refresh the validation contract snapshot for v0.171.3
- Review v0.171.3 proof sources for Local session cleanup
- Reconcile and checkpoint the accepted v0.171.3 release
- Record the Local session cleanup spec review
- Merge accepted task lineage into Local session cleanup
- Record the candidate spec review against current master
- Reconcile the candidate with the accepted task-branch fix
- Correct the Local session architecture review disposition
- Record Local session cleanup evidence and spec review
- Attest .manifest.json for Local session expiry
- Attest VALIDATION.md for Local session expiry
- Attest SEMANTICS.md for Local session expiry
- Attest SECURITY.md for Local session expiry
- Attest README.md for Local session expiry
- Attest OPERATIONS.md for Local session expiry
- Attest INTERFACES.md for Local session expiry
- Attest INTENT.md for Local session expiry
- Attest ARCHITECTURE.md for Local session expiry
- Document Local session cleanup custody
- Exercise linked checkout session expiry and replacement
- Scope session expiry transactions to the bound task
- Route expired sessions through checkout custody

## [0.172.4](https://github.com/DecapodLabs/decapod/compare/v0.172.3...v0.172.4) - 2026-12-03

### Other

- Refresh .manifest.json for v0.172.3
- Refresh VALIDATION.md for v0.172.3
- Refresh SEMANTICS.md for v0.172.3
- Refresh SECURITY.md for v0.172.3
- Refresh README.md for v0.172.3
- Refresh OPERATIONS.md for v0.172.3
- Refresh INTERFACES.md for v0.172.3
- Refresh INTENT.md for v0.172.3
- Refresh ARCHITECTURE.md for v0.172.3
- Refresh Dockerfile.decapod for v0.172.3
- Integrate signed v0.172.3 metadata
- Refresh .manifest.json for v0.172.2
- Refresh VALIDATION.md for v0.172.2
- Refresh SEMANTICS.md for v0.172.2
- Refresh SECURITY.md for v0.172.2
- Refresh README.md for v0.172.2
- Refresh OPERATIONS.md for v0.172.2
- Refresh INTERFACES.md for v0.172.2
- Refresh INTENT.md for v0.172.2
- Refresh ARCHITECTURE.md for v0.172.2
- Integrate current signed master
- Refresh .manifest.json for v0.172.2
- Refresh VALIDATION.md for v0.172.2
- Refresh SEMANTICS.md for v0.172.2
- Refresh SECURITY.md for v0.172.2
- Refresh README.md for v0.172.2
- Refresh OPERATIONS.md for v0.172.2
- Refresh INTERFACES.md for v0.172.2
- Refresh INTENT.md for v0.172.2
- Refresh ARCHITECTURE.md for v0.172.2
- Refresh Dockerfile.decapod for v0.172.2
- Integrate signed v0.172.2 metadata
- Refresh .manifest.json for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Refresh Dockerfile.decapod for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Integrate the accepted artifact download fix
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Refresh Dockerfile.decapod for v0.171.7
- Integrate the accepted v0.171.7 baseline
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile PR #2102 with accepted Local knowledge custody
- Record the passing release projection regression
- Refresh the managed specification manifest for v0.171.3
- Refresh the semantics contract snapshot
- Refresh the security contract snapshot
- Refresh the specification overview snapshot
- Refresh the operations contract snapshot
- Refresh the interfaces contract snapshot
- Refresh the intent contract snapshot
- Refresh the architecture contract snapshot
- Refresh the managed Dockerfile for v0.171.3
- Review the v0.171.3 proof source inventory
- Document the release projection preflight and regression
- Detect stale release projections before GitHub snapshot handoff

## [0.172.3](https://github.com/DecapodLabs/decapod/compare/v0.172.2...v0.172.3) - 2026-12-03

### Other

- Refresh .manifest.json for v0.172.2
- Refresh VALIDATION.md for v0.172.2
- Refresh SEMANTICS.md for v0.172.2
- Refresh SECURITY.md for v0.172.2
- Refresh README.md for v0.172.2
- Refresh OPERATIONS.md for v0.172.2
- Refresh INTERFACES.md for v0.172.2
- Refresh INTENT.md for v0.172.2
- Refresh ARCHITECTURE.md for v0.172.2
- Refresh Dockerfile.decapod for v0.172.2
- Integrate signed v0.172.2 metadata
- Refresh .manifest.json for v0.172.1
- Integrate current signed master
- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Refresh Dockerfile.decapod for v0.172.1
- Integrate signed v0.172.1 release metadata
- Refresh .manifest.json for v0.172.0
- Refresh VALIDATION.md for v0.172.0
- Refresh SEMANTICS.md for v0.172.0
- Refresh SECURITY.md for v0.172.0
- Refresh README.md for v0.172.0
- Refresh OPERATIONS.md for v0.172.0
- Refresh INTERFACES.md for v0.172.0
- Refresh INTENT.md for v0.172.0
- Refresh ARCHITECTURE.md for v0.172.0
- Integrate current signed master
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Integrate the accepted artifact download fix
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Refresh Dockerfile.decapod for v0.171.7
- Integrate the accepted v0.171.7 baseline
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile no-default-feature builds with accepted Local knowledge custody
- Refresh the managed specification manifest for v0.171.3
- Refresh the semantics contract snapshot
- Refresh the security contract snapshot
- Refresh the specification overview snapshot
- Refresh the operations contract snapshot
- Refresh the interfaces contract snapshot
- Refresh the intent contract snapshot
- Refresh the architecture contract snapshot
- Refresh the managed Dockerfile for v0.171.3
- Refresh the validation contract snapshot for v0.171.3
- Review v0.171.3 proof sources for no-default-feature build repair
- Reconcile no-default-feature build repair with accepted v0.171.3
- Record the candidate spec review against current master
- Reconcile the candidate with the accepted task-branch fix
- Record the feature-boundary spec review
- Attest .manifest.json for the feature boundary repair
- Attest VALIDATION.md for the feature boundary repair
- Attest SEMANTICS.md for the feature boundary repair
- Attest SECURITY.md for the feature boundary repair
- Attest README.md for the feature boundary repair
- Attest OPERATIONS.md for the feature boundary repair
- Attest INTERFACES.md for the feature boundary repair
- Attest INTENT.md for the feature boundary repair
- Attest ARCHITECTURE.md for the feature boundary repair
- Document the compile-time connector and custody boundaries
- Type the feature-disabled task custody fallback
- Guard the optional Propodus connector origin

## [0.172.2](https://github.com/DecapodLabs/decapod/compare/v0.172.1...v0.172.2) - 2026-12-03

### Other

- Refresh .manifest.json for v0.172.1
- Refresh VALIDATION.md for v0.172.1
- Refresh SEMANTICS.md for v0.172.1
- Refresh SECURITY.md for v0.172.1
- Refresh README.md for v0.172.1
- Refresh OPERATIONS.md for v0.172.1
- Refresh INTERFACES.md for v0.172.1
- Refresh INTENT.md for v0.172.1
- Refresh ARCHITECTURE.md for v0.172.1
- Refresh Dockerfile.decapod for v0.172.1
- Integrate signed v0.172.1 release metadata
- Refresh .manifest.json for v0.172.0
- Refresh VALIDATION.md for v0.172.0
- Refresh SEMANTICS.md for v0.172.0
- Refresh SECURITY.md for v0.172.0
- Refresh README.md for v0.172.0
- Refresh OPERATIONS.md for v0.172.0
- Refresh INTERFACES.md for v0.172.0
- Refresh INTENT.md for v0.172.0
- Refresh ARCHITECTURE.md for v0.172.0
- Integrate current signed master
- Refresh .manifest.json for v0.172.0
- Refresh VALIDATION.md for v0.172.0
- Refresh SEMANTICS.md for v0.172.0
- Refresh SECURITY.md for v0.172.0
- Refresh README.md for v0.172.0
- Refresh OPERATIONS.md for v0.172.0
- Refresh INTERFACES.md for v0.172.0
- Refresh INTENT.md for v0.172.0
- Refresh ARCHITECTURE.md for v0.172.0
- Refresh Dockerfile.decapod for v0.172.0
- Integrate current signed master
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Integrate the accepted artifact download fix
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Refresh Dockerfile.decapod for v0.171.7
- Integrate the accepted v0.171.7 baseline
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile the Supabase consumer reference with accepted Local knowledge custody
- Refresh the managed specification manifest for v0.171.3
- Refresh the semantics contract snapshot
- Refresh the security contract snapshot
- Refresh the specification overview snapshot
- Refresh the operations contract snapshot
- Refresh the interfaces contract snapshot
- Refresh the intent contract snapshot
- Refresh the architecture contract snapshot
- Refresh the managed Dockerfile for v0.171.3
- Refresh the validation contract snapshot for v0.171.3
- Review v0.171.3 proof sources for Supabase consumer release guide
- Reconcile Supabase consumer release guide with accepted v0.171.3
- Record the candidate spec review against current master
- Reconcile the candidate with the accepted task-branch fix
- Record the consumer guide documentation review
- Attest the consumer guide dependency documentation
- Record the SDK adoption as historical validation evidence
- Point the consumer guide to the active dependency pins

## [0.172.1](https://github.com/DecapodLabs/decapod/compare/v0.172.0...v0.172.1) - 2026-12-03

### Other

- Refresh .manifest.json for v0.172.0
- Refresh VALIDATION.md for v0.172.0
- Refresh SEMANTICS.md for v0.172.0
- Refresh SECURITY.md for v0.172.0
- Refresh README.md for v0.172.0
- Refresh OPERATIONS.md for v0.172.0
- Refresh INTERFACES.md for v0.172.0
- Refresh INTENT.md for v0.172.0
- Refresh ARCHITECTURE.md for v0.172.0
- Refresh Dockerfile.decapod for v0.172.0
- Integrate current signed master
- Refresh .manifest.json for v0.171.8
- Refresh VALIDATION.md for v0.171.8
- Refresh SEMANTICS.md for v0.171.8
- Refresh SECURITY.md for v0.171.8
- Refresh README.md for v0.171.8
- Refresh OPERATIONS.md for v0.171.8
- Refresh INTERFACES.md for v0.171.8
- Refresh INTENT.md for v0.171.8
- Refresh ARCHITECTURE.md for v0.171.8
- Integrate current signed master
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Integrate the accepted artifact download fix
- Refresh managed Dockerfile for v0.171.7
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Integrate accepted v0.171.7 release metadata
- Record spec reviews on the current accepted base
- Refresh .manifest.json after strict workbranch review
- Refresh VALIDATION.md after strict workbranch review
- Refresh SEMANTICS.md after strict workbranch review
- Refresh SECURITY.md after strict workbranch review
- Refresh README.md after strict workbranch review
- Refresh OPERATIONS.md after strict workbranch review
- Refresh INTERFACES.md after strict workbranch review
- Refresh INTENT.md after strict workbranch review
- Refresh ARCHITECTURE.md after strict workbranch review
- Integrate accepted strict workbranch review
- Refresh .manifest.json for v0.171.6
- Refresh VALIDATION.md for v0.171.6
- Refresh SEMANTICS.md for v0.171.6
- Refresh SECURITY.md for v0.171.6
- Refresh README.md for v0.171.6
- Refresh OPERATIONS.md for v0.171.6
- Refresh INTERFACES.md for v0.171.6
- Refresh INTENT.md for v0.171.6
- Refresh ARCHITECTURE.md for v0.171.6
- Refresh Dockerfile.decapod for v0.171.6
- Record the reviewed v0.171.6 proof source inventory
- Integrate signed v0.171.6 release metadata
- Refresh .manifest.json after accepted MCP negotiation
- Refresh VALIDATION.md after accepted MCP negotiation
- Refresh SEMANTICS.md after accepted MCP negotiation
- Refresh SECURITY.md after accepted MCP negotiation
- Refresh README.md after accepted MCP negotiation
- Refresh OPERATIONS.md after accepted MCP negotiation
- Refresh INTERFACES.md after accepted MCP negotiation
- Refresh INTENT.md after accepted MCP negotiation
- Refresh ARCHITECTURE.md after accepted MCP negotiation
- Integrate accepted MCP negotiation into the quota fixture repair
- Refresh .manifest.json for v0.171.5
- Refresh VALIDATION.md for v0.171.5
- Refresh SEMANTICS.md for v0.171.5
- Refresh SECURITY.md for v0.171.5
- Refresh README.md for v0.171.5
- Refresh OPERATIONS.md for v0.171.5
- Refresh INTERFACES.md for v0.171.5
- Refresh INTENT.md for v0.171.5
- Refresh ARCHITECTURE.md for v0.171.5
- Refresh Dockerfile.decapod for v0.171.5
- Record the reviewed v0.171.5 proof source inventory
- Integrate signed v0.171.5 release metadata
- Refresh the quota fixture manifest on current master
- Integrate accepted Actions documentation into the quota fixture repair
- Refresh .manifest.json for v0.171.4
- Refresh VALIDATION.md for v0.171.4
- Refresh SEMANTICS.md for v0.171.4
- Refresh SECURITY.md for v0.171.4
- Refresh README.md for v0.171.4
- Refresh OPERATIONS.md for v0.171.4
- Refresh INTERFACES.md for v0.171.4
- Refresh INTENT.md for v0.171.4
- Refresh ARCHITECTURE.md for v0.171.4
- Refresh Dockerfile.decapod for v0.171.4
- Review the v0.171.4 proof inventory for the quota fixture repair
- Record Linux executable fixture isolation in validation
- Keep GitHub quota fixture writes out of the parallel test process

## [0.172.0](https://github.com/DecapodLabs/decapod/compare/v0.171.9...v0.172.0) - 2026-12-02

### Added

- *(security)* harden #2031/#1964 provenance qualification, durable replay, and real-boundary enforcement

### Other

- *(governance)* refresh managed Dockerfile.decapod pin for v0.171.9

## [0.171.9](https://github.com/DecapodLabs/decapod/compare/v0.171.8...v0.171.9) - 2026-12-02

### Added

- *(security)* add harness-independent action admission, effect reconciliation, and assurance boundary binding (#2031, #1964)

### Other

- *(merge)* integrate origin/master v0.171.8 and refresh release pins
- *(governance)* record explicit spec reviews for #2031 and #1964

## [0.171.8](https://github.com/DecapodLabs/decapod/compare/v0.171.7...v0.171.8) - 2026-12-02

### Other

- Refresh managed Dockerfile for v0.171.7
- Refresh .manifest.json for v0.171.7
- Refresh VALIDATION.md for v0.171.7
- Refresh SEMANTICS.md for v0.171.7
- Refresh SECURITY.md for v0.171.7
- Refresh README.md for v0.171.7
- Refresh OPERATIONS.md for v0.171.7
- Refresh INTERFACES.md for v0.171.7
- Refresh INTENT.md for v0.171.7
- Refresh ARCHITECTURE.md for v0.171.7
- Integrate accepted v0.171.7 release metadata
- Refresh .manifest.json after strict workbranch review
- Refresh VALIDATION.md after strict workbranch review
- Refresh SEMANTICS.md after strict workbranch review
- Refresh SECURITY.md after strict workbranch review
- Refresh README.md after strict workbranch review
- Refresh OPERATIONS.md after strict workbranch review
- Refresh INTERFACES.md after strict workbranch review
- Refresh INTENT.md after strict workbranch review
- Refresh ARCHITECTURE.md after strict workbranch review
- Integrate accepted strict workbranch review
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile PR #2105 with accepted Local knowledge custody
- Refresh the managed specification manifest for v0.171.3
- Refresh the semantics contract snapshot
- Refresh the security contract snapshot
- Refresh the specification overview snapshot
- Refresh the operations contract snapshot
- Refresh the interfaces contract snapshot
- Refresh the intent contract snapshot
- Refresh the architecture contract snapshot
- Refresh the managed Dockerfile for v0.171.3
- Refresh the validation contract snapshot for v0.171.3
- Review v0.171.3 proof sources for GitHub artifact recovery
- Reconcile artifact recovery with the accepted v0.171.3 release
- Record bounded GitHub artifact recovery verification
- Attest .manifest.json for bounded GitHub artifact recovery
- Attest VALIDATION.md for bounded GitHub artifact recovery
- Attest SEMANTICS.md for bounded GitHub artifact recovery
- Attest SECURITY.md for bounded GitHub artifact recovery
- Attest README.md for bounded GitHub artifact recovery
- Attest OPERATIONS.md for bounded GitHub artifact recovery
- Attest INTERFACES.md for bounded GitHub artifact recovery
- Attest INTENT.md for bounded GitHub artifact recovery
- Attest ARCHITECTURE.md for bounded GitHub artifact recovery
- Record independent archive authority across retries
- Specify GitHub artifact error and handoff output
- Describe bounded exact archive retry
- Record bounded GitHub artifact recovery intent
- Point unresolved artifact transport errors to the verified handoff
- Retry typed temporary GitHub artifact reads within the original budget

## [0.171.7](https://github.com/DecapodLabs/decapod/compare/v0.171.6...v0.171.7) - 2026-12-02

### Other

- Refresh .manifest.json for v0.171.6
- Refresh VALIDATION.md for v0.171.6
- Refresh SEMANTICS.md for v0.171.6
- Refresh SECURITY.md for v0.171.6
- Refresh README.md for v0.171.6
- Refresh OPERATIONS.md for v0.171.6
- Refresh INTERFACES.md for v0.171.6
- Refresh INTENT.md for v0.171.6
- Refresh ARCHITECTURE.md for v0.171.6
- Refresh Dockerfile.decapod for v0.171.6
- Record the reviewed v0.171.6 proof source inventory
- Integrate current signed master into strict source review
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile strict release review with accepted Local knowledge custody
- Refresh the managed specification manifest for v0.171.3
- Refresh the semantics contract snapshot
- Document the accepted release review trust boundary
- Refresh the specification overview snapshot
- Refresh the operations contract snapshot
- Refresh the interfaces contract snapshot
- Refresh the intent contract snapshot
- Refresh the architecture contract snapshot
- Refresh the managed Dockerfile for v0.171.3
- Review the v0.171.3 proof source inventory
- Document proof admission after accepted metadata releases
- Exercise reviewed release merges and reject source drift
- Carry strict source review across accepted metadata releases

## [0.171.6](https://github.com/DecapodLabs/decapod/compare/v0.171.5...v0.171.6) - 2026-12-02

### Other

- Refresh .manifest.json for v0.171.5
- Refresh VALIDATION.md for v0.171.5
- Refresh SEMANTICS.md for v0.171.5
- Refresh SECURITY.md for v0.171.5
- Refresh README.md for v0.171.5
- Refresh OPERATIONS.md for v0.171.5
- Refresh INTERFACES.md for v0.171.5
- Refresh INTENT.md for v0.171.5
- Refresh ARCHITECTURE.md for v0.171.5
- Refresh Dockerfile.decapod for v0.171.5
- Record the reviewed v0.171.5 proof source inventory
- Integrate signed v0.171.5 release metadata
- Refresh .manifest.json after accepted Actions documentation
- Integrate the accepted GitHub Actions admission documentation
- Refresh .manifest.json for v0.171.4
- Refresh VALIDATION.md for v0.171.4
- Refresh SEMANTICS.md for v0.171.4
- Refresh SECURITY.md for v0.171.4
- Refresh README.md for v0.171.4
- Refresh OPERATIONS.md for v0.171.4
- Refresh INTERFACES.md for v0.171.4
- Refresh INTENT.md for v0.171.4
- Refresh ARCHITECTURE.md for v0.171.4
- Refresh Dockerfile.decapod for v0.171.4
- Review the accepted v0.171.4 proof source inventory
- Integrate the accepted v0.171.4 release metadata
- Refresh VALIDATION.md for accepted Local knowledge custody
- Refresh SEMANTICS.md for accepted Local knowledge custody
- Refresh SECURITY.md for accepted Local knowledge custody
- Refresh README.md for accepted Local knowledge custody
- Refresh OPERATIONS.md for accepted Local knowledge custody
- Refresh INTERFACES.md for accepted Local knowledge custody
- Refresh INTENT.md for accepted Local knowledge custody
- Refresh ARCHITECTURE.md for accepted Local knowledge custody
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile MCP version negotiation with accepted Local knowledge custody
- Record MCP version negotiation verification
- Attest .manifest.json for MCP version negotiation
- Attest VALIDATION.md for MCP version negotiation
- Attest SEMANTICS.md for MCP version negotiation
- Attest SECURITY.md for MCP version negotiation
- Attest README.md for MCP version negotiation
- Attest OPERATIONS.md for MCP version negotiation
- Attest INTERFACES.md for MCP version negotiation
- Attest INTENT.md for MCP version negotiation
- Attest ARCHITECTURE.md for MCP version negotiation
- Specify the supported MCP version response
- Describe MCP initialization version selection
- Record the MCP version negotiation intent
- Record the Grok Build version negotiation result
- Document MCP initialization version selection
- Verify MCP version selection through stdio and admission
- Choose a supported MCP version for initialization

## [0.171.5](https://github.com/DecapodLabs/decapod/compare/v0.171.4...v0.171.5) - 2026-12-02

### Other

- Refresh .manifest.json for v0.171.4
- Refresh VALIDATION.md for v0.171.4
- Refresh SEMANTICS.md for v0.171.4
- Refresh SECURITY.md for v0.171.4
- Refresh README.md for v0.171.4
- Refresh OPERATIONS.md for v0.171.4
- Refresh INTERFACES.md for v0.171.4
- Refresh INTENT.md for v0.171.4
- Refresh ARCHITECTURE.md for v0.171.4
- Refresh Dockerfile.decapod for v0.171.4
- Review the v0.171.4 proof inventory for validation documentation
- Record the live GitHub Actions and signature requirements
- Integrate accepted v0.171.4 release metadata
- Refresh .manifest.json for accepted Local knowledge custody
- Reconcile active GitHub merge requirements with accepted Local knowledge custody
- Record the GitHub check docs spec review
- Reconcile the live GitHub check docs with accepted master
- Record the candidate spec review against current master
- Reconcile the candidate with the accepted task-branch fix
- Record the validation documentation review
- Attest the documented GitHub validation checks
- Label the original Buildkite proof in the acceptance record
- Document the active GitHub Actions merge checks

## [0.171.4](https://github.com/DecapodLabs/decapod/compare/v0.171.3...v0.171.4) - 2026-12-02

### Other

- Refresh the managed specification manifest for v0.171.3
- Refresh the semantics contract snapshot
- Refresh the security contract snapshot
- Refresh the specification overview snapshot
- Refresh the operations contract snapshot
- Refresh the interfaces contract snapshot
- Refresh the intent contract snapshot
- Refresh the architecture contract snapshot
- Refresh the managed Dockerfile for v0.171.3
- Refresh the validation contract snapshot for v0.171.3
- Review v0.171.3 proof sources for the Local knowledge witness
- Reconcile and checkpoint the accepted v0.171.3 release
- Record the witness specification review against current master
- Reconcile the Local correction witness with accepted task lineage recovery
- Refresh the generated .manifest.json acceptance projection
- Document the measured Local knowledge acceptance cases
- Record the Local knowledge acceptance spec review
- Refresh the generated VALIDATION.md projection
- Refresh the generated SEMANTICS.md projection
- Refresh the generated SECURITY.md projection
- Refresh the generated README.md projection
- Refresh the generated OPERATIONS.md projection
- Refresh the generated INTERFACES.md projection
- Refresh the generated INTENT.md projection
- Refresh the generated ARCHITECTURE.md projection
- Refresh the generated .manifest.json projection
- Prove Local knowledge correction custody across worktrees

## [0.171.3](https://github.com/DecapodLabs/decapod/compare/v0.171.2...v0.171.3) - 2026-12-02

### Fixed

- *(todo)* pass task priority without an extra borrow
- *(migration)* recover missing task commitments from canonical evidence
- *(todo)* commit task creation with its federation provenance
- *(federation)* write generated task commitments on the active transaction

### Other

- *(specs)* refresh VALIDATION.md on the accepted task-binding base
- *(specs)* refresh SEMANTICS.md on the accepted task-binding base
- *(specs)* refresh SECURITY.md on the accepted task-binding base
- *(specs)* refresh README.md on the accepted task-binding base
- *(specs)* refresh OPERATIONS.md on the accepted task-binding base
- *(specs)* refresh INTERFACES.md on the accepted task-binding base
- *(specs)* refresh INTENT.md on the accepted task-binding base
- *(specs)* refresh ARCHITECTURE.md on the accepted task-binding base
- *(specs)* refresh .manifest.json on the accepted task-binding base
- Merge accepted managed-branch topic handling
- *(specs)* refresh VALIDATION.md after task lineage lint correction
- *(specs)* refresh SEMANTICS.md after task lineage lint correction
- *(specs)* refresh SECURITY.md after task lineage lint correction
- *(specs)* refresh README.md after task lineage lint correction
- *(specs)* refresh OPERATIONS.md after task lineage lint correction
- *(specs)* refresh INTERFACES.md after task lineage lint correction
- *(specs)* refresh INTENT.md after task lineage lint correction
- *(specs)* refresh ARCHITECTURE.md after task lineage lint correction
- *(specs)* refresh .manifest.json after task lineage lint correction
- *(specs)* refresh VALIDATION.md for task commitment lineage
- *(specs)* refresh SEMANTICS.md for task commitment lineage
- *(specs)* refresh SECURITY.md for task commitment lineage
- *(specs)* refresh README.md for task commitment lineage
- *(specs)* refresh OPERATIONS.md for task commitment lineage
- *(specs)* refresh INTERFACES.md for task commitment lineage
- *(specs)* refresh INTENT.md for task commitment lineage
- *(specs)* refresh ARCHITECTURE.md for task commitment lineage
- *(specs)* refresh .manifest.json for task commitment lineage
- *(specs)* record rollback and replay regression evidence
- *(specs)* preserve federation authority during lineage recovery
- *(specs)* record creation acknowledgement and recovery interfaces
- *(specs)* describe the atomic task commitment transaction
- *(specs)* define continuity for task creation provenance
- *(todo)* document supported task lineage recovery
- *(todo)* cover atomic commitment failure and legacy recovery
- Review task-ID specs against the new accepted base
- Merge accepted provider diagnostics into the task-ID fix
- Record managed branch task binding verification
- Attest .manifest.json for managed branch task binding
- Attest VALIDATION.md for managed branch task binding
- Attest SEMANTICS.md for managed branch task binding
- Attest SECURITY.md for managed branch task binding
- Attest README.md for managed branch task binding
- Attest OPERATIONS.md for managed branch task binding
- Attest INTERFACES.md for managed branch task binding
- Attest INTENT.md for managed branch task binding
- Attest ARCHITECTURE.md for managed branch task binding
- Specify task binding for descriptive branch names
- Describe generated task subject parsing
- Record the intent for descriptive managed branch topics
- Exercise canonical and legacy managed branch task IDs
- Keep descriptive topic words out of generated task binding
- Record provider diagnostic spec review
- Reconcile the accepted shard and historical completion fixes
- Refresh .manifest.json after the historical test assertion repair
- Refresh VALIDATION.md after the historical test assertion repair
- Refresh SEMANTICS.md after the historical test assertion repair
- Refresh README.md after the historical test assertion repair
- Refresh OPERATIONS.md after the historical test assertion repair
- Refresh SECURITY.md after the historical test assertion repair
- Refresh INTERFACES.md after the historical test assertion repair
- Refresh ARCHITECTURE.md after the historical test assertion repair
- Refresh INTENT.md after the historical test assertion repair
- Match the historical grant error directly in the regression
- Refresh the manifest for combined proof and completion fixes
- Refresh VALIDATION for combined proof and completion fixes
- Refresh SEMANTICS for combined proof and completion fixes
- Refresh README for combined proof and completion fixes
- Refresh OPERATIONS for combined proof and completion fixes
- Refresh SECURITY for combined proof and completion fixes
- Refresh INTERFACES for combined proof and completion fixes
- Refresh ARCHITECTURE for combined proof and completion fixes
- Refresh INTENT for combined proof and completion fixes
- Cover recorded custody and denied historical task grants
- Route exact commit completion through historical grant checks
- Enforce the current grant on verified historical completion
- Evaluate historical completion against recorded task custody
- Refresh the selective GitHub proof spec manifest
- Refresh VALIDATION for selective GitHub proof
- Refresh SEMANTICS for selective GitHub proof
- Refresh SECURITY for selective GitHub proof
- Refresh README for selective GitHub proof
- Refresh OPERATIONS for selective GitHub proof
- Refresh INTERFACES for selective GitHub proof
- Refresh ARCHITECTURE for selective GitHub proof
- Refresh INTENT for selective GitHub proof
- Use the reviewed GitHub matrix size for selective custody
- Refresh manifest after integrating accepted claim guidance
- Refresh VALIDATION after integrating accepted claim guidance
- Refresh SEMANTICS after integrating accepted claim guidance
- Refresh SECURITY after integrating accepted claim guidance
- Refresh README after integrating accepted claim guidance
- Refresh OPERATIONS after integrating accepted claim guidance
- Refresh INTERFACES after integrating accepted claim guidance
- Refresh INTENT after integrating accepted claim guidance
- Refresh ARCHITECTURE after integrating accepted claim guidance
- Integrate accepted local claim guidance
- Refresh manifest after the validation guard repair
- Refresh VALIDATION after the validation guard repair
- Refresh SEMANTICS after the validation guard repair
- Refresh SECURITY after the validation guard repair
- Refresh README after the validation guard repair
- Refresh OPERATIONS after the validation guard repair
- Refresh INTERFACES after the validation guard repair
- Refresh INTENT after the validation guard repair
- Refresh ARCHITECTURE after the validation guard repair
- Keep the validation wiring guard independent of comments
- Refresh the manifest after the inventory review
- Refresh the manifest after the inventory review
- Reconcile the proof inventory for v0.171.2
- Reconcile the proof inventory for v0.171.2
- Refresh manifest for accepted v0.171.2
- Refresh manifest for accepted v0.171.2
- Refresh dockerfile for accepted v0.171.2
- Refresh dockerfile for accepted v0.171.2
- Refresh VALIDATION for accepted v0.171.2
- Refresh VALIDATION for accepted v0.171.2
- Refresh SEMANTICS for accepted v0.171.2
- Refresh SEMANTICS for accepted v0.171.2
- Refresh SECURITY for accepted v0.171.2
- Refresh SECURITY for accepted v0.171.2
- Refresh README for accepted v0.171.2
- Refresh README for accepted v0.171.2
- Refresh OPERATIONS for accepted v0.171.2
- Refresh OPERATIONS for accepted v0.171.2
- Refresh INTERFACES for accepted v0.171.2
- Refresh INTERFACES for accepted v0.171.2
- Refresh INTENT for accepted v0.171.2
- Refresh INTENT for accepted v0.171.2
- Refresh ARCHITECTURE for accepted v0.171.2
- Refresh ARCHITECTURE for accepted v0.171.2
- Merge accepted v0.171.2 release metadata
- Merge accepted v0.171.2 release metadata
- Record exact-content publication spec reviews
- Record exact-content publication spec reviews
- Refresh the living-spec manifest
- Refresh VALIDATION spec attestation
- Refresh SEMANTICS spec attestation
- Refresh SECURITY spec attestation
- Refresh README spec attestation
- Refresh OPERATIONS spec attestation
- Refresh INTENT spec attestation
- Refresh ARCHITECTURE spec attestation
- Document the remote validation provider label
- Run the label regression through ordinary readiness admission
- Test remote provider labels before execution
- Report the configured remote validation provider
- Refresh the living-spec manifest
- Refresh VALIDATION spec attestation
- Refresh SEMANTICS spec attestation
- Refresh SECURITY spec attestation
- Refresh README spec attestation
- Refresh OPERATIONS spec attestation
- Refresh INTENT spec attestation
- Refresh ARCHITECTURE spec attestation
- Document exclusive claim recovery guidance
- Check recovery guidance under concurrent claims
- Guide denied exclusive TODO claimants

## [0.171.2](https://github.com/DecapodLabs/decapod/compare/v0.171.1...v0.171.2) - 2026-12-01

### Fixed

- *(governance)* check scope against staged accepted merges

### Other

- *(governance)* refresh the release-bound Dockerfile

## [0.171.1](https://github.com/DecapodLabs/decapod/compare/v0.171.0...v0.171.1) - 2026-11-30

### Added

- *(cloud)* use exact repository admission for contributors

### Fixed

- *(build)* lock the released Dactyl dependency for Bazel
- *(docs)* generate the contributor Cloud contract
- *(cloud)* use released Dactyl contributor transport

### Other

- Reconcile continuation after contributor admission
- Reconcile Cloud contributor login with Decapod 0.171.0
- Refresh the manifest after the proof inventory update
- Refresh the proof inventory for Decapod 0.171.0
- Refresh the managed Docker projection for continuation
- Reconcile task-bound continuation with Decapod 0.171.0
- Refresh the managed Docker projection for Decapod 0.170.1
- Reconcile continuation with the accepted v0.170.1 release
- Reconcile Cloud contributor activation with Decapod 0.170.1
- Refresh continuation proof material for the accepted v0.170.0 release
- Merge Decapod v0.170.0 into contributor admission
- Reconcile task-bound continuation with current accepted source
- Merge current accepted master into contributor admission
- Preserve the task-bound original during continuation orientation
- Merge accepted master into Cloud contributor admission
- Merge accepted storage contract into contributor change
- *(build)* audit the published Dactyl v0.22.0 crate
- *(governance)* bind current contributor spec reviews
- *(governance)* record current falsifiable claim
- *(cloud)* reconcile proof inputs for Dactyl v0.22.0
- Merge accepted Decapod v0.169.5 release
- Merge accepted documentation and preserve contributor admission
- *(cloud)* clarify contributor grant activation and agent continuation

## [0.171.0](https://github.com/DecapodLabs/decapod/compare/v0.170.1...v0.171.0) - 2026-11-30

### Added

- *(cloud)* interactive init/login walkthrough, origin session reuse, workspace cloud blocker, and baseline pre-build (#300, #301, #303, #304)

### Fixed

- *(tests)* apply rustfmt and update terminal_onboarding step-1 navigation

### Other

- *(specs)* pin managed Dockerfile to v0.170.1
- *(specs)* refresh 0.170.1 release-bound manifest and entrypoints
- *(governance)* reconcile reviewed_sources_digest for v0.170.1

## [0.170.1](https://github.com/DecapodLabs/decapod/compare/v0.170.0...v0.170.1) - 2026-11-29

### Other

- *(specs)* refresh manifest config_input_hash for v0.170.0
- *(config)* reconcile reviewed_sources_digest for v0.170.0
- *(governance)* record v0.170.0 qualification claim
- *(governance)* record spec reviews for v0.170.0 qualification
- *(release)* refresh v0.170.0 surfaces and qualify GHA-only publication (#1069, #1070, #1398, #1573, #1890)

## [0.170.0](https://github.com/DecapodLabs/decapod/compare/v0.169.5...v0.170.0) - 2026-11-29

### Added

- *(governance)* add claim-level epistemic status and admissible support contract ([#2023](https://github.com/DecapodLabs/decapod/pull/2023))
- *(counterexample)* add #2010 acceptance #5 held-out paired benchmark and budget gate
- *(continuity)* add #2025 governing question continuity and loop/deflection detection
- *(professional-defaults)* add ClosedUnmerged delivery state and canonical outcome handoff (#1981, #1982, #1983)
- *(interop,resilience)* Grok Build trust-scoped packaging matrix and host-memory cold-continuation boundaries (#875, #1367)
- *(security)* add #1944 trust/edge gates, #1964 confinement assurance, and #1989 retrieval attribution
- *(cloud,rpc,verification)* Cloud workspace publish parity, counterexample.evaluate RPC, and compound recovery CLI proof (#1886, #2010, #2011)
- *(verification)* admit bounded executable counterexample producer/consumer contract ([#2010](https://github.com/DecapodLabs/decapod/pull/2010))
- *(governance)* deterministic minimal lawful recovery set solver for compound refusals ([#2011](https://github.com/DecapodLabs/decapod/pull/2011))
- *(storage,interop)* close Cloud MCP/Integration Dactyl parity, legacy PRAGMA removal, and #1735 ADR contracts (#1120, #1221, #1110, #1735)
- *(interop)* add A2A HTTP transport adapter and complete harness discovery lifecycle (#873, #875)
- *(cloud)* implement #1809 hosted lease fencing, crash recovery, and proof acceptance
- *(governance)* outcome-implied professional defaults, behavior-relevant proof & standing delivery endpoints (#1981, #1982, #1983)
- *(bindings,hosts)* wire N-API AbortSignal, CLI evalPrompt parity, and Wave 8 host pilot (#1277, #880)
- *(cloud)* wire Propodus 037 delegated grants into data db CLI and RPC ([#1568](https://github.com/DecapodLabs/decapod/pull/1568))
- *(trace)* expose whole-run host measurements
- *(docs)* polish side navigation, semantic rail lists, CSS cache versioning, and .menu-title fix ([#1995](https://github.com/DecapodLabs/decapod/pull/1995))
- *(cloud)* resolve hosted operational knowledge and decisions

### Fixed

- *(security)* register a2a.rs loopback transport in trust_egress_gate inventory (#1944, #873)
- *(tests)* wire GitHub Actions provider catalog and run endpoint in automatic_tests
- *(lint)* allow clippy::too_many_arguments on make_duty ([#1981](https://github.com/DecapodLabs/decapod/pull/1981))
- *(workunit)* support cold continuation inspection and drifted re-checkpoint ([#1367](https://github.com/DecapodLabs/decapod/pull/1367))
- *(validation)* stop repolling successful GitHub workflows
- *(cloud)* isolate context from retained Local knowledge
- *(cloud)* reject unsupported task claim options

### Other

- Merge Round 2 tracks for epistemic claims, causal attribution, question continuity, and counterexample benchmark
- Add bounded causal attribution verification and #2024 acceptance suite
- avoid literal legacy namespace strings in canary fixtures
- Merge Wave 2 batches A-D, sync generated docs, and fix sharding ETXTBSY race
- Harden compositional authority ([#1935](https://github.com/DecapodLabs/decapod/pull/1935)), compaction drift replay ([#1936](https://github.com/DecapodLabs/decapod/pull/1936)), and 56-session lifecycle ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- Merge master and open PRs #1990, #1991, #1993, #1996, #1998 into #2001
- *(book)* remove all em-dashes and apply no-ai-slop editorial polish
- *(book)* sync shell navigation to Proof and Research
- *(book)* elevate metacognition framing and search/SEO metadata
- pin cargo-dist release tarballs, add OfficialCli ETag/304 & Hop 2B selective-prepare runtime
- *(governance)* refresh spec reviews and seal #2007 checkpoint
- *(interop)* reconcile shipped MCP/A2A docs and qualify Grok Build setup ([#2007](https://github.com/DecapodLabs/decapod/pull/2007))
- *(readiness)* harden A-H acceptance, GHA carrier faults, and observed_path checks (#1069/#1070/#1398/#1890)
- merge origin/master ([#2006](https://github.com/DecapodLabs/decapod/pull/2006)) into hide-pricing docs branch
- *(governance)* record SECURITY.md unchanged-with-reason review
- merge origin/master ([#2005](https://github.com/DecapodLabs/decapod/pull/2005)) into hide-pricing docs branch
- *(book)* hide /pricing links and $50 claims while pricing page is hidden
- *(#1378,#1379,#1369)* root-UID 0o555 preflight, sqlite_hardening sync, Supabase 3-mode docs & #1896 alignment
- Merge accepted storage contract into contributor change
- Integrate accepted storage changes into PR delivery readback
- Integrate accepted storage changes into shared Cloud context
- Merge accepted storage contracts into Cloud claim guard
- Merge accepted storage contract changes into host measurements
- *(merge)* sync origin/master (PR #1997) and refresh living specs
- *(proof)* reconcile the accepted v0.169.5 source inventory
- *(decapod)* refresh v0.169.5 Dockerfile pin and entrypoints
- *(governance)* bind current publication spec reviews
- *(governance)* record current falsifiable claim
- *(proof)* reconcile reviewed_sources_digest for v0.169.5 base 170efc04a
- *(#1630)* unified field contracts, SQLite write triggers, storage owner proxy fix, and v0.169.1 benchmarks
- Observe exact PR delivery after interruption
- Merge accepted Decapod v0.169.5 for shared context validation
- Merge accepted Decapod 0.169.5 into Cloud claim guard
- Merge accepted Decapod v0.169.5 release
- Merge accepted Decapod docs for shared context validation
- Merge accepted documentation and preserve Cloud context isolation
- Merge accepted Decapod documentation into Cloud claim guard
- *(validation)* refresh reviewed 0.169.4 inventory
- *(cloud)* refresh the v0.169.4 workspace pin
- *(validation)* record reviewed 0.169.4 release inventory
- Merge accepted Decapod 0.169.4 for context validation

### Security

- *(trust)* enforce whole-src egress scanner, model_assets URL validation, and cloud revocation gate ([#1944](https://github.com/DecapodLabs/decapod/pull/1944))
- *(hardening)* container_signer origin/allowlist, atomic lcm replay, and crash/lease/assurance suites (#1934, #1935, #1936, #1964)

## [0.169.5](https://github.com/DecapodLabs/decapod/compare/v0.169.4...v0.169.5) - 2026-11-28

### Added

- *(docs)* upgrade OpenShell reading layout, code contrast, and header clearance ([#1977](https://github.com/DecapodLabs/decapod/pull/1977))

### Other

- *(proof)* reconcile reviewed_sources_digest for v0.169.4 base a2d7266db
- pin v0.169.4 Dockerfile and record PR claims (#1977, #1978)
- complete #1977 UI/copy/focus fixes and #1978 outcome prompt & standing delegation on v0.169.4
- Merge remote-tracking branch 'origin/master' into agent/antigravity/docs-01m8fjpadj5ywkv7
- *(book)* add coding-agent example prompt, anchor aliases, and spec refresh (#1977, #1978)
- update living specs and governance checkpoint (#1977, #1978)
- *(book)* streamline 3-route landing and first governed result quickstart ([#1978](https://github.com/DecapodLabs/decapod/pull/1978))
- *(book)* vendor self-hosted Geist fonts and OFL license ([#1977](https://github.com/DecapodLabs/decapod/pull/1977))

## [0.169.4](https://github.com/DecapodLabs/decapod/compare/v0.169.3...v0.169.4) - 2026-11-28

### Other

- refresh 0.169.3 Dockerfile pin
- refresh 0.169.3 manifest and Dockerfile pins
- reconcile reviewed_sources_digest for #1672 hop 1
- unbundle shards (#1672 hop 1), batch custody ([#1400](https://github.com/DecapodLabs/decapod/pull/1400)), next-hop release digest

## [0.169.3](https://github.com/DecapodLabs/decapod/compare/v0.169.2...v0.169.3) - 2026-11-28

### Fixed

- *(verify)* preserve INCOMPATIBLE_NATIVE_EXECUTABLE in scoped qa verify recover ([#1892](https://github.com/DecapodLabs/decapod/pull/1892))

### Other

- *(managed)* pin v0.169.2 Dockerfile.decapod and manifest for #1892
- *(proof)* reconcile reviewed_sources_digest for v0.169.2 base 78b9c0f18a ([#1892](https://github.com/DecapodLabs/decapod/pull/1892))

## [0.169.2](https://github.com/DecapodLabs/decapod/compare/v0.169.1...v0.169.2) - 2026-11-27

### Added

- *(docs)* publish mdBook canonicals, sitemap.xml, and llms.txt

### Other

- *(govern)* re-review ARCHITECTURE.md and SECURITY.md against clean fingerprint
- *(govern)* re-review INTERFACES.md against clean codebase fingerprint
- *(specs)* refresh living specs without bazel symlinks

## [0.169.1](https://github.com/DecapodLabs/decapod/compare/v0.169.0...v0.169.1) - 2026-11-27

### Added

- *(security)* bind guarantee matrix, cloud_proof receipt validation, and mutation suite ([#1964](https://github.com/DecapodLabs/decapod/pull/1964))

### Fixed

- *(validate)* cut GHA artifact RPC latency, support ci_local Cloud approvals, and add #1956/#1957 recovery docs/tests (#1400, #1573, #1833, #1956, #1957)

### Other

- *(governance)* merge v0.169.0 (27e71bc4e) into PR 4 and refresh v0.169.0 pins

## [0.169.0](https://github.com/DecapodLabs/decapod/compare/v0.168.0...v0.169.0) - 2026-11-27

### Added

- *(hosts)* Section 12 harness packaging, decapod-napi, Pi hooks & 3-arm outcomes (#875, #1277, #1095, #880)

## [0.168.0](https://github.com/DecapodLabs/decapod/compare/v0.167.0...v0.168.0) - 2026-11-27

### Fixed

- *(storage)* admit bounded non-JSON reflex configs and record spec reviews

### Other

- *(specs)* refresh manifest config_input_hash
- *(governance)* reconcile reviewed_sources_digest for v0.167.0 master
- Merge commit '7b5d5c2fd393e9d14e6c34bfbc2e25abaf34e83f' into agent/decapod-storage/code_01m8d592e2smqy78-storage-parity-bounds
- Merge remote-tracking branch 'origin/master' into agent/decapod-storage/code_01m8d592e2smqy78-storage-parity-bounds
- Merge remote-tracking branch 'origin/master' into agent/decapod-storage/code_01m8d592e2smqy78-storage-parity-bounds
- Merge remote-tracking branch 'origin/master' into agent/decapod-storage/code_01m8d592e2smqy78-storage-parity-bounds
- Merge remote-tracking branch 'origin/master' into agent/decapod-storage/code_01m8d592e2smqy78-storage-parity-bounds
- *(managed)* refresh specs manifest for v0.166.2 config hash
- *(governance)* record current-PR falsifiable claims for section 10
- *(section10)* enforce non-task bounds, O(N) compaction benchmarks, Cloud boundaries, and resilience parity

## [0.167.0](https://github.com/DecapodLabs/decapod/compare/v0.166.5...v0.167.0) - 2026-11-27

### Added

- *(cloud,rpc)* combine Wave 4 Cloud CLI, Cloud Workspace, and RPC failure recovery (#1896, #1886, #1948)

### Other

- *(governance)* record verified c4ba12707 checks for fresh attempt-1 custody run

## [0.166.5](https://github.com/DecapodLabs/decapod/compare/v0.166.4...v0.166.5) - 2026-11-27

### Added

- *(governance)* close Section 11 knowledge, constitution, admission & cloud grant gaps (#657, #1774, #1763, #1568)

### Other

- *(governance)* re-review SECURITY.md against merged origin/master
- *(governance)* re-review specs after origin/master merge
- *(specs)* refresh v0.166.4 Dockerfile pin and manifest
- Merge remote-tracking branch 'origin/master' into agent/decapod-gov/code_01m8d524nefyjt0n-section11-gov
- Merge remote-tracking branch 'origin/master' into agent/decapod-gov/code_01m8d524nefyjt0n-section11-gov
- *(specs)* refresh .manifest.json config_input_hash
- *(proof)* reconcile reviewed_sources_digest for v0.166.2 and #1774

## [0.166.4](https://github.com/DecapodLabs/decapod/compare/v0.166.3...v0.166.4) - 2026-11-27

### Other

- *(decapod)* refresh 0.166.3 Dockerfile pin for PR #1962
- Merge remote-tracking branch 'origin/master' into agent/decapod-docs/docs_01m8bmgp4g4caw1g-cloud-pricing-admin
- Merge remote-tracking branch 'origin/master' into agent/decapod-docs/docs_01m8bmgp4g4caw1g-cloud-pricing-admin
- *(proof)* reconcile reviewed_sources_digest for v0.166.2
- *(book)* update Decapod Cloud pricing and Organization Admin links

## [0.166.3](https://github.com/DecapodLabs/decapod/compare/v0.166.2...v0.166.3) - 2026-11-27

### Fixed

- *(ci)* align selective-core-2/3 selection with core_full ([#138](https://github.com/DecapodLabs/decapod/pull/138))

## [0.166.2](https://github.com/DecapodLabs/decapod/compare/v0.166.1...v0.166.2) - 2026-11-27

### Fixed

- *(snapshot)* validate selective status CUSTODY_* effective context bindings
- *(validate)* reconcile stale accepted-base inventory digest and test executor modes
- *(validate)* admit 100755 .sh scripts in executor_contract::capture

### Other

- *(specs)* refresh living specs cleanly without bazel symlinks
- *(validate_termination)* isolate PATH from container runtimes in stale-base CLI test
- *(governance)* record spec reviews for current codebase fingerprint
- *(validate)* add stale accepted-base CLI roundtrip and refresh spec reviews
- *(proof)* reconcile reviewed_sources_digest for v0.166.1

## [0.166.1](https://github.com/DecapodLabs/decapod/compare/v0.166.0...v0.166.1) - 2026-11-26

### Fixed

- *(policy)* complete #1949 non-proof manifest scoping, untruncated diagnostics, and no manual CLI prompt

### Other

- *(decapod)* refresh 0.166.0 managed manifest and Dockerfile pin

## [0.166.0](https://github.com/DecapodLabs/decapod/compare/v0.165.1...v0.166.0) - 2026-11-25

### Fixed

- *(policy)* scope repo.pr-readiness.v1 transitions and fix WAL checkpoint ([#1949](https://github.com/DecapodLabs/decapod/pull/1949))

## [0.165.1](https://github.com/DecapodLabs/decapod/compare/v0.165.0...v0.165.1) - 2026-11-25

### Other

- *(deps)* reconcile dactyl-db to =0.19.1 release

## [0.165.0](https://github.com/DecapodLabs/decapod/compare/v0.164.1...v0.165.0) - 2026-11-25

### Added

- *(trust)* enforce permanent trust invariants and egress gate ([#1944](https://github.com/DecapodLabs/decapod/pull/1944))

### Fixed

- *(security)* upgrade quinn-udp 0.5.16 and rustix 1.1.6 ([#1943](https://github.com/DecapodLabs/decapod/pull/1943))

### Other

- *(#1938,#1095)* kernel workload benchmarks, fail-closed bounded telemetry, and --device-id hyphen fix
- derived projection replay, compaction growth safety & knowledge convergence (#1936, #1630, #657)
- *(specs)* align Phase 2 spec symbols with src/ codes and signatures
- active lease renewal custody fix ([#1892](https://github.com/DecapodLabs/decapod/pull/1892)), multi-process fencing (#1935/#1763) & crash durability ([#1934](https://github.com/DecapodLabs/decapod/pull/1934))
- Hardening #1937: datastore and evidence encoding compatibility corpus & qualification suite
- *(specs)* clarify decapod validate --pre-build in SECURITY.md ([#1944](https://github.com/DecapodLabs/decapod/pull/1944))
- *(specs)* refresh living specs without bazel symlinks ([#1943](https://github.com/DecapodLabs/decapod/pull/1943))
- *(governance)* refresh specs and reviews after clippy fix ([#1943](https://github.com/DecapodLabs/decapod/pull/1943))
- *(security)* satisfy clippy range check in dependency policy ([#1943](https://github.com/DecapodLabs/decapod/pull/1943))
- *(governance)* record spec reviews for #1943

## [0.164.1](https://github.com/DecapodLabs/decapod/compare/v0.164.0...v0.164.1) - 2026-11-23

### Added

- *(ci,specs)* Wave 7 Shard A CI workflows, manifest move ([#1079](https://github.com/DecapodLabs/decapod/pull/1079)), specs.refresh ([#1122](https://github.com/DecapodLabs/decapod/pull/1122)), pre-build gate (#1047/#1134), governed docs_autosync ([#1388](https://github.com/DecapodLabs/decapod/pull/1388))

### Fixed

- *(tests)* isolate PATH from podman/docker in docs_sync_checkpoint_boundary fixture
- *(bazel,tests)* include docs_autosync assets in Bazel sandbox and materialize script in test scratch dir

### Other

- Merge remote-tracking branch 'origin/master' into agent/swarm-w7-ci/cicd_01m82r3tj9w64mfa-ci-workflows
- Merge remote-tracking branch 'origin/master' into agent/swarm-w7-ci/cicd_01m82r3tj9w64mfa-ci-workflows
- Merge remote-tracking branch 'origin/master' into agent/swarm-w7-ci/cicd_01m82r3tj9w64mfa-ci-workflows

## [0.164.0](https://github.com/DecapodLabs/decapod/compare/v0.163.0...v0.164.0) - 2026-11-23

### Added

- *(storage,rbac,knowledge,ts)* Wave 7 Shard B consolidation, data.compact, Propodus 037 RBAC, knowledge attestation, and TS/Pi contracts
- *(interop,observe,studies)* execution telemetry, MCP custody parity, observed receipts, polyglot init, and real-host/reviewer studies

### Fixed

- *(rpc)* mark data.compact session_required=true to match entry guard
- *(cloud,container)* Podman signer-socket splice/detection & Propodus Cloud Admin wire alignment

### Other

- Merge remote-tracking branch 'origin/master' into agent/swarm-w7-storage/refa_01m82r48qybtzak5-storage-rbac
- Merge remote-tracking branch 'origin/master' into agent/swarm-w7-storage/refa_01m82r48qybtzak5-storage-rbac

## [0.163.0](https://github.com/DecapodLabs/decapod/compare/v0.162.1...v0.163.0) - 2026-11-22

### Added

- *(governance)* obligation ledger, clarity/STE validator, historical exceptions, and formal obligations
- *(cloud)* implement #1878 DPoP E2E gateway and dactyl-db 0.19.0 Cloud Admin wiring
- *(houseboat)* add Houseboat engine (#852-#859), Darkmatter contract ([#1711](https://github.com/DecapodLabs/decapod/pull/1711)), TS/Pi SDK ([#1277](https://github.com/DecapodLabs/decapod/pull/1277)), and recovery/storage suites
- *(interop)* add 4-plane envelope, MCP/A2A adapters, capability/skill/rule registries & conformance (#870-#878, #1715-#1725, #1733, #1735)
- *(observe)* add read-only observability projections and harden HTTP RPC transport
- *(governance,workspace,analyze)* add maintenance wal-checkpoint, legacy recovery, readonly analyze & workspace diagnostics

### Fixed

- *(interop)* avoid literal legacy namespace token in registry.rs harness hints

### Other

- *(cloud)* pin dactyl-db =0.19.0 and checksum in release_dependency_policy
- Merge remote-tracking branch 'origin/master' into agent/swarm-w6-1878/feat_01m81s3sm3jet4vj-dpop-e2e
- *(merge)* reconcile PR #1922 with origin/master (782e9ce19, v0.162.1)
- Merge remote-tracking branch 'origin/master' into agent/swarm-w6-interop/code_01m81gnkzncv9qsk-interop
- Merge remote-tracking branch 'origin/master' into agent/swarm-w6-proj/secu_01m81fz0x05nhj39-projections
- Merge remote-tracking branch 'origin/master' into agent/swarm-w6-1878/feat_01m81s3sm3jet4vj-dpop-e2e
- *(workspace)* align workspace_interlock README assertion with init badge default
- reconcile origin/master (v0.162.1) into PR #1918

## [0.162.1](https://github.com/DecapodLabs/decapod/compare/v0.162.0...v0.162.1) - 2026-11-22

### Added

- *(validate,container,init)* qualify release-only transitions, privacy lints, headless podman, and badge

### Fixed

- *(deps,validate)* update url to 2.5.9 for RUSTSEC-2026-0592 and refresh v0.162.0 Dockerfile pin

### Other

- *(specs)* refresh clean codebase attestation without local bazel symlinks
- *(bazel)* update MODULE.bazel.lock for url 2.5.9

## [0.162.0](https://github.com/DecapodLabs/decapod/compare/v0.161.0...v0.162.0) - 2026-11-22

### Added

- *(cloud,constitution)* prove multi-org cloud parity ([#1895](https://github.com/DecapodLabs/decapod/pull/1895)) and org constitution overlays ([#877](https://github.com/DecapodLabs/decapod/pull/877))
- *(cloud)* add first-class decapod cloud admin CLI and RPC (#1896, #1836, #1835, #1877)

### Other

- reconcile origin/master (PR #1914) into #1895 and #877
- *(governance)* record canonical spec reviews (#1895, #877)
- *(governance)* finalize spec reviews and plan state

## [0.161.0](https://github.com/DecapodLabs/decapod/compare/v0.160.0...v0.161.0) - 2026-11-22

### Added

- *(governance)* narrow effective operation grants ([#1905](https://github.com/DecapodLabs/decapod/pull/1905)) and clean agent guidance ([#1893](https://github.com/DecapodLabs/decapod/pull/1893))
- *(contracts)* detect drift in composed service capabilities ([#1906](https://github.com/DecapodLabs/decapod/pull/1906))
- *(validation)* verify accepted GitHub Actions preflights
- *(readiness)* integrate portable policy approvals ([#1833](https://github.com/DecapodLabs/decapod/pull/1833)) and target transitions ([#1832](https://github.com/DecapodLabs/decapod/pull/1832))

### Fixed

- *(ops)* integrate #1881, #1837, #1884, and #1838 operational fixes

### Other

- Merge remote-tracking branch 'origin/master' into agent/swarm-1905/feat_01m80ckdn0ym2ja0-effective-grants-1905
- Merge remote-tracking branch 'origin/master' into agent/swarm-1905/feat_01m80ckdn0ym2ja0-effective-grants-1905
- *(merge)* sync #1906 onto origin/master (8c2f55246)
- *(governance)* approve governed plan for #1905 and #1893
- Merge origin/master (a934da95a, #1911) into #1890
- *(agent)* sync generated config-schema.md after merging #1908
- *(governance)* record SECURITY.md review and post-merge checks for #1890
- Merge origin/master (295f0af39, #1908) into #1890
- *(agent)* sync config-schema.md after merging origin/master ([#1906](https://github.com/DecapodLabs/decapod/pull/1906))
- *(merge)* merge origin/master (295f0af39) and reconcile #1906 governance
- *(governance)* record publication spec reviews for #1906

## [0.160.0](https://github.com/DecapodLabs/decapod/compare/v0.159.0...v0.160.0) - 2026-11-21

### Added

- *(cloud)* implement Wave 2 (#1886, #1835, #1836)

### Fixed

- *(cloud)* broaden KEYSTORE_SERVICE cfg to Linux and Windows ([#1835](https://github.com/DecapodLabs/decapod/pull/1835))

### Other

- *(specs)* refresh release projections for evaluating v0.159.0 binary
- *(proof)* reconcile reviewed_sources_digest for v0.159.0 ([#1902](https://github.com/DecapodLabs/decapod/pull/1902))
- *(specs)* update Living Specs and governance artifacts for Wave 2 (#1836, #1835, #1886)
- *(merge)* sync origin/master (#1901, #1902) into Wave 2 (#1836, #1835, #1886)

## [0.159.0](https://github.com/DecapodLabs/decapod/compare/v0.158.3...v0.159.0) - 2026-11-21

### Added

- *(cloud)* integrate #1877 and implement P0 pay-and-use onboarding ([#1896](https://github.com/DecapodLabs/decapod/pull/1896))

### Other

- *(proof)* reconcile reviewed_sources_digest for v0.158.3 ([#1900](https://github.com/DecapodLabs/decapod/pull/1900))
- *(merge)* reconcile accepted origin/master v0.158.3 ([#1900](https://github.com/DecapodLabs/decapod/pull/1900))
- *(merge)* reconcile accepted origin/master ([#1898](https://github.com/DecapodLabs/decapod/pull/1898))

## [0.158.3](https://github.com/DecapodLabs/decapod/compare/v0.158.2...v0.158.3) - 2026-11-21

### Fixed

- canonicalize admission test paths and clarify stale bases
- *(workspace)* derive omitted pull request metadata ([#1834](https://github.com/DecapodLabs/decapod/pull/1834))

### Other

- *(merge)* sync accepted master after #1898
- *(specs)* refresh managed Dockerfile pin for v0.158.2
- *(proof)* reconcile v0.158.2 release inventory
- *(merge)* reconcile accepted v0.158.2 release
- *(merge)* sync accepted v0.158.2 release
- *(merge)* reconcile accepted v0.158.1 release
- *(merge)* adopt current accepted proof inventory
- *(merge)* sync accepted v0.158.0 release
- *(merge)* reconcile accepted v0.158.0 release
- *(merge)* sync accepted master after #1887
- *(merge)* sync admission follow-ups with current master
- *(governance)* reconcile the v0.157.0 proof inventory
- *(governance)* refresh v0.157.0 projections
- *(merge)* sync accepted v0.157.0 release
- *(merge)* sync admission follow-ups with accepted v0.157.0
- *(merge)* sync accepted master after #1864
- *(merge)* sync accepted v0.156.2 release
- *(merge)* sync accepted master after #1874
- *(readiness)* exercise the committed strict-profile downgrade
- *(merge)* sync accepted v0.156.1 release
- *(merge)* sync accepted master after #1873
- *(govern)* refresh generated v0.156.0 container pin
- *(proof)* reconcile v0.156.0 release inventory
- *(merge)* sync accepted v0.156.0 release
- *(merge)* sync accepted master for PR metadata

## [0.158.2](https://github.com/DecapodLabs/decapod/compare/v0.158.1...v0.158.2) - 2026-11-21

### Fixed

- *(verify)* isolate lease advisory stderr and disambiguate task-history diagnostics ([#1892](https://github.com/DecapodLabs/decapod/pull/1892))

### Other

- *(workunit)* support unset DECAPOD_AGENT_ID in lease renewal unit test ([#1892](https://github.com/DecapodLabs/decapod/pull/1892))
- *(specs)* refresh managed Dockerfile pin for v0.158.1 ([#1892](https://github.com/DecapodLabs/decapod/pull/1892))

## [0.158.1](https://github.com/DecapodLabs/decapod/compare/v0.158.0...v0.158.1) - 2026-11-21

### Fixed

- *(tests)* exercise the committed downgrade fixture

### Other

- Merge accepted v0.158.0 into encoding conformance
- Merge accepted broker and onboarding fixes into encoding conformance
- Merge accepted v0.157.0 into encoding conformance
- Merge accepted context and outcome contracts into encoding conformance
- Merge accepted v0.156.2 into encoding conformance
- Merge accepted downgrade fixture into encoding conformance
- Merge accepted v0.156.1 into encoding conformance
- Merge accepted approval verification into encoding conformance
- Merge accepted contract recovery into encoding conformance
- *(merge)* sync encoding conformance with accepted v0.155.1
- *(merge)* sync accepted master 9b6a33b0e (v0.155.0, #1866)
- *(merge)* sync encoding conformance with accepted v0.155.0
- *(interop)* integrate v0.154.0 and supported identity probe
- *(interop)* integrate accepted instruction readiness
- *(interop)* reconcile accepted observer coverage contract
- *(interop)* pin independent raw JSON interpretation vectors

## [0.158.0](https://github.com/DecapodLabs/decapod/compare/v0.157.0...v0.158.0) - 2026-11-21

### Fixed

- *(core)* restore terminal setup and report archive refusals

### Other

- *(governance)* reconcile accepted v0.157.0 release

## [0.157.0](https://github.com/DecapodLabs/decapod/compare/v0.156.2...v0.157.0) - 2026-11-21

### Added

- *(context)* bound applicable context and outcome evidence

### Fixed

- *(ci)* run governed context fixtures in Bazel
- *(ci)* exercise the committed strict-profile downgrade
- *(validate)* remove repeated contract and schema probes
- *(rpc)* preserve mentor reflection before authoring
- *(docs)* link Constitution chronology to repository evidence

### Other

- *(governance)* align context work with v0.156.2
- *(governance)* align context work with v0.156.1
- *(governance)* reconcile accepted selected-work approval
- *(governance)* align context work with v0.156.0
- *(governance)* reconcile accepted instruction lineage
- *(governance)* reconcile v0.155.1 for CI
- *(governance)* reconcile v0.155.0 before CI push
- *(governance)* align CI repair with v0.154.0
- *(governance)* integrate accepted instruction readiness
- *(governance)* reconcile accepted master for CI

### Added

- Bounded, source-labeled Constitution and scoped knowledge context with auditable corrections.
- Explicit Constitution contribution admission, an advisory AGENTS.md research node and reproducible public chronology.
- Cooperative native host boundaries and opt-in compact outcome comparisons that preserve incomplete evidence.

### Fixed

- Repetition-biased advisory selection, arbitrary no-match context, expired knowledge projection and non-atomic supersession.
- Complete context-envelope budgeting and stale knowledge/plan checks on continuation bundles.

## [0.156.2](https://github.com/DecapodLabs/decapod/compare/v0.156.1...v0.156.2) - 2026-11-21

### Fixed

- *(ci)* reuse the committed strict-profile fixture candidate

### Other

- *(merge)* sync strict fixture with accepted v0.156.1
- *(merge)* sync accepted v0.156.0 release

## [0.156.1](https://github.com/DecapodLabs/decapod/compare/v0.156.0...v0.156.1) - 2026-11-20

### Fixed

- *(governance)* bind approval to selected-work revisions

### Other

- *(governance)* refresh v0.156.0 projections

## [0.156.0](https://github.com/DecapodLabs/decapod/compare/v0.155.1...v0.156.0) - 2026-11-20

### Added

- *(governance)* reauthor finite issue contracts with current custody

### Fixed

- *(release)* verify separate manifest template and content hashes
- *(ci)* repair legacy scope fixture on v0.155.0
- *(governance)* refresh the stack for v0.154.0
- *(governance)* integrate the release verifier and instruction contracts
- *(governance)* preserve instruction lineage across journal merges
- *(governance)* reconcile instruction contracts with accepted v0.153.2
- *(governance)* reconcile instruction contracts with accepted v0.153.1
- *(contracts)* integrate accepted interoperability and release 0.148.12
- *(governance)* retain required spec decisions through plan reset
- *(interop)* integrate accepted discovery with cold state readers

### Other

- *(merge)* sync accepted v0.155.1 release
- *(merge)* sync accepted release-verifier merge
- *(governance)* initialize optional platform proof policies
- *(governance)* retain explicit historical proof disposition

## [0.155.1](https://github.com/DecapodLabs/decapod/compare/v0.155.0...v0.155.1) - 2026-11-20

### Fixed

- *(release)* integrate accepted v0.154.0 projections
- *(release)* integrate accepted instruction readiness
- *(release)* reconcile accepted observer proof boundaries
- *(release)* commit native v0.153.2 workspace image pin
- *(release)* align standalone verifier and library test boundaries
- *(release)* integrate accepted v0.153.2 proof context
- *(release)* preserve canonical source entrypoint versions

### Other

- *(merge)* sync accepted master fff1f478d (v0.155.0, #1862)
- *(release)* retain canonical package identity in source fixture

## [0.155.0](https://github.com/DecapodLabs/decapod/compare/v0.154.0...v0.155.0) - 2026-11-20

### Added

- *(policy)* governed migration path for accepted repo.pr-readiness.v1 proof policies ([#1738](https://github.com/DecapodLabs/decapod/pull/1738))
- *(proof)* scope repository-local proof to deployment target ([#1740](https://github.com/DecapodLabs/decapod/pull/1740))
- *(workspace)* diagnose effective authority and readiness

### Fixed

- *(policy)* preserve zone requires trust 'core' wording for policy.control and sync 89906b666 ([#1738](https://github.com/DecapodLabs/decapod/pull/1738))
- *(workspace)* reconcile diagnostic documentation and release metadata

### Other

- *(merge)* sync accepted master 495808c0f (v0.154.0, #1071)
- *(merge)* sync accepted master 4559fb757 (v0.154.0, #1740)
- *(govern)* sync accepted master 0f44f7801 (v0.154.0, #1738)
- *(govern)* sync accepted master 868f756e7 (v0.153.2, #1738)
- *(govern)* sync accepted master 34b98ab1f (v0.153.2, #1738)
- *(govern)* sync accepted master d41056ce3 (v0.153.1, #1738)
- *(merge)* reconcile origin/master 45369197e (PR #1825 / #1807, #1810) and refresh specs for #1738
- *(merge)* reconcile origin/master 845ff9799 (PR #1818 / #1469) and refresh specs for #1738
- *(merge)* sync origin/master 845ff9799 (v0.149.3, PR #1818 #1469) ([#1740](https://github.com/DecapodLabs/decapod/pull/1740))
- *(merge)* reconcile origin/master cfe2565da (PR #1816 / #1776) and refresh specs for #1738
- *(merge)* sync origin/master cfe2565da (v0.149.3, PR #1816 #1776) ([#1740](https://github.com/DecapodLabs/decapod/pull/1740))
- *(merge)* sync origin/master 102d6eb22 (v0.149.3, PR #1813 + #1814) ([#1740](https://github.com/DecapodLabs/decapod/pull/1740))
- *(govern)* refresh v0.149.2 Dockerfile.decapod pin ([#1740](https://github.com/DecapodLabs/decapod/pull/1740))
- *(merge)* sync origin/master e0f6aec81 (v0.149.2) ([#1740](https://github.com/DecapodLabs/decapod/pull/1740))
- Merge remote-tracking branch 'origin/master' into agent/wog-issue-1740/cicd_01m7r1ranb6b7wfe-issue-1740
- *(govern)* refresh spec reviews and checkpoint on v0.149.1 ([#1740](https://github.com/DecapodLabs/decapod/pull/1740))

## [0.154.0](https://github.com/DecapodLabs/decapod/compare/v0.153.2...v0.154.0) - 2026-11-20

### Fixed

- *(observer)* align the managed runtime header
- *(observer)* refresh projections with the matching release
- *(observer)* require retained run boundaries for completion
- *(governance)* share recorded instruction readiness across gates

### Other

- *(governance)* reconcile accepted observer boundaries
- *(governance)* integrate current release target
- *(governance)* reconcile instruction gates with accepted master
- *(governance)* integrate accepted Decapod v0.148.12
- *(governance)* assert instruction and reapproval precedence
- *(governance)* reconcile accepted release source inventory

## [0.153.2](https://github.com/DecapodLabs/decapod/compare/v0.153.1...v0.153.2) - 2026-11-20

### Fixed

- *(ci)* reconcile release-proof with released v0.137.4
- *(ci)* repair ci for preserved release preparation research

### Other

- *(govern)* sync accepted master 45751f54e (v0.153.0, #1613)

## [0.153.1](https://github.com/DecapodLabs/decapod/compare/v0.153.0...v0.153.1) - 2026-11-20

### Other

- *(govern)* sync accepted master 271cfbd1d (v0.152.0, #1612)
- record complete cache boundary spec reviews
- persist verified Bazel dependency archives separately from build outputs

## [0.153.0](https://github.com/DecapodLabs/decapod/compare/v0.152.0...v0.153.0) - 2026-11-20

### Added

- *(observer)* reauthor evidence correlation with explicit history custody

### Fixed

- *(broker)* establish writer incarnation provenance for orphan recovery ([#1783](https://github.com/DecapodLabs/decapod/pull/1783))
- *(custody)* reject unknown actor on claim and workspace ensure ([#1737](https://github.com/DecapodLabs/decapod/pull/1737))
- *(storage)* align v2 storage compatibility floor with _ce_v1 codec

### Other

- *(govern)* sync accepted master 6f2ec99dc (v0.152.0, #1455)
- *(govern)* sync accepted master c6439c7df (v0.152.0, #1757)
- *(govern)* sync accepted master bc6475824 (v0.152.0, #1737)
- *(govern)* sync accepted master 9fff41ffc (v0.152.0, #1783)
- *(govern)* refresh managed Dockerfile pin to v0.152.0 ([#1739](https://github.com/DecapodLabs/decapod/pull/1739))
- *(govern)* sync accepted master 5cc32689e (v0.152.0, #1739)
- *(govern)* sync accepted master 363d6e3ec (v0.151.0, #1739)
- Merge commit '755bbac6e0af03c5dde4bd555cd749c426ae6472' into agent/wog-issue-1737/code_01m7qxkv3kc826jx-issue-1737
- Merge commit '84f9673824ba0b60ee0e87449f2cbb23387f5717' into agent/wog-issue-1737/code_01m7qxkv3kc826jx-issue-1737
- Merge remote-tracking branch 'origin/master' into agent/wog-issue-1737/code_01m7qxkv3kc826jx-issue-1737
- Merge remote-tracking branch 'origin/master' into agent/wog-issue-1737/code_01m7qxkv3kc826jx-issue-1737
- *(governance)* integrate origin/master 89906b666 (v0.149.3) ([#1739](https://github.com/DecapodLabs/decapod/pull/1739))
- *(governance)* integrate origin/master 845ff9799 (v0.149.3) ([#1739](https://github.com/DecapodLabs/decapod/pull/1739))
- *(merge)* reconcile origin/master 845ff9799 (v0.149.3, PR #1818) and refresh specs for #1783
- Merge remote-tracking branch 'origin/master' into agent/wog-issue-1737/code_01m7qxkv3kc826jx-issue-1737
- Merge commit 'cfe2565daab82c3c7829cf9b83d5121e37dd5e8e' into agent/wog-issue-1737/code_01m7qxkv3kc826jx-issue-1737
- *(merge)* reconcile origin/master cfe2565da (v0.149.3, PR #1816) and refresh specs for #1783
- *(governance)* integrate origin/master cfe2565da (v0.149.3) ([#1739](https://github.com/DecapodLabs/decapod/pull/1739))
- *(govern)* refresh v0.149.3 Dockerfile.decapod pin ([#1739](https://github.com/DecapodLabs/decapod/pull/1739))
- *(governance)* integrate origin/master v0.149.3 ([#1739](https://github.com/DecapodLabs/decapod/pull/1739))
- Merge commit '102d6eb22046032e7214ee821ab166f06271585c' into agent/wog-issue-1737/code_01m7qxkv3kc826jx-issue-1737
- *(merge)* reconcile origin/master 102d6eb22 (v0.149.3) and refresh specs for #1783
- Merge remote-tracking branch 'origin/master' into agent/wog-issue-1783/bugs_01m7r13b7j70bp8x-issue-1783
- *(merge)* reconcile origin/master 205d4e8d (v0.149.1) and refresh specs for #1739
- Merge commit '205d4e8dad2e7690100eb401e12ea6d6f8e23665' into agent/wog-issue-1737/code_01m7qxkv3kc826jx-issue-1737
- Merge remote-tracking branch 'origin/master' into agent/wog-issue-1783/bugs_01m7r13b7j70bp8x-issue-1783
- Merge remote-tracking branch 'origin/master' into agent/wog-issue-1737/code_01m7qxkv3kc826jx-issue-1737
- Merge remote-tracking branch 'origin/master' into agent/wog-issue-1737/code_01m7qxkv3kc826jx-issue-1737
- *(merge)* sync origin/master a5a1edad (v0.149.0) and reconcile proof ([#1783](https://github.com/DecapodLabs/decapod/pull/1783))
- *(govern)* checkpoint updated v0.149.0 spec reviews for #1739
- *(merge)* reconcile origin/master v0.149.0 and refresh governance/specs for #1739
- *(merge)* sync origin/master 2f12638a (v0.148.14) and reconcile proof
- *(specs)* refresh manifest config_input_hash after config.toml update
- *(proof)* update reviewed_sources_digest to v0.148.13
- *(proof)* reconcile reviewed_sources_digest for v0.148.13
- *(governance)* align release11 pin and release history
- Merge accepted conformance fixes and release0.148.11
- *(governance)* refresh native release-bound projections
- *(validation)* reconcile accepted release source inventory
- Merge accepted release metadata into observer delivery
- Merge accepted policy boundaries into observer delivery
- *(observer)* record current recovery disposition
- *(governance)* integrate current master for PR1700 with Decapod v0.147.0
- *(specs)* distinguish v0.147.0 audit baseline from historical proof
- *(audit)* bind current implementation map to accepted v0.147.0
- *(governance)* integrate current master for PR1700 with Decapod v0.147.0
- *(governance)* finalize PR1700 on Decapod v0.146.0 (bdd32e5228a5)
- *(specs)* preserve scoped proof after bounded recovery acceptance
- *(audit)* include accepted bounded recovery and exact integration identity
- *(governance)* finalize PR1700 on Decapod v0.146.0 (e13c656aefa6)
- *(governance)* finalize PR1700 on Decapod v0.146.0
- *(specs)* reconcile validation with accepted v0.146.0 scope
- *(specs)* reconcile interfaces with accepted v0.146.0 scope
- *(specs)* reconcile architecture with accepted v0.146.0 scope
- *(specs)* reconcile intent with accepted v0.146.0 scope
- *(audit)* account for accepted v0.146.0 escalation and exact proof scope
- rebase PR1700 VALIDATION.md on v0.146.0
- rebase PR1700 INTERFACES.md on v0.146.0
- rebase PR1700 ARCHITECTURE.md on v0.146.0
- rebase PR1700 continuous-governance-implementation-map.md on v0.146.0
- rebase PR1700 INTENT.md on v0.146.0

## [0.152.0](https://github.com/DecapodLabs/decapod/compare/v0.151.0...v0.152.0) - 2026-11-20

### Fixed

- integrate accepted release12 reporting contract
- *(reporting)* expose caller provenance for pure projections
- *(reporting)* keep supplied reports outside canonical proof authority

### Other

- *(govern)* sync accepted master v0.151.0 ([#1793](https://github.com/DecapodLabs/decapod/pull/1793))

## [0.151.0](https://github.com/DecapodLabs/decapod/compare/v0.150.8...v0.151.0) - 2026-11-20

### Added

- *(readiness)* support reviewed per-platform executables for repo.pr-readiness.v1

### Fixed

- *(test)* initialize RepositoryExecution platforms field in upstream integration tests ([#1736](https://github.com/DecapodLabs/decapod/pull/1736))

### Other

- *(govern)* sync accepted master v0.150.8 ([#1736](https://github.com/DecapodLabs/decapod/pull/1736))
- *(merge)* sync origin/master v0.148.14 and align release projections
- *(specs)* align config digest, Dockerfile, and manifest with v0.148.13

## [0.150.8](https://github.com/DecapodLabs/decapod/compare/v0.150.7...v0.150.8) - 2026-11-19

### Fixed

- *(test)* use literal include_str path in validate_tests for gatekeeper scanning ([#1782](https://github.com/DecapodLabs/decapod/pull/1782))
- *(risk)* align risk-map warning paths with supported CLI commands

### Other

- *(govern)* sync accepted master v0.150.7 ([#1782](https://github.com/DecapodLabs/decapod/pull/1782))
- *(proof)* refresh v0.148.13 projections and complete spec reviews
- *(merge)* sync origin/master c5bafce6 (v0.148.13) and reconcile proof
- *(merge)* sync origin/master caeeaba8 ([#1792](https://github.com/DecapodLabs/decapod/pull/1792))
- *(proof)* reconcile reviewed source inventory for v0.148.12
- *(merge)* sync origin/master v0.148.12

## [0.150.7](https://github.com/DecapodLabs/decapod/compare/v0.150.6...v0.150.7) - 2026-11-19

### Added

- *(projection)* enforce measured-baseline performance budgets, degraded mode, and retention-stable receipts ([#1734](https://github.com/DecapodLabs/decapod/pull/1734))

### Other

- *(projection)* sync accepted master d0ca8eb36 (v0.150.6) ([#1734](https://github.com/DecapodLabs/decapod/pull/1734))
- *(projection)* integrate accepted master 1332f4ecd (v0.150.0) ([#1734](https://github.com/DecapodLabs/decapod/pull/1734))
- *(governance)* record content-bound spec reviews for #1734
- *(projection)* integrate accepted master 45369197e (v0.149.3) ([#1734](https://github.com/DecapodLabs/decapod/pull/1734))

## [0.150.6](https://github.com/DecapodLabs/decapod/compare/v0.150.5...v0.150.6) - 2026-11-19

### Added

- *(integration)* add reversible repository integration removal ([#1704](https://github.com/DecapodLabs/decapod/pull/1704))

### Other

- *(govern)* sync accepted master v0.150.5 ([#1704](https://github.com/DecapodLabs/decapod/pull/1704))
- *(govern)* sync accepted master v0.150.4 ([#1704](https://github.com/DecapodLabs/decapod/pull/1704))
- *(govern)* sync accepted master v0.150.3 ([#1704](https://github.com/DecapodLabs/decapod/pull/1704))
- *(integration)* integrate accepted master v0.150.0 ([#1704](https://github.com/DecapodLabs/decapod/pull/1704))
- *(integration)* integrate accepted master v0.149.3 ([#1704](https://github.com/DecapodLabs/decapod/pull/1704))

## [0.150.5](https://github.com/DecapodLabs/decapod/compare/v0.150.4...v0.150.5) - 2026-11-19

### Other

- *(govern)* align living specs and governance continuation ([#1849](https://github.com/DecapodLabs/decapod/pull/1849))
- remove duplicate Welcome header and give every page breathing room

## [0.150.4](https://github.com/DecapodLabs/decapod/compare/v0.150.3...v0.150.4) - 2026-11-19

### Other

- *(govern)* sync accepted master v0.150.3 and align living specs ([#1847](https://github.com/DecapodLabs/decapod/pull/1847))
- clarify agent-invoked Decapod application in docs/book/src/mental-model.md
- clarify agent-invoked Decapod application in docs/book/src/introduction.md
- clarify Decapod's agent-invoked application model in docs/book/src/index.md

## [0.150.3](https://github.com/DecapodLabs/decapod/compare/v0.150.2...v0.150.3) - 2026-11-19

### Added

- *(lifecycle)* instruct agents to clean todo-scoped /tmp paths on PR creation ([#1798](https://github.com/DecapodLabs/decapod/pull/1798))

### Other

- *(govern)* sync accepted master v0.150.2 ([#1798](https://github.com/DecapodLabs/decapod/pull/1798))
- *(lifecycle)* integrate accepted master v0.150.0 ([#1798](https://github.com/DecapodLabs/decapod/pull/1798))
- *(lifecycle)* pre-sync accepted master e63599e3c ([#1798](https://github.com/DecapodLabs/decapod/pull/1798))
- *(govern)* bind trajectory task id for publication material ([#1798](https://github.com/DecapodLabs/decapod/pull/1798))
- *(lifecycle)* integrate accepted master v0.149.3 ([#1798](https://github.com/DecapodLabs/decapod/pull/1798))

## [0.150.2](https://github.com/DecapodLabs/decapod/compare/v0.150.1...v0.150.2) - 2026-11-19

### Fixed

- *(govern)* support integrity-preserving merged journal reconciliation ([#1780](https://github.com/DecapodLabs/decapod/pull/1780))

### Other

- *(govern)* sync accepted master v0.150.1 ([#1780](https://github.com/DecapodLabs/decapod/pull/1780))
- *(govern)* pass explicit git identity in reconcile-merge unit tests ([#1780](https://github.com/DecapodLabs/decapod/pull/1780))
- *(govern)* sync accepted master v0.150.0 ([#1780](https://github.com/DecapodLabs/decapod/pull/1780))
- *(govern)* sync accepted master e63599e3c ([#1780](https://github.com/DecapodLabs/decapod/pull/1780))
- *(govern)* sync accepted master c845ae1d0 ([#1780](https://github.com/DecapodLabs/decapod/pull/1780))
- *(govern)* sync accepted master 1b3ca1b89 ([#1780](https://github.com/DecapodLabs/decapod/pull/1780))
- *(govern)* integrate accepted master v0.149.3 ([#1780](https://github.com/DecapodLabs/decapod/pull/1780))

## [0.150.1](https://github.com/DecapodLabs/decapod/compare/v0.150.0...v0.150.1) - 2026-11-19

### Other

- *(docs)* integrate accepted master v0.150.0 ([#1789](https://github.com/DecapodLabs/decapod/pull/1789))
- *(docs)* refresh v0.149.1 projections ([#1789](https://github.com/DecapodLabs/decapod/pull/1789))
- *(docs)* integrate accepted master v0.149.1 ([#1052](https://github.com/DecapodLabs/decapod/pull/1052)) ([#1789](https://github.com/DecapodLabs/decapod/pull/1789))
- *(docs)* refresh v0.149.0 projections ([#1789](https://github.com/DecapodLabs/decapod/pull/1789))
- *(book)* center BYOA and metacognitive kernel architecture ([#1789](https://github.com/DecapodLabs/decapod/pull/1789))

## [0.150.0](https://github.com/DecapodLabs/decapod/compare/v0.149.3...v0.150.0) - 2026-11-19

### Added

- *(cloud)* adopt dactyl-db 0.18.0, cloud custody ([#1809](https://github.com/DecapodLabs/decapod/pull/1809)), and Local/Cloud branding (#1808, #1769)
- *(workspace)* prove concurrent isolated authoring and combined candidate admission ([#1469](https://github.com/DecapodLabs/decapod/pull/1469))
- *(concurrency)* harden and prove shared-state transition semantics ([#1247](https://github.com/DecapodLabs/decapod/pull/1247))

### Fixed

- *(cloud)* align OWNER_REPAIR_V1_SQL wire marker and scrub private references
- *(cloud)* gate KEYSTORE_SERVICE constant to macOS target
- *(workunit)* isolate non-verified split-store writes while blocking VERIFIED promotion ([#1660](https://github.com/DecapodLabs/decapod/pull/1660))
- *(container)* support delegated cgroup parent and cgroup permission diagnostics ([#1820](https://github.com/DecapodLabs/decapod/pull/1820))
- *(concurrency)* keep Dactyl atomic_mutation event SQL static for sql_context gate ([#1247](https://github.com/DecapodLabs/decapod/pull/1247))
- *(validate)* make pre-capture lease TTL guard read-only by default ([#1810](https://github.com/DecapodLabs/decapod/pull/1810))
- *(workunit)* converge split-store audit and prove #1660 VERIFIED transitions
- *(validation)* private-repo verification, broker decoupling, and ergonomics (#1807, #1810)
- *(scope)* preserve explicit path scopes across orientation and trajectory ([#1760](https://github.com/DecapodLabs/decapod/pull/1760))
- *(security)* harden cross-surface accepted-policy resolution ([#1776](https://github.com/DecapodLabs/decapod/pull/1776))

### Other

- *(merge)* integrate origin/master c845ae1d0 (v0.149.3, #1831) into #1820 branch
- *(merge)* integrate origin/master 1b3ca1b89 (v0.149.3, #1760) into #1820 branch
- *(validate)* integrate accepted master 1b3ca1b89 (v0.149.3)
- *(specs)* record Buildkite 13224 transient ETXTBSY flake for fresh retry
- *(merge)* integrate origin/master 755bbac6e (v0.149.3, #1828) into #1820 branch
- *(scope)* integrate accepted master 755bbac6 ([#1828](https://github.com/DecapodLabs/decapod/pull/1828)) and refresh v0.149.3 projections ([#1760](https://github.com/DecapodLabs/decapod/pull/1760))
- *(scope)* integrate accepted master 84f96738 ([#1660](https://github.com/DecapodLabs/decapod/pull/1660)) and refresh v0.149.3 projections ([#1760](https://github.com/DecapodLabs/decapod/pull/1760))
- *(validate)* integrate accepted master 84f967382 (v0.149.3)
- *(merge)* integrate origin/master 84f967382 (v0.149.3) into #1820 branch
- *(specs)* refresh spec reviews after macOS cfg clippy fix
- *(scope)* integrate accepted master 45369197 ([#1825](https://github.com/DecapodLabs/decapod/pull/1825)) and refresh v0.149.3 projections ([#1760](https://github.com/DecapodLabs/decapod/pull/1760))
- *(specs)* record unchanged-with-reason reviews against 45369197e ([#1660](https://github.com/DecapodLabs/decapod/pull/1660))
- reconcile PR #1823 ([#1660](https://github.com/DecapodLabs/decapod/pull/1660)) with origin/master 45369197e ([#1825](https://github.com/DecapodLabs/decapod/pull/1825))
- *(specs)* refresh spec reviews for split-store isolation fix ([#1660](https://github.com/DecapodLabs/decapod/pull/1660))
- *(validate)* integrate accepted master 89906b666 (v0.149.3)
- *(scope)* integrate accepted master 89906b66 (v0.149.3) and refresh projections ([#1760](https://github.com/DecapodLabs/decapod/pull/1760))
- *(workunit)* integrate accepted master 89906b666 ([#1660](https://github.com/DecapodLabs/decapod/pull/1660))
- *(cloud)* align supabase batch event SQL assertion with #1247 post-condition guard
- *(validate)* integrate accepted master 845ff9799 (v0.149.3)
- *(concurrency)* integrate accepted master 845ff9799 ([#1247](https://github.com/DecapodLabs/decapod/pull/1247))
- *(concurrency)* integrate accepted master cfe2565da ([#1247](https://github.com/DecapodLabs/decapod/pull/1247))
- *(workspace)* integrate accepted master cfe2565d ([#1776](https://github.com/DecapodLabs/decapod/pull/1776)) and refresh v0.149.3 projections ([#1469](https://github.com/DecapodLabs/decapod/pull/1469))
- *(validate)* integrate accepted master cfe2565da (v0.149.3)
- *(release)* pin managed Dockerfile.decapod to v0.149.3
- *(release)* commit 0.149.3 Dockerfile and spec header refresh
- *(validate)* reconcile v0.149.3 reviewed_sources_digest
- *(security)* integrate accepted master v0.149.3 ([#1776](https://github.com/DecapodLabs/decapod/pull/1776))
- *(validate)* set exact v0.149.3 reviewed_sources_digest
- *(validate)* reconcile v0.149.3 Dockerfile pin and reviewed source digest
- *(release)* refresh managed projections for 0.149.3
- *(security)* integrate accepted master v0.149.2 ([#1776](https://github.com/DecapodLabs/decapod/pull/1776))
- *(scope)* record v0.149.1 SECURITY.md spec review ([#1760](https://github.com/DecapodLabs/decapod/pull/1760))
- Merge remote-tracking branch 'origin/master' into agent/swarm-scope-1760/bugs_01m7r50vhcx7h3pw-explicit-scope
- *(scope)* reconcile worktree trajectory scope projections ([#1760](https://github.com/DecapodLabs/decapod/pull/1760))
- *(security)* integrate accepted master 0b6ce0a8 ([#1776](https://github.com/DecapodLabs/decapod/pull/1776))
- *(policy)* record SECURITY.md spec review ([#1776](https://github.com/DecapodLabs/decapod/pull/1776))
- *(policy)* integrate accepted release 0.148.13

## [0.149.3](https://github.com/DecapodLabs/decapod/compare/v0.149.2...v0.149.3) - 2026-11-19

### Fixed

- *(readiness)* enforce gate-skip override rejection on publish and qa verify ([#1659](https://github.com/DecapodLabs/decapod/pull/1659))

### Other

- *(validate)* integrate accepted master v0.149.2 ([#1659](https://github.com/DecapodLabs/decapod/pull/1659))
- *(validate)* integrate accepted master v0.149.1 ([#1659](https://github.com/DecapodLabs/decapod/pull/1659))
- *(validate)* integrate accepted master 0b6ce0a8 ([#1659](https://github.com/DecapodLabs/decapod/pull/1659))
- *(specs)* refresh manifest config_input_hash for 0.148.13
- *(validate)* integrate accepted release 0.148.13

## [0.149.2](https://github.com/DecapodLabs/decapod/compare/v0.149.1...v0.149.2) - 2026-11-18

### Other

- *(governance)* integrate accepted master v0.149.1 ([#1052](https://github.com/DecapodLabs/decapod/pull/1052)) ([#1795](https://github.com/DecapodLabs/decapod/pull/1795))
- *(governance)* integrate accepted master 0b6ce0a8 ([#1795](https://github.com/DecapodLabs/decapod/pull/1795))
- *(governance)* prove fault detection across five admission boundaries ([#1795](https://github.com/DecapodLabs/decapod/pull/1795))

## [0.149.1](https://github.com/DecapodLabs/decapod/compare/v0.149.0...v0.149.1) - 2026-11-18

### Other

- *(qa)* refresh v0.149.0 Dockerfile and specs manifest ([#1052](https://github.com/DecapodLabs/decapod/pull/1052))
- *(qa)* integrate accepted master v0.149.0 ([#1052](https://github.com/DecapodLabs/decapod/pull/1052))
- *(qa)* record INTERFACES.md unchanged-with-reason review ([#1052](https://github.com/DecapodLabs/decapod/pull/1052))
- *(qa)* integrate accepted master 0b6ce0a8 ([#1052](https://github.com/DecapodLabs/decapod/pull/1052))
- *(test)* format exact_candidate_governance_1052 with cargo fmt ([#1052](https://github.com/DecapodLabs/decapod/pull/1052))
- *(qa)* integrate accepted release 0.148.13
- *(governance)* add #1052 actual-binary exact-candidate regression suite

## [0.149.0](https://github.com/DecapodLabs/decapod/compare/v0.148.14...v0.149.0) - 2026-11-18

### Added

- *(migration)* expose read-only migration notice inspection and resolved root

### Other

- Merge remote-tracking branch 'origin/master' into agent/wog-issue-1744/bugs_01m7qbm33farx8qs-issue-1744
- Merge remote-tracking branch 'origin/master' into agent/wog-issue-1744/bugs_01m7qbm33farx8qs-issue-1744
- *(proof)* refresh v0.148.13 projections and checkpoint
- Merge remote-tracking branch 'origin/master' into agent/wog-issue-1744/bugs_01m7qbm33farx8qs-issue-1744
- Merge remote-tracking branch 'origin/master' into agent/wog-issue-1744/bugs_01m7qbm33farx8qs-issue-1744

## [0.148.14](https://github.com/DecapodLabs/decapod/compare/v0.148.13...v0.148.14) - 2026-11-18

### Fixed

- *(verify)* surface safe scoped validation blocker diagnostics ([#1781](https://github.com/DecapodLabs/decapod/pull/1781))

### Other

- *(proof)* refresh v0.148.13 projections and checkpoint
- *(merge)* sync origin/master c5bafce6 (v0.148.13) and reconcile proof
- *(merge)* sync origin/master caeeaba8 ([#1792](https://github.com/DecapodLabs/decapod/pull/1792))

## [0.148.13](https://github.com/DecapodLabs/decapod/compare/v0.148.12...v0.148.13) - 2026-11-18

### Fixed

- *(workunit)* integrate accepted strict RPC source for fresh proof
- *(workunit)* recognize negative validation journal snapshots
- *(workunit)* preserve recovery disposition and canonical-domain guidance
- *(workunit)* reauthor currentness correction with governed history

### Other

- *(workunit)* integrate accepted release 0.148.12
- *(workunit)* bind failing capture to its required check

## [0.148.12](https://github.com/DecapodLabs/decapod/compare/v0.148.11...v0.148.12) - 2026-11-18

### Fixed

- *(interop)* reject duplicate JSON at the RPC boundary

### Other

- *(interop)* preserve strict schema in negotiation controls
- *(interop)* declare the Python consumer in Bazel compile inputs
- *(interop)* refresh projections with official controller 0.148.11

## [0.148.11](https://github.com/DecapodLabs/decapod/compare/v0.148.10...v0.148.11) - 2026-11-18

### Fixed

- *(interop)* align session descriptors with entry guards
- *(rpc)* reject malformed parameters before negotiation
- *(interop)* qualify startup RPC refusal constructor
- *(interop)* require advertised RPC registration before dispatch
- *(interop)* distinguish source coverage from executed conformance

### Other

- *(broker)* measure competing mutation before preparation cleanup
- *(interop)* replay malformed negotiation after initialization
- *(interop)* refresh release projections with controller0.148.10
- *(proof)* reconcile accepted release0.148.10
- *(interop)* reconcile accepted policy-custody fixes
- *(proof)* reconcile reviewed release inputs for conformance

## [0.148.10](https://github.com/DecapodLabs/decapod/compare/v0.148.9...v0.148.10) - 2026-11-18

### Fixed

- *(governance)* preserve verified first-adoption recovery
- *(proof)* reconcile reviewed release version inputs
- *(governance)* reject invalid config and unaccepted privilege grants

### Other

- *(cloud)* preserve schema recovery and storage boundary coverage

## [0.148.9](https://github.com/DecapodLabs/decapod/compare/v0.148.8...v0.148.9) - 2026-11-17

### Other

- *(constitution)* clarify global engineering canon and local authority
- *(constitution)* clarify global engineering canon and local authority
- *(constitution)* clarify global engineering canon and local authority
- *(constitution)* clarify global engineering canon and local authority

## [0.148.8](https://github.com/DecapodLabs/decapod/compare/v0.148.7...v0.148.8) - 2026-11-17

### Fixed

- *(entrypoints)* honor scoped source version policy in currency

### Other

- *(proof)* reconcile reviewed release inputs for final evidence
- *(admission)* record accepted integration and renewed proof boundary

## [0.148.7](https://github.com/DecapodLabs/decapod/compare/v0.148.6...v0.148.7) - 2026-11-17

### Fixed

- *(time)* reject out-of-range UTC conversions without panic
- *(proof)* reconcile reviewed timestamp dependency inputs
- *(deps)* replace unmaintained chrono with maintained time
- *(tests)* share proof fixtures and correct live runtime declaration
- *(proof)* retain mandatory library executor contract
- *(proof)* reconcile development controller and source checks
- *(admission)* gate source version policy and real forge proof
- *(publication)* retain live proof through PR admission

### Other

- *(admission)* record strict live enforcement after dependency repair
- *(admission)* require source rejection instead of incidental failure
- *(admission)* publish reproducible real GitHub enforcement evidence
- *(admission)* read advanced target independently of PR metadata
- *(admission)* revalidate governed recovery after source mutation
- incorporate accepted release 0.148.6
- incorporate current accepted publication target

## [0.148.6](https://github.com/DecapodLabs/decapod/compare/v0.148.5...v0.148.6) - 2026-11-17

### Other

- describe agent-invoked tasks, Constitution and proof on landing
- position kernel as agent-invoked instead of a command center

## [0.148.5](https://github.com/DecapodLabs/decapod/compare/v0.148.4...v0.148.5) - 2026-11-17

### Other

- *(docs)* fit metacognition hero at mobile and desktop widths
- align hero and kicker with AI metacognition positioning

## [0.148.4](https://github.com/DecapodLabs/decapod/compare/v0.148.3...v0.148.4) - 2026-11-17

### Other

- *(specs)* commit exact Decapod-generated mdBook shell projections
- *(spec)* bind Rust-native plush shell, responsive identity and acceptance
- rebuild mdBook shell with plush Decapod Labs navigation and layout

## [0.148.3](https://github.com/DecapodLabs/decapod/compare/v0.148.2...v0.148.3) - 2026-11-17

### Other

- *(specs)* commit Decapod-generated projections from CI validation
- *(spec)* define documentation wordmark identity and acceptance
- use logo-a beside mascot in light sidebar
- replace landing page text wordmark with logo-c
- brand shared sidebar with logo-c and mascot

## [0.148.2](https://github.com/DecapodLabs/decapod/compare/v0.148.1...v0.148.2) - 2026-11-16

### Other

- use Decapod mascot as mdBook favicon

## [0.148.1](https://github.com/DecapodLabs/decapod/compare/v0.148.0...v0.148.1) - 2026-11-16

### Added

- *(docs)* adopt Decapod Labs theme and hero video; move media source to website
- *(showcase)* export circle-safe GitHub organization avatar from mascot SVG
- *(showcase)* hold Harness AI end card and export mascot PNG
- *(showcase)* emphasize init-once agent continuity and four governed capabilities
- *(showcase)* answer the agent problem with a metacognitive kernel and original kawaii mascot
- *(showcase)* introduce agent governance kernel before brand reveal
- *(showcase)* foreground metacognition, persistent state, and agent autonomy
- *(showcase)* show how agents invoke Decapod behind human ideas
- *(showcase)* 6.6s minimal brand film with original score and automated render
- *(showcase)* add reproducible 6.58-second animated agent-governance reel renderer

### Fixed

- *(showcase)* render animated GIF with ffmpeg to publish updated assets
- *(showcase)* provision FFmpeg and DejaVu on GitHub runner

### Other

- *(readme)* center the official Decapod kawaii crab mascot
- *(showcase)* publish verified 6.900-second film and avatar PNG
- *(showcase)* publish verified 6.900-second brand film and mascot PNG
- *(showcase)* check in verified 6.600-second brand film with soundtrack
- *(showcase)* check in verified 6.600-second brand film with soundtrack
- *(showcase)* check in verified 6.600-second brand film with soundtrack
- *(showcase)* check in verified 6.600-second brand film with soundtrack
- *(showcase)* check in verified 6.600-second brand film with soundtrack
- *(showcase)* check in verified 6.600-second brand film with soundtrack
- *(readme)* embed the checked-in six-second Decapod feature reel
- *(showcase)* check in verified 6.583-second animated media
- *(showcase)* render 6.58-second reel and commit generated assets to dedicated branch
- *(showcase)* specify product truth, assets, duration gate and reproducible render

## [0.148.0](https://github.com/DecapodLabs/decapod/compare/v0.147.0...v0.148.0) - 2026-11-15

### Added

- rebase PR1702 lib.rs on v0.146.0
- rebase PR1702 workspace.rs on v0.146.0
- rebase PR1702 repository_host.rs on v0.146.0
- rebase PR1702 validation_runtime.rs on v0.146.0
- rebase PR1702 validation_history.rs on v0.146.0
- rebase PR1702 repository_profile.rs on v0.146.0
- rebase PR1702 docs_cli.rs on v0.146.0

### Other

- *(governance)* integrate current master for PR1702 with Decapod v0.147.0
- *(governance)* finalize PR1702 on Decapod v0.146.0 (46a26e3a275b)
- *(governance)* finalize PR1702 on Decapod v0.146.0
- rebase PR1702 VALIDATION.md on v0.146.0
- rebase PR1702 SECURITY.md on v0.146.0
- rebase PR1702 INTERFACES.md on v0.146.0
- rebase PR1702 ARCHITECTURE.md on v0.146.0
- rebase PR1702 repository-readiness.md on v0.146.0
- rebase PR1702 config-schema.md on v0.146.0
- rebase PR1702 command-contracts.md on v0.146.0
- rebase PR1702 lib_init_prompt_tests.rs on v0.146.0
- rebase PR1702 repository_profile_tests.rs on v0.146.0
- rebase PR1702 fresh_docs_readiness.rs on v0.146.0
- rebase PR1702 entrypoint_correctness.rs on v0.146.0
- rebase PR1702 consumer_readiness_fixture.rs on v0.146.0
- rebase PR1702 INTENT.md on v0.146.0

## [0.147.0](https://github.com/DecapodLabs/decapod/compare/v0.146.0...v0.147.0) - 2026-11-15

### Added

- rebase PR1697 policy.rs on v0.146.0
- rebase PR1697 lib.rs on v0.146.0
- rebase PR1697 todo.rs on v0.146.0
- rebase PR1697 migration.rs on v0.146.0
- rebase PR1697 legacy_todo_recovery.rs on v0.146.0
- rebase PR1697 docs_cli.rs on v0.146.0
- rebase PR1697 cli.rs on v0.146.0

### Other

- *(governance)* finalize PR1697 on Decapod v0.146.0
- rebase PR1697 VALIDATION.md on v0.146.0
- rebase PR1697 SECURITY.md on v0.146.0
- rebase PR1697 INTERFACES.md on v0.146.0
- rebase PR1697 ARCHITECTURE.md on v0.146.0
- rebase PR1697 legacy-todo-recovery.md on v0.146.0
- rebase PR1697 error-recovery.md on v0.146.0
- rebase PR1697 config-schema.md on v0.146.0
- rebase PR1697 command-contracts.md on v0.146.0
- rebase PR1697 cli_tests.rs on v0.146.0
- rebase PR1697 sqlite_maintenance.rs on v0.146.0
- rebase PR1697 INTENT.md on v0.146.0

## [0.146.0](https://github.com/DecapodLabs/decapod/compare/v0.145.6...v0.146.0) - 2026-11-15

### Added

- *(convergence)* identify inference escalation as agent-directed
- *(convergence)* reuse bounded reflection for escalation decisions
- *(convergence)* define typed escalation admissibility observations

### Fixed

- permit investigated uncertainty reclassification without resetting budget
- match full canonical human question identity
- admit investigated source facts through the existing citation guard
- bind authority scope into reflection freshness context
- identify admissible human dependency as convergence progress
- permit monotonic authority refinement during investigation
- keep unresolved authority explicit in reason codes
- never infer authority from an absent policy gate
- *(convergence)* route architecture investigation and terminate finished exchanges
- *(convergence)* classify architecture words as inference pressure
- *(convergence)* use canonical dependencies instead of title-based human gates
- *(convergence)* keep unrelated approvals from resolving information gaps
- *(convergence)* separate typed escalation from legacy keyword hints

### Other

- integrate master and Decapod v0.145.6 for PR1699
- bind complete convergence behavior for validation
- refresh .manifest.json after classification continuity repair
- refresh VALIDATION.md after classification continuity repair
- refresh SEMANTICS.md after classification continuity repair
- refresh SECURITY.md after classification continuity repair
- refresh README.md after classification continuity repair
- refresh OPERATIONS.md after classification continuity repair
- refresh INTERFACES.md after classification continuity repair
- refresh INTENT.md after classification continuity repair
- refresh ARCHITECTURE.md after classification continuity repair
- distinguish uncertainty declarations from governing authority
- permit investigated classification correction
- require real progress after uncertainty reclassification
- bind audited convergence protocol for complete validation
- refresh .manifest.json after canonical question hardening
- refresh VALIDATION.md after canonical question hardening
- refresh SEMANTICS.md after canonical question hardening
- refresh SECURITY.md after canonical question hardening
- refresh README.md after canonical question hardening
- refresh OPERATIONS.md after canonical question hardening
- refresh INTERFACES.md after canonical question hardening
- refresh INTENT.md after canonical question hardening
- refresh ARCHITECTURE.md after canonical question hardening
- reject human question display-prefix collisions
- bind complete convergence protocol for full proof
- refresh .manifest.json after investigation continuity repair
- refresh VALIDATION.md after investigation continuity repair
- refresh SEMANTICS.md after investigation continuity repair
- refresh SECURITY.md after investigation continuity repair
- refresh README.md after investigation continuity repair
- refresh OPERATIONS.md after investigation continuity repair
- refresh INTERFACES.md after investigation continuity repair
- refresh INTENT.md after investigation continuity repair
- refresh ARCHITECTURE.md after investigation continuity repair
- explain investigation beyond the initial source citation
- cover discovered evidence and governing citation continuity
- bind scope freshness candidate for complete proof
- refresh .manifest.json after authority freshness repair
- refresh VALIDATION.md after authority freshness repair
- refresh SEMANTICS.md after authority freshness repair
- refresh SECURITY.md after authority freshness repair
- refresh README.md after authority freshness repair
- refresh OPERATIONS.md after authority freshness repair
- refresh INTERFACES.md after authority freshness repair
- refresh INTENT.md after authority freshness repair
- refresh ARCHITECTURE.md after authority freshness repair
- reject broader authority replay after target refinement
- record successful fixtures and enforce fresh candidate proof
- bind final authority continuity candidate
- refresh .manifest.json after authority refinement
- refresh VALIDATION.md after authority refinement
- refresh SEMANTICS.md after authority refinement
- refresh SECURITY.md after authority refinement
- refresh README.md after authority refinement
- refresh OPERATIONS.md after authority refinement
- refresh INTERFACES.md after authority refinement
- refresh INTENT.md after authority refinement
- refresh ARCHITECTURE.md after authority refinement
- preserve established authority scope during refinement
- specify authority refinement continuity
- align reflection architecture with authority discovery
- explain authority discovery continuations
- define bounded authority refinement and human dependency progress
- cover authority discovery and immutable established scope
- bind recovery fixture repair for complete validation
- refresh .manifest.json after recovery fixture repair
- refresh VALIDATION.md after recovery fixture repair
- refresh SEMANTICS.md after recovery fixture repair
- refresh SECURITY.md after recovery fixture repair
- refresh README.md after recovery fixture repair
- refresh OPERATIONS.md after recovery fixture repair
- refresh INTERFACES.md after recovery fixture repair
- refresh INTENT.md after recovery fixture repair
- refresh ARCHITECTURE.md after recovery fixture repair
- reconcile recovery fixture build inputs ([#1696](https://github.com/DecapodLabs/decapod/pull/1696))
- specify shared recovery fixture prerequisites ([#1696](https://github.com/DecapodLabs/decapod/pull/1696))
- declare shared recovery fixture inputs ([#1696](https://github.com/DecapodLabs/decapod/pull/1696))
- select supported storage for CLI recovery success fixtures ([#1696](https://github.com/DecapodLabs/decapod/pull/1696))
- reuse shared recovery probe in filesystem regressions ([#1696](https://github.com/DecapodLabs/decapod/pull/1696))
- share the existing recovery filesystem probe ([#1696](https://github.com/DecapodLabs/decapod/pull/1696))
- bind integrated convergence candidate for validation
- refresh .manifest.json after v0.145.5 integration
- refresh VALIDATION.md after v0.145.5 integration
- refresh SEMANTICS.md after v0.145.5 integration
- refresh SECURITY.md after v0.145.5 integration
- refresh README.md after v0.145.5 integration
- refresh OPERATIONS.md after v0.145.5 integration
- refresh INTERFACES.md after v0.145.5 integration
- refresh INTENT.md after v0.145.5 integration
- refresh ARCHITECTURE.md after v0.145.5 integration
- reconcile accepted v0.145.5 proof inventory
- integrate accepted v0.145.5 and canonical release projections
- preserve first execution and fixture repair evidence
- bind .manifest.json to fixture repairs
- bind VALIDATION.md to fixture repairs
- bind SEMANTICS.md to fixture repairs
- bind SECURITY.md to fixture repairs
- bind README.md to fixture repairs
- bind OPERATIONS.md to fixture repairs
- bind INTERFACES.md to fixture repairs
- bind INTENT.md to fixture repairs
- bind ARCHITECTURE.md to fixture repairs
- assert the public readiness override rejection
- serialize complete approval-policy fixture configuration
- record authority repair and validation retry
- bind .manifest.json to the authority repair
- bind VALIDATION.md to the authority repair
- bind SEMANTICS.md to the authority repair
- bind SECURITY.md to the authority repair
- bind README.md to the authority repair
- bind OPERATIONS.md to the authority repair
- bind INTERFACES.md to the authority repair
- bind INTENT.md to the authority repair
- bind ARCHITECTURE.md to the authority repair
- assert unresolved authorization diagnosis
- reject inferred authorization for unconfigured operations
- record convergence candidate and spec reviews
- refresh .manifest.json source attestation
- refresh VALIDATION.md source attestation
- refresh SEMANTICS.md source attestation
- refresh SECURITY.md source attestation
- refresh README.md source attestation
- refresh OPERATIONS.md source attestation
- refresh INTERFACES.md source attestation
- refresh INTENT.md source attestation
- refresh ARCHITECTURE.md source attestation
- reconcile accepted v0.145.4 proof inventory
- specify escalation validation boundaries
- specify escalation security boundaries
- clarify supported reflection operations
- observe configured policy in escalation authority fixture
- simplify escalation input guards
- integrate accepted v0.145.4 source and canonical projections
- *(convergence)* document generated integration and keyword-gate repair
- *(convergence)* state supported source-observation boundaries
- *(convergence)* align inference guidance with observed authority
- *(convergence)* measure deterministic fixture decisions and isolation
- *(convergence)* verify generated agent integration and true human dependencies
- *(convergence)* specify escalation compatibility and continuation fields
- *(convergence)* describe the existing-journal escalation architecture
- *(convergence)* state autonomous convergence intent and authority
- *(convergence)* distinguish inference escalation from human decisions
- *(convergence)* record escalation architecture and measured-proof boundaries
- *(convergence)* define bounded escalation continuity and proof limits
- *(convergence)* document typed escalation requests and source predicates
- *(convergence)* require investigation before human escalation
- *(convergence)* cover architectural choices without routine human interruption
- *(convergence)* simulate the orientation-to-mentor escalation loop
- *(convergence)* exercise adversarial convergence and authority fixtures

## [0.145.6](https://github.com/DecapodLabs/decapod/compare/v0.145.5...v0.145.6) - 2026-11-15

### Fixed

- *(proof)* reconcile the reviewed Nix workflow contract without relaxing checks
- *(bazel)* retain the Nix workflow input for release gate regressions
- *(nix)* recognize squash and linear release commits in both gates

### Other

- *(governance)* reconcile the reviewed Nix adapter projections
- *(proof)* retain the independently accepted controller boundary for Nix edits
- *(governance)* refresh reviewed Nix release gate projections
- *(proof)* reconcile the Nix gates and retained Bazel test input
- *(nix)* specify validation release gate boundaries
- *(nix)* specify security release gate boundaries
- *(nix)* specify interfaces release gate boundaries
- *(nix)* specify architecture release gate boundaries
- *(nix)* model a real squash merge and advertised protected tips
- *(nix)* execute both release gates against real shallow Git histories
- *(specs)* scope squash release packaging eligibility

## [0.145.5](https://github.com/DecapodLabs/decapod/compare/v0.145.4...v0.145.5) - 2026-11-14

### Fixed

- *(governance)* regenerate actual 0.144.5 entrypoint templates
- *(governance)* regenerate actual 0.144.4 entrypoint templates

### Other

- integrate v0.145.4 into public proof collection documentation
- integrate current accepted master for issue1573
- *(validation)* delimit steady-state runtime measurement
- *(runtime)* measure repeated validation with established custody
- integrate current accepted master for issue1573
- integrate current accepted master for issue1573
- *(governance)* refresh official Decapod 0.144.4 release surfaces
- integrate accepted policy hardening for issue1573
- *(specs)* preserve independent collector proof and recovery boundaries
- *(specs)* preserve independent collector proof and recovery boundaries
- *(specs)* preserve independent collector proof and recovery boundaries
- *(specs)* preserve independent collector proof and recovery boundaries
- *(proof)* record bounded public collection and observed complete execution
- *(specs)* bind independent collector closure intent

## [0.145.4](https://github.com/DecapodLabs/decapod/compare/v0.145.3...v0.145.4) - 2026-11-14

### Fixed

- *(governance)* retain reviewed config.toml on v0.145.3
- *(governance)* record the unchanged security review honestly
- *(governance)* regenerate actual 0.144.5 entrypoint templates
- *(governance)* regenerate actual 0.144.4 entrypoint templates
- *(ci)* retain core and CLI coverage for test-only changes

### Other

- *(governance)* bind official v0.145.3 delivery reviews
- *(specs)* refresh VALIDATION.md with v0.145.3
- *(specs)* refresh SEMANTICS.md with v0.145.3
- *(specs)* refresh SECURITY.md with v0.145.3
- *(specs)* refresh README.md with v0.145.3
- *(specs)* refresh OPERATIONS.md with v0.145.3
- *(specs)* refresh .manifest.json with v0.145.3
- *(specs)* retain reviewed INTERFACES.md on v0.145.3
- *(specs)* retain reviewed ARCHITECTURE.md on v0.145.3
- *(specs)* retain reviewed coverage intent on v0.145.3
- integrate v0.145.3 with canonical release entrypoints
- integrate current accepted master for issue1672
- *(validation)* delimit steady-state runtime measurement
- *(runtime)* measure repeated validation with established custody
- integrate current accepted master for issue1672
- integrate current accepted master for issue1672
- *(ci)* format dependency-aware selection helpers
- *(governance)* record reviewed selector source inventory
- *(specs)* describe dependency-aware required CI lane selection
- *(specs)* bind CI test dependencies before shard rollout
- *(ci)* prove test-only changes keep required recipes selected
- integrate accepted policy hardening for issue1672
- *(specs)* preserve core and CLI coverage before CI partition rollout

## [0.145.3](https://github.com/DecapodLabs/decapod/compare/v0.145.2...v0.145.3) - 2026-11-14

### Fixed

- *(governance)* regenerate actual 0.144.5 entrypoint templates
- *(governance)* regenerate actual 0.144.4 entrypoint templates

### Other

- integrate v0.145.2 into SQLite maintenance regression coverage
- integrate current accepted master for issue1568
- *(validation)* delimit steady-state runtime measurement
- *(runtime)* measure repeated validation with established custody
- integrate current accepted master for issue1568
- integrate current accepted master for issue1568
- *(maintenance)* resolve the real binary before fixture directory changes
- *(governance)* refresh official Decapod 0.144.4 release surfaces
- integrate accepted policy hardening for issue1568
- integrate accepted policy hardening for issue1568
- *(specs)* require hosted maintenance acceptance outcomes
- *(proof)* bind required maintenance test source closure
- *(specs)* bind required maintenance proof scope
- *(specs)* bind required maintenance proof scope
- *(specs)* bind required maintenance proof scope
- *(tests)* include required maintenance module in CLI source closure
- *(cli)* execute real SQLite maintenance in the required contract suite
- *(maintenance)* require SQLite and isolate governed fixture context
- *(specs)* require executable local maintenance acceptance evidence

## [0.145.2](https://github.com/DecapodLabs/decapod/compare/v0.145.1...v0.145.2) - 2026-11-14

### Fixed

- *(container)* avoid runtime probes without a disabled override
- *(governance)* regenerate actual 0.144.5 entrypoint templates
- *(storage)* preserve bounded raw component reads under SDK accounting
- *(storage)* reserve bounded parameter space for compatible row metadata
- *(storage)* preserve bounded legacy and transfer values across the SDK upgrade
- *(storage)* box the expanded local SDK connection variant
- *(governance)* regenerate actual 0.144.4 entrypoint templates
- *(bazel)* finalize SDK lock under normal generation environment

### Other

- integrate v0.145.1 into the Dactyl SDK upgrade
- *(container)* scope optional prerequisite recovery on the SDK integration
- *(container)* require a disabled marker before runtime recovery probes
- integrate current accepted master for issue1667
- integrate current accepted master for issue1667
- *(specs)* record local BLOB accounting and retained component proof
- *(storage)* reconstruct a full-size retained raw journal component
- *(storage)* retain aggregate parameter refusal before mutation
- *(specs)* distinguish cell compatibility from parameter headroom
- *(storage)* round-trip the full compatible cell with a bound key
- integrate current accepted master for issue1667
- *(runtime)* measure repeated validation with established custody
- *(storage)* cover large-value SDK compatibility and unpersisted quota rejection
- *(events)* construct oversized stored payload past SDK parameter limits
- *(governance)* refresh official Decapod 0.144.4 release surfaces
- integrate accepted policy hardening for issue1667
- *(specs)* declare exact published SDK compatibility evidence
- *(proof)* bind published SDK dependency input closure
- *(specs)* preserve SDK resource and authority boundaries
- *(specs)* converge current SDK architecture and compatibility
- *(specs)* converge current SDK architecture and compatibility
- *(specs)* converge current SDK architecture and compatibility
- *(cloud)* track published SDK and bounded transport compatibility
- *(cloud)* track published SDK and bounded transport compatibility
- *(cloud)* track published SDK and bounded transport compatibility
- *(storage)* preserve oversized historical reader controls with SDK budgets
- *(storage)* preserve oversized historical reader controls with SDK budgets
- *(deps)* bind published SDK version and checksum
- *(bazel)* retain accepted lockfile indentation
- *(bazel)* regenerate registry SDK module inputs
- *(deps)* lock the published Dactyl 0.16.1 artifact
- *(deps)* adopt published Dactyl 0.16.1
- *(specs)* bind latest published Dactyl adoption intent

## [0.145.1](https://github.com/DecapodLabs/decapod/compare/v0.145.0...v0.145.1) - 2026-11-14

### Fixed

- *(broker)* preserve durable outcomes before retry deadline checks
- *(broker)* admit explicit bounded request budgets
- *(governance)* regenerate actual 0.144.5 entrypoint templates
- *(governance)* regenerate actual 0.144.4 entrypoint templates
- *(readiness)* query completion intent through todo boundary
- *(todo)* expose scoped validated completion admission query
- *(completion)* admit caller environment before broker handoff
- *(broker)* preserve caller diagnostic scope across command execution
- *(completion)* reject overrides before current and historical proof admission
- *(publication)* reject diagnostic overrides before workspace publication
- *(readiness)* enforce override boundary in CLI RPC and publication controller
- *(readiness)* reject diagnostic gate overrides in shared runtime

### Other

- integrate v0.145.0 and canonical workunit proof into PR1677
- *(broker)* specify durable outcome precedence for retry timing
- *(broker)* retain unknown and committed outcomes on malformed retries
- integrate current accepted master for issue1659
- *(spec)* bind broker budget controls to native regressions
- *(broker)* define bounded workload windows and unchanged proof gates
- *(broker)* bind twenty-worker stress to its declared budget
- *(broker)* reject oversized native deadlines before admission
- *(validation)* delimit steady-state runtime measurement
- *(runtime)* measure repeated validation with established custody
- integrate current accepted master for issue1659
- integrate current accepted master for issue1659
- *(validation)* keep contention diagnostics in bounded prerequisite scope
- *(entrypoints)* exercise tamper checks in prerequisite scope
- *(broker)* repair diagnostic forwarding probe and scoped control assertion
- *(broker)* distinguish scoped diagnostic flags from arbitrary controls
- *(governance)* refresh official Decapod 0.144.4 release surfaces
- integrate accepted policy hardening for issue1659
- *(governance)* retain actual override and workspace rejection boundaries
- *(cli)* separate diagnostic override and full profile admission controls
- *(specs)* declare real override and broker acceptance controls
- *(proof)* bind diagnostic override boundary source
- *(readiness)* explain diagnostic skip recovery and assurance scope
- *(specs)* deny override-based proof and broker scope confusion
- *(specs)* define override blocker and diagnostic compatibility
- *(specs)* centralize diagnostic override admission
- *(readiness)* format lib override boundary
- *(broker)* format diagnostic subprocess regression
- *(broker)* exercise diagnostic scope capture and clearing in children
- *(cli)* reject skipped full readiness publication and completion
- *(readiness)* isolate override attacks in real runtime children
- *(specs)* define diagnostic override readiness boundary

## [0.145.0](https://github.com/DecapodLabs/decapod/compare/v0.144.6...v0.145.0) - 2026-11-14

### Added

- *(validation)* retain read-only inputs from the actual selected execution
- *(proof)* bind observed workunit contracts to canonical validation history

### Fixed

- *(validate)* avoid runtime recovery when no override exists
- *(test)* require the verified fixture journal generation
- *(governance)* regenerate actual 0.144.5 entrypoint templates
- *(workunit)* reserve verified status changes for owned transitions
- *(proof)* bind promotion to the original observed workunit generation
- *(proof)* report unsupported canonical task obligations before receipt lookup
- *(workunit)* preserve unproven legacy imports and reject split atomic authority
- *(validation)* keep unsupported task obligations unproven in first full workunit proof
- *(workunit)* enforce canonical custody before atomic VERIFIED append
- *(proof)* fence observed task custody in the workunit commit transaction
- *(proof)* preserve canonical task obligations during workunit acceptance
- *(governance)* regenerate actual 0.144.4 entrypoint templates
- *(workunit)* classify absent custody before consulting canonical proof
- *(proof)* honor canonical workunit hash encoding in subject checks
- *(proof)* reject contradictory workunit provenance in canonical records
- *(workunit)* require durable current custody at proof consumption
- *(publication)* authenticate workunit proof before accepting VERIFIED status
- *(completion)* require observed current workunit proof in record construction and verification
- *(validate)* authenticate current VERIFIED workunit manifests
- *(validation)* judge first workunit proof from current observed checks
- *(proof)* recheck executable prerequisites during applicability reconstruction
- *(workunit)* keep claimed status distinct from verified proof
- *(workunit)* derive VERIFIED only from current canonical observed proof

### Other

- integrate current accepted master for issue1660
- *(spec)* scope prerequisite runtime recovery to existing overrides
- *(validate)* observe container recovery side effects in isolated processes
- *(validation)* delimit steady-state runtime measurement
- *(runtime)* measure repeated validation with established custody
- integrate current accepted master for issue1660
- *(workunit)* document migration to owned verified status transitions
- *(workunit)* reject prepared status edits with retained real proof
- *(proof)* explain generation-bound promotion and revalidation
- *(proof)* reject old observations after workunit generation changes
- integrate current accepted master for issue1660
- *(proof)* preserve historical receiver decisions during stale rechecks
- *(governance)* map acceptance paths and unresolved trust boundaries
- *(proof)* verify portable import against current receiver custody
- *(todo)* classify immutable task-plan inspection as a read operation
- *(proof)* declare completion outputs and preserve source versus task verdicts
- *(specs)* retain atomic-domain and task-obligation proof limits
- *(proof)* state the atomic acceptance domain and unresolved split-store migration
- *(proof)* match observed fixture compilation to supported native platforms
- *(proof)* match observed fixture compilation to supported native platforms
- *(proof)* retain independently declared task gates under real execution
- *(proof)* fence custody races, receipt replay and split-store acceptance
- *(todo)* expose owned task-plan checks at proof boundaries
- *(recovery)* retain unproven claimed history without granting resumability
- *(proof)* initialize the complete canonical admission configuration
- *(proof)* resolve optional CLI fixture availability explicitly
- *(specs)* bind validation to observed workunit proof
- *(specs)* bind security to observed workunit proof
- *(specs)* bind interfaces to observed workunit proof
- *(specs)* bind architecture to observed workunit proof
- *(proof)* define observed workunit authority, migration and assurance limits
- *(validation)* evaluate first observed proof without self-issued VERIFIED rows
- *(proof)* keep non-workunit archival fixtures explicitly unbound
- *(proof)* keep non-workunit archival fixtures explicitly unbound
- *(publication)* reject synthetic VERIFIED status and retain capsule boundary coverage
- *(workunit)* separate resumable file custody from proven completion
- *(completion)* export and replay genuine canonical local proof
- *(proof)* expose shared observed fixture within the test crate
- *(proof)* share genuine observed completion and verify declaration downgrades
- *(proof)* register genuine workunit producer regressions in the required library suite
- *(proof)* exercise actual local execution through canonical workunit acceptance
- *(proof)* separate actual CLI admission from library execution fixtures
- *(proof)* share the real runtime fixture with canonical producer tests
- *(workunit)* reject legacy CLI pass declarations without observed custody
- *(workunit)* retain legacy manifest decoding without canonical provenance
- *(workunit)* retain legacy manifest decoding without canonical provenance
- *(workunit)* retain legacy manifest decoding without canonical provenance
- *(workunit)* retain legacy manifest decoding without canonical provenance
- *(workunit)* retain legacy manifest decoding without canonical provenance
- *(workunit)* preserve file artifacts with an explicit canonical proof reference
- *(verify)* share canonical full-validation obligation admission
- *(proof)* share exact identity reconstruction with read-only tool references
- integrate accepted policy hardening for issue1660
- *(specs)* bind observed workunit proof convergence

## [0.144.6](https://github.com/DecapodLabs/decapod/compare/v0.144.5...v0.144.6) - 2026-11-14

### Fixed

- *(governance)* regenerate actual 0.144.5 entrypoint templates
- *(migration)* refuse mixed journal authority before exclusive maintenance
- *(migration)* guard uncertain TODO inputs before checkpoint preparation
- *(governance)* regenerate actual 0.144.4 entrypoint templates
- *(migration)* preserve inert TODO placeholders without opening or deleting them

### Other

- *(validation)* delimit steady-state runtime measurement
- *(runtime)* measure repeated validation with established custody
- integrate current accepted master for issue1657
- integrate current accepted master for issue1657
- *(migration)* traverse startup checkpoint and backup guards with real journals
- *(specs)* bind security to the legacy TODO input boundary
- *(specs)* bind interfaces to the legacy TODO input boundary
- *(specs)* bind architecture to the legacy TODO input boundary
- *(recovery)* define inert placeholders and retain nonempty cutover as unresolved
- *(intent)* distinguish placeholder recovery from unresolved nonempty reconciliation
- *(migration)* preserve real canonical journals across inert and uncertain legacy inputs
- integrate accepted policy hardening for issue1657
- *(intent)* govern explicit mixed TODO store recovery

## [0.144.5](https://github.com/DecapodLabs/decapod/compare/v0.144.4...v0.144.5) - 2026-11-14

### Fixed

- *(governance)* regenerate actual 0.144.4 entrypoint templates

### Other

- *(storage)* explain real inventory coverage and remaining acceptance
- *(storage)* record bounded native inventories for all three dogfood stores
- integrate accepted policy hardening for issue1630
- *(intent)* bind storage follow-through to current native inspection and evidence

## [0.144.4](https://github.com/DecapodLabs/decapod/compare/v0.144.3...v0.144.4) - 2026-11-13

### Fixed

- *(validation)* reject candidate repinning of accepted check sources
- *(validation)* enforce accepted local policy before execution
- *(validation)* retain accepted local check definitions

### Other

- *(specs)* preserve hosted false-green evidence and repair requirements
- *(readiness)* explain accepted verification-source updates
- *(specs)* record reproduced source-check false green
- *(specs)* specify source-definition policy transition
- *(specs)* preserve accepted validation source definitions
- *(cli)* register accepted check-script repinning at required boundary
- *(readiness)* expose shared source-repinning control for required CLI
- *(specs)* declare hosted accepted-policy adversarial controls
- *(validation)* expose check-source repinning and accepted evolution
- *(readiness)* keep fresh CLI adoption distinct from accepted policy
- *(proof)* bind accepted-policy repair source inventory
- *(tests)* format repinning regression setup
- *(validation)* cover accepted program and directory substitution
- *(governance)* distinguish review digests from policy authority
- *(specs)* bind local proof authority to accepted target
- *(specs)* specify accepted contract change recovery
- *(specs)* describe accepted local proof admission
- *(readiness)* explain accepted local policy evolution
- *(validation)* reject repinned accepted proof requirements
- *(specs)* define accepted local proof preservation

## [0.144.3](https://github.com/DecapodLabs/decapod/compare/v0.144.2...v0.144.3) - 2026-11-13

### Added

- *(runtime)* wire pre-startup governed database CLI/RPC dispatch and config preservation
- *(interop)* register governed data.database.* operations in RPC manifest
- *(rpc)* add typed request structs for governed data.database.* operations
- *(cli)* add governed data database capabilities, lock, maintain, and audit commands
- *(core)* register db_maintenance module
- *(governance)* implement canonical-policy-bound agent database maintenance engine
- *(storage)* add non-destructive lock diagnostics and idle owned-lease release

### Fixed

- *(governance)* preserve PR1662 for current-master integration
- *(tests)* resolve clippy lints in sqlite_maintenance integration tests
- *(maintenance)* resolve clippy type_complexity and manual_clamp lints

### Other

- resolve PR1662 conflicts and preserve original history
- integrate PR1662 with current Decapod master
- *(agent)* sync generated config-schema.md for #1568
- *(agent)* sync generated command-contracts.md for #1568
- *(governance)* initialize reconciled v0.143.1 trajectory run for #1568
- *(merge)* reconcile accepted master v0.143.1 into #1568
- *(governance)* record project-check prerequisite receipt for #1568
- *(governance)* refresh specs manifest and record spec reviews for #1568
- *(specs)* synchronize VALIDATION.md overlay digest after #1568 update
- *(specs)* synchronize SEMANTICS.md overlay digest after #1568 update
- *(specs)* synchronize SECURITY.md overlay digest after #1568 update
- *(specs)* synchronize specs README.md overlay digest after #1568 update
- *(specs)* synchronize OPERATIONS.md overlay digest after #1568 update
- *(specs)* synchronize INTERFACES.md overlay digest after #1568 update
- *(specs)* synchronize INTENT.md overlay digest after #1568 update
- *(specs)* synchronize ARCHITECTURE.md overlay digest after #1568 update
- *(specs)* document SQLite maintenance unit and integration regression coverage ([#1568](https://github.com/DecapodLabs/decapod/pull/1568))
- *(specs)* document local database maintenance security and custody boundaries ([#1568](https://github.com/DecapodLabs/decapod/pull/1568))
- *(specs)* document capability-scoped database maintenance CLI and RPC ([#1568](https://github.com/DecapodLabs/decapod/pull/1568))
- *(specs)* document project-opted agent database maintenance architecture ([#1568](https://github.com/DecapodLabs/decapod/pull/1568))
- *(specs)* refresh SEMANTICS.md projection for v0.143.0
- *(specs)* refresh specs README.md projection for v0.143.0
- *(specs)* refresh OPERATIONS.md projection for v0.143.0
- *(specs)* refresh INTENT.md projection for v0.143.0
- *(proof)* update reviewed_sources_digest for accepted v0.143.0 source inventory
- *(container)* refresh managed Dockerfile pin for Decapod v0.143.0
- *(entrypoints)* refresh GEMINI.md for Decapod v0.143.0
- *(entrypoints)* refresh CODEX.md for Decapod v0.143.0
- *(entrypoints)* refresh CLAUDE.md for Decapod v0.143.0
- *(entrypoints)* refresh AGENTS.md for Decapod v0.143.0
- *(maintenance)* add end-to-end RBAC, anti-self-elevation, and concurrent lock custody tests
- *(agent)* regenerate config-schema.md with governance.db_maintenance section
- *(agent)* regenerate command-contracts.md with governed database maintenance surface
- *(generator)* document governed database maintenance contracts and config schema
- *(storage)* cover lock contention diagnostics and owned-lease release safety

## [0.144.2](https://github.com/DecapodLabs/decapod/compare/v0.144.1...v0.144.2) - 2026-11-13

### Added

- *(verify)* enforce proof-plan and artifact write contracts ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(aptitude)* enforce UTF-8 byte, NUL, and tag bounds on aptitude writes ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(storage)* report format version and deduplicated component store metrics in inventory ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(todo)* enforce write contracts, format version guard, and v2 journal integration ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(migration)* register migration 1200 compact lossless storage upgrade ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(storage)* implement v2 compaction migration, format guard, reference GC, and explicit vacuum ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(transfer)* bundle and verify externalized storage components across task transfers ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(journal)* add v2 component deduplication and snapshot-consistent keyset verify ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(validate)* reconstruct compact knowledge event envelopes ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(trace)* reconstruct compact event envelopes in get_last_traces ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(workspace)* reconstruct compact event envelopes in ownership lookup ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(lcm)* reconstruct compact event envelopes when reading LCM ledger ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(events)* compact non-federation event envelopes with lossless reconstruction ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(storage)* add compact component store and migration manifest DDL ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(storage)* export storage_contracts module in core ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(storage)* add versioned field, collection, and authority contracts ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))

### Fixed

- *(ci)* bound complete todo plugin verification
- *(storage)* preserve PR1663 for current-master integration
- *(knowledge)* reconstruct compact promotion event envelopes
- *(map)* reconstruct compact event envelopes via events::query
- *(workspace)* factor LifecycleEventRow alias for clippy::type_complexity ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(todo)* factor LifecycleEventRow alias for clippy::type_complexity ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(journal)* factor ExternalizedProjection alias for clippy::type_complexity ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(storage)* allow clippy::too_many_arguments on validate_event_append ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))

### Other

- *(storage)* enforce blank-title admission in Gatling
- resolve PR1663 conflicts and preserve original history
- integrate PR1663 with current Decapod master
- *(governance)* bind v0.143.1 project-check receipt
- *(merge)* reconcile accepted master ([#1665](https://github.com/DecapodLabs/decapod/pull/1665)) into #1630
- *(specs)* cover map_ops and knowledge envelope reconstruction
- *(map)* assert compact map event envelope metadata round-trip
- *(broker)* read broker audit events via query_all_on_conn
- *(governance)* record v0.143.1 trajectory and project-check receipt ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(specs)* refresh .manifest.json and record v0.143.1 spec reviews ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(specs)* refresh README.md attestation for Decapod v0.143.1
- *(specs)* refresh SEMANTICS.md attestation for Decapod v0.143.1
- *(specs)* refresh OPERATIONS.md attestation for Decapod v0.143.1
- *(specs)* refresh VALIDATION.md attestation for Decapod v0.143.1
- *(specs)* refresh SECURITY.md attestation for Decapod v0.143.1
- *(specs)* refresh INTERFACES.md attestation for Decapod v0.143.1
- *(specs)* refresh ARCHITECTURE.md attestation for Decapod v0.143.1
- *(specs)* refresh INTENT.md attestation for Decapod v0.143.1
- *(release)* refresh Dockerfile.decapod for Decapod v0.143.1
- *(release)* refresh GEMINI.md for Decapod v0.143.1
- *(release)* refresh CODEX.md for Decapod v0.143.1
- *(release)* refresh CLAUDE.md for Decapod v0.143.1
- *(release)* refresh AGENTS.md for Decapod v0.143.1
- *(storage)* factor EventRowToExpand alias for clippy::type_complexity ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(storage)* align logical_contract_v1.json release with v0.143.1 ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(merge)* reconcile accepted master (#1655, v0.143.1) into #1630
- *(governance)* record project-check validation receipt ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(specs)* refresh .manifest.json and record #1630 spec reviews ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(specs)* refresh specs README.md attestation for v0.143.0
- *(specs)* update SEMANTICS.md for lossless historical reads and authority convergence ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(specs)* update OPERATIONS.md for migration 1200, reference GC, and explicit vacuum ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(specs)* update VALIDATION.md for #1630 compaction proofs and measured growth ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(specs)* update SECURITY.md for fail-closed UTF-8/NUL/JSON admission and tamper checks ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(specs)* update INTERFACES.md for write contracts, paged verify, and format v2 ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(specs)* update ARCHITECTURE.md for v2 component store and compact envelopes ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(specs)* update INTENT.md for bounded lossless compact storage ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(transfer)* verify externalized component bundle round-trip and tamper rejection ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(journal)* verify v2 component deduplication and >10K keyset paged verify ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(todo)* verify fail-closed task write bounds and v2 task journal integration ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(cli)* verify storage inventory v2 format and component store attribution ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(storage)* update storage inventory test fixtures for JSON path scopes ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(storage)* verify migration 1200 SHA-256 parity, downgrade guard, GC, and vacuum ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(storage)* verify >=30% lossless v2 compaction savings and benchmark harness ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(storage)* verify write-admission bounds, lossless oversized patch, and convergence ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(storage)* document format v2 metadata and component store attribution ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(storage)* update datastore-v2 measured growth and compaction results ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(storage)* record reproducible 1K-100K checkpoint compaction and contention benchmarks ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(storage)* publish logical_contract_v1 field, collection, and component contracts ([#1630](https://github.com/DecapodLabs/decapod/pull/1630))
- *(container)* refresh Dockerfile.decapod pin to v0.143.0
- *(entrypoints)* refresh GEMINI.md for Decapod v0.143.0
- *(entrypoints)* refresh CODEX.md for Decapod v0.143.0
- *(entrypoints)* refresh CLAUDE.md for Decapod v0.143.0
- *(entrypoints)* refresh AGENTS.md for Decapod v0.143.0

## [0.144.1](https://github.com/DecapodLabs/decapod/compare/v0.144.0...v0.144.1) - 2026-11-13

### Fixed

- *(ci)* bound complete CLI contract execution
- *(ci)* refresh Decapod 0.144.0 release surfaces
- integrate PR1666 with accepted Decapod v0.143.2
- *(snapshot_provider)* preserve shared GitHub quota state on custody budgets
- *(snapshot_provider)* preserve shared GitHub quota state on archive capture budgets
- *(snapshot_provider)* pace only anonymous GitHub polls and drop duplicate remote binding check
- *(snapshot_provider)* wire anonymous GitHub quota tracking into Budget and PublicGithubReads
- *(snapshot_provider)* add bounded anonymous GitHub quota pacing ([#1573](https://github.com/DecapodLabs/decapod/pull/1573))

### Other

- resolve PR1666 conflicts and preserve original history
- update PR1666 onto current master
- *(governance)* bind v0.143.1 validation epoch receipt for #1573
- *(specs)* refresh v0.143.1 specs manifest for #1573
- *(specs)* refresh SEMANTICS.md codebase attestation
- *(specs)* refresh specs README.md codebase attestation
- *(specs)* refresh INTERFACES.md codebase attestation
- *(specs)* refresh INTENT.md codebase attestation
- *(specs)* document anonymous GitHub quota pacing regressions in VALIDATION.md
- *(specs)* document bounded rate-limit hint parsing invariants in SECURITY.md
- *(specs)* document public GitHub quota pacing for Buildkite waits in OPERATIONS.md
- *(specs)* document advisory anonymous GitHub reader pacing in ARCHITECTURE.md
- *(container)* refresh managed Dockerfile pin to Decapod v0.143.1
- *(entrypoints)* refresh GEMINI.md for Decapod v0.143.1
- *(entrypoints)* refresh CODEX.md for Decapod v0.143.1
- *(entrypoints)* refresh CLAUDE.md for Decapod v0.143.1
- *(entrypoints)* refresh AGENTS.md for Decapod v0.143.1
- *(config)* update reviewed_sources_digest for v0.143.1 and github_quota.rs
- *(snapshot_provider)* initialize github_quota in Buildkite timeout budget fixture
- *(snapshot_provider)* initialize github_quota in custody budget fixtures
- *(snapshot_provider)* initialize github_quota in collection budget fixtures
- *(snapshot_provider)* cover cold discovery quota pacing and 10-GET bound Buildkite wait

## [0.144.0](https://github.com/DecapodLabs/decapod/compare/v0.143.2...v0.144.0) - 2026-11-13

### Fixed

- *(ci)* refresh PR1669 accepted-base event binding
- integrate PR1669 with accepted custody changes
- integrate PR1661 with accepted Decapod v0.143.2
- *(workunit)* resolve main runtime datastore in linked worktrees
- *(validate)* scope protected_paths rule to path and diff checks
- *(custody)* retain strict admission with partial non-git diagnostics
- *(workspace)* preserve non-git init validation outside managed workspaces
- *(specs)* bind PR1661 manifest to final validation config
- *(custody)* restore scoped diagnostics on accepted 0.143.1 master
- *(tests)* remove redundant PathBuf::from in plugins_todo_tests
- *(release)* gate lineage-sync on resource:release reservation availability
- *(todo)* enforce unique task binding index and retire bindings across lease transitions
- *(workspace)* enforce fail-closed status, prune release, and publish resource gate
- *(authoring)* enforce 1-to-1 checkout bindings, lifecycle retirement, and resource gates
- *(fleet-coord)* isolate resource:<name> reservations from path overlaps
- *(policy)* map workspace.authoring actions to dedicated risk zone

### Other

- resolve PR1669 conflicts with current master
- *(governance)* bind validation receipt for PR #1669 CI fixes
- *(specs)* refresh VALIDATION.md codebase attestation
- *(specs)* refresh SEMANTICS.md codebase attestation
- *(specs)* refresh SECURITY.md codebase attestation
- *(specs)* refresh README.md codebase attestation
- *(specs)* refresh OPERATIONS.md codebase attestation
- *(specs)* refresh INTERFACES.md codebase attestation
- *(specs)* refresh INTENT.md codebase attestation
- *(specs)* refresh specs manifest for workunit fix
- *(specs)* document linked-worktree workunit runtime resolution
- *(workunit)* verify linked worktree runtime resolution
- *(validate)* align protected_paths test with InitPlanInput
- *(governance)* bind todo custody on plan and validation receipt
- *(governance)* bind v0.143.2 validation receipt
- *(specs)* refresh v0.143.2 specs manifest
- *(specs)* refresh SEMANTICS.md codebase attestation
- *(specs)* refresh specs README.md codebase attestation
- *(specs)* refresh OPERATIONS.md codebase attestation
- *(specs)* refresh INTERFACES.md codebase attestation
- *(specs)* refresh INTENT.md codebase attestation
- *(specs)* refresh ARCHITECTURE.md codebase attestation
- *(specs)* document protected_paths regression in VALIDATION.md
- *(specs)* document protected_paths rule scope in SECURITY.md
- *(container)* refresh managed Dockerfile pin to v0.143.2
- *(entrypoints)* refresh GEMINI.md for Decapod v0.143.2
- *(entrypoints)* refresh CODEX.md for Decapod v0.143.2
- *(entrypoints)* refresh CLAUDE.md for Decapod v0.143.2
- *(entrypoints)* refresh AGENTS.md for Decapod v0.143.2
- *(specs)* refresh spec attestations and manifest for #1469
- *(merge)* retain concurrent PR1661 update
- *(merge)* preserve PR1661 history on accepted master
- *(merge)* reconcile accepted master v0.143.1 into #1469
- *(specs)* refresh .manifest.json and record spec reviews ([#1469](https://github.com/DecapodLabs/decapod/pull/1469))
- *(specs)* refresh SEMANTICS.md attestation for v0.143.0
- *(specs)* refresh specs README.md attestation for v0.143.0
- *(specs)* refresh OPERATIONS.md attestation for v0.143.0
- *(specs)* update VALIDATION.md for #1469 concurrency and combined-candidate proofs
- *(specs)* update SECURITY.md for fail-closed authoring and resource boundaries ([#1469](https://github.com/DecapodLabs/decapod/pull/1469))
- *(specs)* update INTERFACES.md for authoring bindings and resource:<name> gates ([#1469](https://github.com/DecapodLabs/decapod/pull/1469))
- *(specs)* update ARCHITECTURE.md for 1-to-1 bindings and resource gates ([#1469](https://github.com/DecapodLabs/decapod/pull/1469))
- *(specs)* update INTENT.md for concurrent worktree custody ([#1469](https://github.com/DecapodLabs/decapod/pull/1469))
- *(readiness)* verify combined-candidate validation across concurrent worktrees
- *(bootstrap)* verify cross-process checkout contention and interrupted ensure recovery
- *(todo)* verify authoring rollback, 1-to-1 uniqueness, retirement, and resource gates
- *(fleet-coord)* verify resource:<name> overlap predicates and path isolation
- *(architecture)* document 1-to-1 worktree custody and resource gates
- *(contracts)* regenerate command-contracts.md for issue #1469
- *(cli)* document 1-to-1 worktree bindings and resource:<name> reservation gates
- *(container)* refresh Dockerfile.decapod pin to v0.143.0
- *(entrypoints)* refresh GEMINI.md for Decapod v0.143.0
- *(entrypoints)* refresh CODEX.md for Decapod v0.143.0
- *(entrypoints)* refresh CLAUDE.md for Decapod v0.143.0
- *(entrypoints)* refresh AGENTS.md for Decapod v0.143.0

## [0.143.2](https://github.com/DecapodLabs/decapod/compare/v0.143.1...v0.143.2) - 2026-11-13

### Fixed

- *(validation)* normalize workspace task_type for pre-execution rules ([#1629](https://github.com/DecapodLabs/decapod/pull/1629))
- *(validation)* populate canonical task_type and git_ref in terminal rules ([#1629](https://github.com/DecapodLabs/decapod/pull/1629))

### Other

- *(governance)* bind v0.143.1 validation epoch receipt
- *(merge)* reconcile accepted master v0.143.1 into #1629
- *(merge)* reconcile accepted master ([#1655](https://github.com/DecapodLabs/decapod/pull/1655)) into #1629
- *(specs)* refresh .manifest.json and record publication spec reviews
- *(specs)* document negative proof-backed completion CLI and unit regressions
- *(specs)* refresh SEMANTICS.md attestation for v0.143.0
- *(specs)* document terminal rule context and proof-backed completion custody
- *(specs)* refresh specs README.md attestation for v0.143.0
- *(specs)* refresh OPERATIONS.md attestation for v0.143.0
- *(specs)* refresh INTERFACES.md attestation for v0.143.0
- *(specs)* refresh INTENT.md attestation for v0.143.0
- *(specs)* document canonical terminal rule task_type and git_ref lifecycle
- *(validation)* verify negative proof-backed completion gates on fresh docs task ([#1629](https://github.com/DecapodLabs/decapod/pull/1629))
- *(config)* update reviewed_sources_digest for v0.143.0 source inventory
- *(container)* refresh Dockerfile.decapod pin for v0.143.0
- *(entrypoints)* refresh GEMINI.md for v0.143.0
- *(entrypoints)* refresh CODEX.md for v0.143.0
- *(entrypoints)* refresh CLAUDE.md for v0.143.0
- *(entrypoints)* refresh AGENTS.md for v0.143.0

## [0.143.1](https://github.com/DecapodLabs/decapod/compare/v0.143.0...v0.143.1) - 2026-11-13

### Fixed

- *(build)* recover owned mode-000 scratch permissions on cleanup

### Other

- *(merge)* reconcile accepted master v0.143.0 into #1643
- *(merge)* reconcile accepted master v0.142.0 into #1643
- *(specs)* refresh specs manifest and record publication spec reviews
- *(specs)* document #1643 supervisor regressions and 0.141.0 inventory
- *(specs)* document build_lifecycle owned scratch cleanup in ARCHITECTURE.md
- *(specs)* document bounded owned mode-000 scratch permission recovery
- *(specs)* refresh SEMANTICS.md codebase attestation for 0.141.0
- *(specs)* refresh specs README.md codebase attestation for 0.141.0
- *(specs)* refresh OPERATIONS.md codebase attestation for 0.141.0
- *(specs)* refresh INTERFACES.md codebase attestation for 0.141.0
- *(specs)* refresh INTENT.md codebase attestation for 0.141.0
- *(managed)* refresh Dockerfile.decapod image pin to v0.141.0-debian
- *(entrypoints)* refresh GEMINI.md release pin to 0.141.0
- *(entrypoints)* refresh CODEX.md release pin to 0.141.0
- *(entrypoints)* refresh CLAUDE.md release pin to 0.141.0
- *(entrypoints)* refresh AGENTS.md release pin to 0.141.0
- *(config)* update reviewed_sources_digest for build_lifecycle inputs
- *(build)* add Podman mode-000 scratch cleanup and escape regressions

## [0.143.0](https://github.com/DecapodLabs/decapod/compare/v0.142.0...v0.143.0) - 2026-11-13

### Added

- *(cloud)* select service-owned projects before native access

### Fixed

- *(cloud)* preserve operation bindings across client versions
- *(cloud)* bind task writes and retries to the selected project

### Other

- reconcile v0.142.0 master and PR 1647 cloud sign-in with managed projects
- reconcile patched registry dependency release
- reconcile accepted storage inventory release
- reconcile project routing with accepted 0.140 release
- reconcile accepted proof lifecycle before project validation
- reconcile managed project routing with accepted onboarding
- *(cloud)* cover project association and native consumer phases

## [0.142.0](https://github.com/DecapodLabs/decapod/compare/v0.141.0...v0.142.0) - 2026-11-13

### Added

- *(cloud)* hand persistent connections to the agent

### Fixed

- integrate governed first-proof admission into agent handoff
- preserve agent lifecycle through Decapod after setup
- *(cloud)* sanitize task connection recovery guidance
- *(cloud)* preserve browser links in text handoffs

### Other

- refresh v0.141.0 release-bound entrypoints and Dockerfile pin
- reconcile v0.141.0 master and Dactyl 0.14.0 into PR 1647
- reconcile 0.140.1 storage and cloud proof boundaries
- reconcile accepted 0.140.0 proof surfaces
- *(cloud)* align generated files with the accepted release
- *(cloud)* reconcile the accepted release target
- *(cloud)* reconcile the accepted connector foundation

## [0.141.0](https://github.com/DecapodLabs/decapod/compare/v0.140.3...v0.141.0) - 2026-11-13

### Added

- compose bounded evidence-grounded reflection

### Fixed

- *(ci)* refresh living spec manifest and extend entrypoint correctness timeout
- reconcile reflection PR with current master
- accept optional blockers in reflection continuation test
- preserve reflection across governed phase progress
- reconcile reflection validation with accepted recovery
- bind orientation reflection to explicit task intent
- preserve legacy plan validation fixtures
- bind reflection to captured sources and path identity
- reconcile reviewed release source inventory

### Other

- reconcile reflection with storage inventory release
- preserve exact validation and release authorization blocker
- reconcile accepted target and reflection continuity
- preserve validation repair continuity

## [0.140.3](https://github.com/DecapodLabs/decapod/compare/v0.140.2...v0.140.3) - 2026-11-12

### Other

- run terminal onboarding in the required CLI suite

## [0.140.2](https://github.com/DecapodLabs/decapod/compare/v0.140.1...v0.140.2) - 2026-11-12

### Fixed

- *(deps)* reconcile SDK adoption with accepted inventory
- *(deps)* adopt Dactyl 0.14 and patched Quinn floor

## [0.140.1](https://github.com/DecapodLabs/decapod/compare/v0.140.0...v0.140.1) - 2026-11-12

### Added

- *(storage)* add bounded native storage inventory

## [0.140.0](https://github.com/DecapodLabs/decapod/compare/v0.139.1...v0.140.0) - 2026-11-12

### Fixed

- *(tests)* simplify fail-closed admission count check
- *(validation)* reconcile accepted target and bound fixture work
- *(validation)* preserve source when runtime policy cache is absent
- *(workspace)* retain legacy agent task references
- *(workspace)* extract managed task bindings from branch topic
- *(validation)* preserve terminal budget and explicit proof obligations
- *(validation)* consume current workunit journal epoch authority
- *(validation)* bind typed terminal evidence to verified source facts
- *(validation)* defer proof consumption until terminal readiness

### Other

- *(validation)* refresh native release projections
- *(validation)* reconcile accepted onboarding release
- *(validation)* place fresh docs proof in entrypoint suite
- *(validation)* review accepted release source inventory
- *(validation)* bind real CLI admission to complete runtime proof
- *(validation)* bound governed fixture lifecycle and diagnostics
- *(validation)* refresh docs only inside managed task worktree
- *(validation)* initialize canonical governed consumer fixtures
- *(validation)* execute governed docs proof in CLI contract target
- *(validation)* use supported capsule count argument
- *(governance)* reconcile accepted release proof inventory

## [0.139.1](https://github.com/DecapodLabs/decapod/compare/v0.139.0...v0.139.1) - 2026-11-12

### Added

- refine terminal onboarding and setup review

### Fixed

- reconcile terminal setup with managed cloud onboarding

### Other

- reconcile reviewed build inventory with accepted release
- verify portable terminal onboarding interactions
- preserve onboarding recovery evidence

## [0.139.0](https://github.com/DecapodLabs/decapod/compare/v0.138.3...v0.139.0) - 2026-11-12

### Fixed

- *(cloud)* reject unsupported proof before connector discovery
- *(cloud)* retain pending completion after unavailable responses
- *(cloud)* align offline RPC fixtures with Dactyl registry contract
- *(build)* refresh complete Bazel registry metadata
- *(cloud)* consume the published Dactyl connector API
- *(cloud)* reconcile current target with Dactyl backend-only flow
- *(cloud)* preserve observed dependency proof boundary
- route governed cloud sessions and readiness through Dactyl

### Other

- *(cloud)* share managed scenarios through one private fixture
- *(cloud)* require managed-session CLI scenarios in source proof
- *(cloud)* verify service-owned seat and quote readiness states
- *(governance)* align cloud candidate release projections

## [0.138.3](https://github.com/DecapodLabs/decapod/compare/v0.138.2...v0.138.3) - 2026-11-12

### Added

- *(init)* recover cloud repository purchase approval handoff

### Fixed

- *(billing)* repair measured lint and generated documentation gates

### Other

- *(governance)* preserve native billing preparation receipt

## [0.138.2](https://github.com/DecapodLabs/decapod/compare/v0.138.1...v0.138.2) - 2026-11-11

### Fixed

- *(ci)* rebase docs contracts onto released v0.138.1

## [0.138.1](https://github.com/DecapodLabs/decapod/compare/v0.138.0...v0.138.1) - 2026-11-11

### Fixed

- *(ci)* rebase laya research onto released v0.138.0

## [0.138.0](https://github.com/DecapodLabs/decapod/compare/v0.137.4...v0.138.0) - 2026-11-11

### Fixed

- *(verify)* complete merged tasks from recorded candidate proof

## [0.137.4](https://github.com/DecapodLabs/decapod/compare/v0.137.3...v0.137.4) - 2026-11-11

### Fixed

- *(ci)* fix ci selection for plugin test-only changes

## [0.137.3](https://github.com/DecapodLabs/decapod/compare/v0.137.2...v0.137.3) - 2026-11-11

### Other

- recover aptitude prompt-history regressions

## [0.137.2](https://github.com/DecapodLabs/decapod/compare/v0.137.1...v0.137.2) - 2026-11-11

### Fixed

- *(governance)* reconcile reviewed source inventory for v0.137.1

### Other

- *(governance)* preserve PR source lineage and restore forward ancestry
- *(storage)* govern v0.137.0 production readiness assessment

## [0.137.1](https://github.com/DecapodLabs/decapod/compare/v0.137.0...v0.137.1) - 2026-11-11

### Fixed

- *(ci)* bind release policy tests to shared implementation module
- *(ci)* validate push ancestors relative to accepted head

### Other

- *(authz)* review current agent authority contracts against verified source fingerprint
- *(ci)* align immutable push-range assertions with accepted fork semantics
- *(governance)* sync v0.137.0 generated projections with accepted master
- incorporate latest master without dropping delegated RBAC tests
- *(authz)* clarify cloud grant revocation and inherited-role denial
- *(governance)* review push ancestry and delegated cloud RBAC on exact source
- *(ci)* apply Rust formatter to push ancestry regressions
- *(authz)* specify protected cross-principal custody proof
- *(governance)* bind delegated RBAC spec reviews to current source
- *(governance)* refresh current architecture and interface manifest digests
- *(authz)* reconcile architecture and interface reviews with cloud delegation
- *(governance)* refresh release-bound artifacts for decapod v0.136.4
- *(authz)* satisfy Rust formatting for cloud owner assertion
- *(authz)* assert principal-bound cloud custody and document delegated roles

## [0.137.0](https://github.com/DecapodLabs/decapod/compare/v0.136.4...v0.137.0) - 2026-11-11

### Added

- *(storage)* bind repository and local principal context once per SQLite shard
- *(storage)* compress cold LCM summary fields behind a lossless typed codec

### Fixed

- *(ci)* compile immutable push ancestry tests against shared classifier
- *(ci)* validate immutable workbranch push ancestry against accepted fork
- *(storage)* satisfy Rust 1.96 Clippy benchmark divisibility check
- *(storage)* format compaction and scope code and simplify scope row type
- *(storage)* pass borrowed connection into transactional compactor
- *(storage)* preserve Bazel lock and rustfmt Rust-only benchmark suite

### Other

- *(storage)* prove lossless B-tree convergence, LCM compression and rollback
- *(storage)* compare compact tables by stable primary key rather than rowid
- *(storage)* avoid default-prompt growth and support compact table fixture snapshots
- *(storage)* collapse composite primary key btrees in the same guarded migration
- *(storage)* replace Python size probe with Rust byte-exact benchmark
- *(storage)* initialize decision history before checking schema
- *(storage)* pin exhaustive logical inventory and check runtime core drift
- *(storage)* add reproducible size-first physical layout probe
- *(storage)* execute compaction regressions in required core CI
- *(specs)* refresh v0.136.4 release-bound projections from validated CI output
- *(storage)* compact redundant SQLite indexes with guarded migration

## [0.136.4](https://github.com/DecapodLabs/decapod/compare/v0.136.3...v0.136.4) - 2026-11-11

### Fixed

- *(cli)* report version without opening project storage
- *(ci)* anchor Nix smoke discovery in private scratch
- *(ci)* isolate Nix smoke checks from checkout storage

### Other

- *(cli)* isolate stateful storage permission rejection
- *(governance)* refresh config-bound spec manifest
- *(governance)* reconcile accepted source inventory
- *(governance)* preserve Nix controller support blocker
- *(governance)* record reconciled Nix validation retry

## [0.136.3](https://github.com/DecapodLabs/decapod/compare/v0.136.2...v0.136.3) - 2026-11-10

### Added

- *(nix)* publish packages.default to a binary cache on release merges

### Fixed

- *(nix)* gate Cachix publication on native GitHub-hosted release merges, keeping the write token out of Buildkite imports and failing publication if credentials are unavailable

### Other

- *(governance)* explain immutable push-event CI recovery

## [0.136.2](https://github.com/DecapodLabs/decapod/compare/v0.136.1...v0.136.2) - 2026-11-10

### Fixed

- *(ci)* bound full Gatling suite at 900s on v0.136.1

## [0.136.1](https://github.com/DecapodLabs/decapod/compare/v0.136.0...v0.136.1) - 2026-11-10

### Fixed

- *(build)* reproducible Nix outputs with v0.136.0 governed proof

## [0.136.0](https://github.com/DecapodLabs/decapod/compare/v0.135.0...v0.136.0) - 2026-11-10

### Other

- [**breaking**] make Laya the sole assessment contract

## [0.135.0](https://github.com/DecapodLabs/decapod/compare/v0.134.2...v0.135.0) - 2026-11-09

### Other

- use bounded Tokio client for delayed-header regression
- make Supabase fixture request reads portable
- stabilize runtime fixtures and correct security review
- align PR1589 with accepted Decapod v0.134.2
- repair macOS custody fixtures and typed recovery assertions
- integrate v0.134.1 for datastore and Laya changes
- *(storage)* remove redundant event sequence index

## [0.134.2](https://github.com/DecapodLabs/decapod/compare/v0.134.1...v0.134.2) - 2026-11-09

### Added

- *(validate)* audited RBAC-only bypass explicitly remains unproven
- *(policy)* authorize exceptional operations from bounded main-repo RBAC
- *(policy)* typed fail-closed RBAC grants and explicit validation exception CLI
- *(todo)* repeatable reviewed-gap CLI in one broker transaction

### Fixed

- *(governance)* rebind final source review after branch-proof repair
- *(governance)* require explicit branch fork proof when reflog is absent
- *(ci)* bind reviewed specs to current source fingerprint
- *(ci)* refresh accepted release projections and diagnose stale spec bindings
- *(ci)* restore test compilation and rustfmt consistency
- *(governance)* preserve continued branch state on workspace initialization
- *(governance)* admit accepted-context continuation on existing PR without rewriting history
- *(projections)* synchronize manifest and living-spec attestations with candidate source
- *(projections)* commit Decapod-generated release 0.134.0 entrypoints and Dockerfile
- *(governance)* explicitly review actual interface, architecture and security scope
- *(governance)* drop unused production journal wrappers and author material validation contract
- *(docs)* generate RBAC and Laya reference from source contract
- *(init)* compile typed policy config and preserve grants during refresh
- *(init)* retain exceptional policy and Laya configuration in init options
- *(verify)* reject arbitrary decapod-prefixed executables
- *(todo)* require configured RBAC role for reviewed gap repair and audit it
- *(verify)* normalize per-run identity in every readiness receipt
- *(verify)* authorize exact running Nix-wrapped executable
- *(todo)* atomically accept multiple reviewed journal gaps

### Other

- *(ci)* rustfmt governance branch-proof regressions
- *(ci)* align spec-review diagnostics with rustfmt
- *(master)* reconcile v0.134.1 release and PR #1587 into #1585
- *(governance)* preserve strict checkpoint proof across accepted-label continuation
- apply exact rustfmt CI diff across governance repair
- *(policy)* keep bounded RBAC reader warning-clean
- *(policy)* RBAC permission isolation, bypass CLI, and Laya default
- *(agent)* retain typed Laya schema and RBAC policy contract
- explain auditable RBAC exceptions and Laya opt-in
- explicitly gate Laya, journal repair and validation exceptions
- *(verify)* two-run Laya and future receipt normalization
- *(todo)* prove multi-gap repair atomicity and replay

## [0.134.1](https://github.com/DecapodLabs/decapod/compare/v0.134.0...v0.134.1) - 2026-11-09

### Fixed

- *(build)* align required path-dependency lock with accepted release
- *(validation)* enumerate pinned macOS directories without dev-fd paths

## [0.134.0](https://github.com/DecapodLabs/decapod/compare/v0.133.2...v0.134.0) - 2026-11-09

### Added

- *(intent)* rebase immutable change-impact projection onto v0.133.2

### Fixed

- *(intent)* a zero-byte Git delta is a complete empty observation
- *(intent)* retain malformed empty fields in bounded NUL parser
- *(intent)* bound Git diff capture before parsing and exclude dirty edits

### Other

- *(intent)* apply exact rustfmt output from source CI
- *(specs)* commit exact Decapod v0.133.2 source projections

## [0.133.2](https://github.com/DecapodLabs/decapod/compare/v0.133.1...v0.133.2) - 2026-11-09

### Fixed

- *(build)* align standalone worker with accepted Decapod release
- *(governance)* recover work without inventing historical proof

### Other

- include accepted intent reconciliation in generated RPC index
- reconcile governance candidate with accepted v0.133.1
- *(governance)* keep recovery focused on current Laya contract
- *(governance)* reconcile fixtures with verified checkout custody

## [0.133.1](https://github.com/DecapodLabs/decapod/compare/v0.133.0...v0.133.1) - 2026-11-09

### Added

- *(intent)* reconstruct governed intent reconciliation contract

### Fixed

- *(ci)* isolate broker deadline acceptance from sibling tests
- *(build)* prefer verified official Bazel release mirror
- *(build)* retry pinned GitHub release downloads
- *(proof)* reconcile accepted release source inventory

## [0.133.0](https://github.com/DecapodLabs/decapod/compare/v0.132.0...v0.133.0) - 2026-11-09

### Fixed

- *(ci)* scope template migration to Decapod lineage and update custody tests
- *(ci)* correct entrypoint transition argument and rustfmt output
- *(kernel)* regenerate candidate canonical agent entrypoints
- *(kernel)* bind template migration to accepted-source history
- *(kernel)* admit independent tasks with fenced checkout custody

### Other

- *(core)* authenticate second workspace actor with own session
- *(ci)* apply rustfmt to authored-spec comparison
- *(core)* compare authored spec material across managed workspace admission
- *(ci)* bound CLI fixture broker idle for parallel runner budgets
- *(ci)* apply rustfmt to managed workspace regression fixture
- *(ci)* prove spec projection with task-bound worktrees and parallel agents
- *(ci)* apply rustfmt to custody regression updates
- *(ci)* reconcile generated RPC operation index
- *(ci)* conform history transition to rustfmt multiline condition
- *(governance)* refresh release-bound agent entrypoints

## [0.132.0](https://github.com/DecapodLabs/decapod/compare/v0.131.0...v0.132.0) - 2026-11-08

### Added

- judge verifier integrity from observed isolation

### Fixed

- bind isolation and capability judgments to evidence

### Other

- refresh the VALIDATION attestation
- refresh the SECURITY attestation
- refresh the spec README attestation
- refresh the OPERATIONS attestation
- refresh the INTERFACES attestation
- refresh the ARCHITECTURE attestation
- refresh the SEMANTICS attestation
- refresh the INTENT attestation
- refresh the spec manifest fingerprint
- require evidence references in INTENT
- require per-axis evidence in INTERFACES
- require per-axis evidence in ARCHITECTURE
- require per-axis evidence in SEMANTICS
- bind verifier evidence in the transition architecture
- *(governance)* bind plan, claim, and spec reviews
- refresh the GEMINI entrypoint pin
- refresh the CODEX entrypoint pin
- refresh the CLAUDE entrypoint pin
- refresh the AGENTS entrypoint pin
- pin the managed image to v0.131.0
- refresh the spec manifest fingerprint
- refresh the VALIDATION attestation
- refresh the SECURITY attestation
- refresh the spec README attestation
- refresh the OPERATIONS attestation
- refresh the INTERFACES attestation
- refresh the ARCHITECTURE attestation
- refresh the SEMANTICS attestation
- state the evidence boundary in INTENT
- update INTERFACES for verifier integrity
- update ARCHITECTURE for verifier integrity
- update SEMANTICS for verifier integrity
- describe verifier integrity on the transition kernel

## [0.131.0](https://github.com/DecapodLabs/decapod/compare/v0.130.2...v0.131.0) - 2026-11-07

### Other

- record the publication repair in the audit
- *(governance)* record the unchanged security spec review
- *(governance)* bind the trajectory to the governed plan
- *(governance)* record current spec reviews
- record .decapod/managed/Dockerfile.decapod
- record GEMINI.md
- record CODEX.md
- record CLAUDE.md
- record AGENTS.md
- record tests/unit/core/work_claim_tests.rs
- record tests/unit/core/projection_tests.rs
- record tests/created_branch_workflow_policy.rs
- record src/decapod/lib.rs
- record src/decapod/core/validation_rules.rs
- record src/decapod/core/validate.rs
- record src/decapod/core/todo.rs
- record src/decapod/core/state_commit.rs
- record src/decapod/core/state.rs
- record src/decapod/core/rpc.rs
- record src/decapod/core/projection.rs
- record src/decapod/core/mod.rs
- record src/decapod/core/governed_transition.rs
- record docs/audits/governed-state-machine-audit.md
- record docs/architecture/governed-transitions.md
- record docs/architecture/governed-execution.md
- record .decapod/managed/specs/VALIDATION.md
- record .decapod/managed/specs/SEMANTICS.md
- record .decapod/managed/specs/SECURITY.md
- record .decapod/managed/specs/README.md
- record .decapod/managed/specs/OPERATIONS.md
- record .decapod/managed/specs/INTERFACES.md
- record .decapod/managed/specs/INTENT.md
- record .decapod/managed/specs/ARCHITECTURE.md
- record .decapod/managed/specs/.manifest.json
- *(governance)* begin the governed-transition pull request

## [0.130.2](https://github.com/DecapodLabs/decapod/compare/v0.130.1...v0.130.2) - 2026-11-07

### Fixed

- restore #1536 SQLite runtime prose in OPERATIONS.md dropped by the rebase seed ([#1544](https://github.com/DecapodLabs/decapod/pull/1544))
- re-record spec reviews at the post-regen fingerprint ([#1544](https://github.com/DecapodLabs/decapod/pull/1544))
- re-record spec reviews at the #1544 head fingerprint
- prefix native per-check validation errors with the check name ([#1544](https://github.com/DecapodLabs/decapod/pull/1544))
- name path, detected and expected format/arch in macOS native Mach-O rejection ([#1544](https://github.com/DecapodLabs/decapod/pull/1544))
- name path, detected and expected format/arch in Linux native ELF rejection ([#1544](https://github.com/DecapodLabs/decapod/pull/1544))

### Other

- regenerate release-bound entrypoints, Dockerfile pin and spec projections for v0.130.1 ([#1544](https://github.com/DecapodLabs/decapod/pull/1544))
- *(changelog)* record native executable naming fix for #1544
- *(specs)* document named-executable native format rejection in ARCHITECTURE.md ([#1544](https://github.com/DecapodLabs/decapod/pull/1544))
- cargo fmt the new executable-format helpers ([#1544](https://github.com/DecapodLabs/decapod/pull/1544))
- cover executable format/arch naming in native_executable rejections ([#1544](https://github.com/DecapodLabs/decapod/pull/1544))
- seed workspace branch for #1544 on v0.130.0 master (e3c280ee)

### Fixed

- name the check, configured executable path, detected format/arch and expected format/arch in native ELF/Mach-O validation rejections ([#1544](https://github.com/DecapodLabs/decapod/issues/1544))

## [0.130.1](https://github.com/DecapodLabs/decapod/compare/v0.130.0...v0.130.1) - 2026-11-07

### Fixed

- identify supported Nix setup in SQLite runtime error ([#1536](https://github.com/DecapodLabs/decapod/pull/1536))
- carry SQLite runtime library in the Nix package output ([#1536](https://github.com/DecapodLabs/decapod/pull/1536))

### Other

- rebind #1536 artifacts onto v0.130.0 master - regenerate surfaces, reconcile digest, record spec reviews and refresh projections ([#1536](https://github.com/DecapodLabs/decapod/pull/1536))
- rebind #1536 artifacts onto post-#1540 master (c6b7919d) - refresh projections and record spec reviews ([#1536](https://github.com/DecapodLabs/decapod/pull/1536))
- rebind #1536 artifacts onto v0.129.0 master - regenerate surfaces, reconcile digest, record spec reviews and refresh projections ([#1536](https://github.com/DecapodLabs/decapod/pull/1536))
- refresh specs manifest after #1536 digest reconcile
- regenerate v0.126.5 entrypoints and re-review specs after #1536 rebase
- regenerate specs projections on v0.126.5 after #1536 rebase
- rebase #1536 onto v0.126.5 and reconcile source digest
- refresh specs manifest after #1536 digest reconcile
- reconcile proof profile source digest for #1536 branch
- refresh specs manifest and attestations after #1536 spec updates
- document Nix SQLite runtime packaging in specs ([#1536](https://github.com/DecapodLabs/decapod/pull/1536))
- seed workspace branch for #1536 on v0.126.4 base

## [0.130.0](https://github.com/DecapodLabs/decapod/compare/v0.129.0...v0.130.0) - 2026-11-07

### Added

- add --accept-historical-gap/--reason to todo journal checkpoint ([#1534](https://github.com/DecapodLabs/decapod/pull/1534))
- add reviewed historical-gap repair to task journal ([#1534](https://github.com/DecapodLabs/decapod/pull/1534))

### Fixed

- pass None skip to check_complete_suffix in task_transfer ([#1534](https://github.com/DecapodLabs/decapod/pull/1534))

### Other

- rebind #1534 artifacts onto v0.129.0 master - regenerate surfaces, reconcile digest, record spec reviews and refresh projections ([#1534](https://github.com/DecapodLabs/decapod/pull/1534))
- refresh specs manifest after #1534 digest reconcile
- regenerate v0.126.5 entrypoints and re-review specs after #1534 rebase
- regenerate specs projections on v0.126.5 after #1534 rebase
- rebase #1534 onto v0.126.5 and reconcile source digest
- refresh specs manifest after #1534 digest reconcile
- reconcile proof profile source digest for #1534 branch
- refresh specs manifest and attestations after #1534 spec update
- document todo journal historical-gap repair in INTERFACES.md ([#1534](https://github.com/DecapodLabs/decapod/pull/1534))
- update task_journal_checkpoint call in plugins/todo ([#1534](https://github.com/DecapodLabs/decapod/pull/1534))
- update task_journal_checkpoint call in todo_release_tests ([#1534](https://github.com/DecapodLabs/decapod/pull/1534))
- cover historical-gap repair in task journal tests ([#1534](https://github.com/DecapodLabs/decapod/pull/1534))
- seed workspace branch for #1534 on v0.126.4 base

## [0.129.0](https://github.com/DecapodLabs/decapod/compare/v0.128.0...v0.129.0) - 2026-11-07

### Added

- add reviewed ci_only declaration to source_coverage ([#1531](https://github.com/DecapodLabs/decapod/pull/1531))

### Fixed

- complete ci_only closure for #1531 - all-CI-only repos keep local proof, agent docs aligned ([#1531](https://github.com/DecapodLabs/decapod/pull/1531))
- allow ci_only source_coverage rows to omit commands in config.toml ([#1531](https://github.com/DecapodLabs/decapod/pull/1531))

### Other

- re-record spec reviews and refresh projections at rebound v0.128.0 head ([#1531](https://github.com/DecapodLabs/decapod/pull/1531))
- regenerate v0.128.0 release-bound entrypoints, manifest and Dockerfile pin after rebase ([#1531](https://github.com/DecapodLabs/decapod/pull/1531))
- refresh specs manifest after #1531 digest reconcile
- regenerate v0.126.5 entrypoints and re-review specs after #1531 rebase
- regenerate specs projections on v0.126.5 after #1531 rebase
- rebase #1531 onto v0.126.5 and reconcile source digest
- refresh specs manifest after #1531 digest reconcile
- reconcile proof profile source digest for #1531 branch
- refresh specs manifest and attestations after #1531 spec update
- document reviewed ci_only declaration in INTERFACES.md ([#1531](https://github.com/DecapodLabs/decapod/pull/1531))
- update SourceCoverage constructor in consumer_readiness ([#1531](https://github.com/DecapodLabs/decapod/pull/1531))
- update SourceCoverage constructor in lib_init_prompt_tests ([#1531](https://github.com/DecapodLabs/decapod/pull/1531))
- cover ci_only source_coverage declaration ([#1531](https://github.com/DecapodLabs/decapod/pull/1531))
- seed workspace branch for #1531 on v0.126.4 base

### Added

- `repo.pr-readiness.v1` `source_coverage` rows may declare a reviewed CI-only limitation (`ci_only = true` + `reason`, `commands` omitted) instead of a false local mapping; the row is pinned by `reviewed_commands_digest` and reported in `validation-results.v3` as a `NonApplicable` limitation stage, never counted as a passed check (#1531)

## [0.128.0](https://github.com/DecapodLabs/decapod/compare/v0.127.1...v0.128.0) - 2026-11-07

### Added

- Implement validation rules system

### Fixed

- re-record spec reviews at the fingerprint of the group_broker-bound head
- give group_broker contention clients 300s headroom under bazel parallel load
- Record final spec reviews with latest code fingerprint
- drain rpc child pipes concurrently with bounded wait in interop harness; long bazel timeout for interop_conformance
- Record final spec reviews with clean-tree repo signal fingerprint
- re-record spec reviews against clean-tree repo signal fingerprint
- regenerate release-bound spec projections with clean-tree fingerprint (v0.127.1 evaluator)
- Record spec review for INTERFACES.md with current code fingerprint
- Record final spec reviews with latest code fingerprint
- refresh spec projections and re-review ARCHITECTURE/INTERFACES/SECURITY after CI fixes
- restore native readiness receipt bundle and per-check diagnostics
- add interop harness to //:interop_conformance bazel srcs
- Record unchanged_with_reason spec review for SECURITY.md
- Record updated spec review for ARCHITECTURE.md
- Record updated spec review for INTERFACES.md
- Refresh specs manifest after updating entrypoints to v0.127.1
- Update to v0.127.1 release fingerprints
- Update to v0.127.0 release fingerprints
- Merge master governance.json and sync entrypoint files
- Record updated spec review for INTERFACES.md
- Remove all dagger references from codebase

### Other

- Merge origin/master v0.127.1 into validation-rules-system branch
- Refresh specs manifest after master merge
- Resolve conflicts with origin/master by keeping feature branch versions
- Refresh specs manifest after dagger removal
- Add governance checkpoint for validation rules implementation

## [0.127.1](https://github.com/DecapodLabs/decapod/compare/v0.127.0...v0.127.1) - 2026-11-06

### Added

- evidence-backed governance interoperability (#870/#871)

### Fixed


### Other

- port #1533 INTERFACES section and refresh specs manifest to v0.127.0 after rebase
- reconcile reviewed source inventory digest after rebase onto master 56016070 (v0.127.0)
- repin managed Dockerfile to decapod v0.127.0 after rebase onto master 56016070
- regenerate entrypoints to v0.127.0 after rebase onto master 56016070
- refresh spec review dispositions after PR #1541 scope correction
- rescope PR #1541 to Decapod implementation substrate per reviewer hold
- refresh specs manifest config hash after source digest reconciliation
- regenerate release-bound surfaces to v0.126.5 executor release
- reconcile reviewed source inventory digest for interop conformance CI target

## [0.127.0](https://github.com/DecapodLabs/decapod/compare/v0.126.5...v0.127.0) - 2026-11-06

### Added

- add repo.session_auto_update opt-in config key ([#1533](https://github.com/DecapodLabs/decapod/pull/1533))

### Fixed

- correct crates.io version fetch and make auto-install opt-in ([#1533](https://github.com/DecapodLabs/decapod/pull/1533))
- identify crates.io version check with User-Agent ([#1533](https://github.com/DecapodLabs/decapod/pull/1533))

### Other

- Fix specs manifest entrypoint hashes with branch-built binary ([#1533](https://github.com/DecapodLabs/decapod/pull/1533))
- Re-review canonical specs against final code state ([#1533](https://github.com/DecapodLabs/decapod/pull/1533))
- use .ok() when mapping the registry fetch result ([#1533](https://github.com/DecapodLabs/decapod/pull/1533))
- Regenerate governed entrypoints without the cargo-install bootstrap ([#1533](https://github.com/DecapodLabs/decapod/pull/1533))
- Add CHANGELOG Unreleased entry for the entrypoint/version-check interface change ([#1533](https://github.com/DecapodLabs/decapod/pull/1533))
- Document no-auto-install entrypoint contract and unambiguous is_latest in INTERFACES ([#1533](https://github.com/DecapodLabs/decapod/pull/1533))
- Add behavioral regression tests for update authorization ([#1533](https://github.com/DecapodLabs/decapod/pull/1533))
- Document informational version check and session-acquire update path ([#1533](https://github.com/DecapodLabs/decapod/pull/1533))
- Make session acquire the single authoritative update path; disambiguate is_latest ([#1533](https://github.com/DecapodLabs/decapod/pull/1533))
- Enforce no-auto-install entrypoint contract in validate ([#1533](https://github.com/DecapodLabs/decapod/pull/1533))
- Remove cargo-install auto-bootstrap from generated entrypoint templates ([#1533](https://github.com/DecapodLabs/decapod/pull/1533))
- refresh specs manifest after #1533 digest reconcile
- regenerate v0.126.5 entrypoints and re-review specs after #1533 rebase
- regenerate specs projections on v0.126.5 after #1533 rebase
- rebase #1533 onto v0.126.5 and reconcile source digest
- refresh specs manifest after #1533 digest reconcile
- reconcile proof profile source digest for #1533 branch
- refresh specs manifest and attestations after #1533 spec update
- document release version check and opt-in auto-update in INTERFACES.md ([#1533](https://github.com/DecapodLabs/decapod/pull/1533))
- cover crates.io version check parsing and opt-in default ([#1533](https://github.com/DecapodLabs/decapod/pull/1533))
- seed workspace branch for #1533 on v0.126.4 base

### Fixed

- interface: generated entrypoint contracts no longer run `cargo install decapod`; `decapod session acquire` is the single authoritative update path (auto-install stays opt-in via `repo.session_auto_update`), and `capabilities` reports `version_check` ok/unavailable with a null `latest_version` when crates.io is unreachable so `is_latest: true` is unambiguous ([#1533](https://github.com/DecapodLabs/decapod/issues/1533))

## [0.126.5](https://github.com/DecapodLabs/decapod/compare/v0.126.4...v0.126.5) - 2026-11-06

### Fixed

- qa verify recover --stale lists stale items instead of running validation ([#1527](https://github.com/DecapodLabs/decapod/pull/1527))

## [0.126.4](https://github.com/DecapodLabs/decapod/compare/v0.126.3...v0.126.4) - 2026-11-06

### Fixed

- prevent validate deadlock when worker output exceeds pipe capacity ([#1526](https://github.com/DecapodLabs/decapod/pull/1526))

### Other

- fix doc_lazy_continuation lint in #1526 pipe regression tests
- add deterministic #1526 regression tests for pipe deadlock and timeout cleanup
- record unchanged-with-reason reviews for canonical specs
- refresh specs manifest and projections after config reconciliation
- reconcile proof profile source digest and approve plan for #1526
- refresh specs manifest after checkpoint

## [0.126.3](https://github.com/DecapodLabs/decapod/compare/v0.126.2...v0.126.3) - 2026-11-05

### Fixed

- stabilize validation replay across native proof executions

### Other

- record verified issue 1473 recovery acceptance
- reconcile reviewed proof inventory after release
- preserve original issue task in validation custody
- reconcile recovery proof with v0.126.2 master
- reconcile recovery work with latest master
- record real historical recovery acceptance

## [0.126.2](https://github.com/DecapodLabs/decapod/compare/v0.126.1...v0.126.2) - 2026-11-04

### Fixed

- refresh v0.126.1 validation projections

### Other

- cover scoped claims and shared policy through CLI

## [0.126.1](https://github.com/DecapodLabs/decapod/compare/v0.126.0...v0.126.1) - 2026-11-04

### Other

- cover Justfile inventory on APFS with Rust fixture

## [0.126.0](https://github.com/DecapodLabs/decapod/compare/v0.125.0...v0.126.0) - 2026-11-04

### Fixed

- reject connection counters in owner write expressions
- bound daemonless broker connection reuse

### Other

- merge latest origin/master README update
- Update README.md
- bind spec reviews to final broker implementation
- resolve broker regression lint findings

## [0.125.0](https://github.com/DecapodLabs/decapod/compare/v0.124.3...v0.125.0) - 2026-11-04

### Added

- reuse supervised broker storage with caller isolation

### Fixed

- preserve first database open during owner discovery
- return broker schema inspection result directly

## [0.124.3](https://github.com/DecapodLabs/decapod/compare/v0.124.2...v0.124.3) - 2026-11-04

### Added

- *(todo)* allow opt-in basic shared claims

### Fixed

- repair shared claim lint and docs drift

### Other

- repair shared claim isolation and rollback fixtures

## [0.124.2](https://github.com/DecapodLabs/decapod/compare/v0.124.1...v0.124.2) - 2026-11-03

### Fixed

- refresh v0.124.1 readiness projections
- preserve native readiness recovery diagnostics

### Other

- reconcile native diagnostics with v0.124.1

## [0.124.1](https://github.com/DecapodLabs/decapod/compare/v0.124.0...v0.124.1) - 2026-11-03

### Fixed

- refresh v0.124 release-bound artifacts
- resolve recovered artifacts in task workspaces

## [0.124.0](https://github.com/DecapodLabs/decapod/compare/v0.123.8...v0.124.0) - 2026-11-03

### Other

- *(proof)* remove core Dagger integration

## [0.123.8](https://github.com/DecapodLabs/decapod/compare/v0.123.7...v0.123.8) - 2026-11-03

### Fixed

- preserve handoff contract during docs generation
- reconcile bounded claims with release 0.123.7
- reject ambiguous explicit claim footprints
- scope exclusive task claims to declared paths

## [0.123.7](https://github.com/DecapodLabs/decapod/compare/v0.123.6...v0.123.7) - 2026-11-03

### Other

- Merge release v0.123.6 into native acceptance follow-up
- add real released native readiness acceptance observer

## [0.123.6](https://github.com/DecapodLabs/decapod/compare/v0.123.5...v0.123.6) - 2026-11-03

### Other

- isolate local bootstrap from container autorun
- bind interface review to accepted master
- reconcile bootstrap regression with v0.123.5
- schedule bootstrap regression for test-only changes
- record bootstrap publication spec reviews
- record bootstrap execution and portable fixture paths
- execute documented task bootstrap order

## [0.123.5](https://github.com/DecapodLabs/decapod/compare/v0.123.4...v0.123.5) - 2026-11-03

### Fixed

- *(tests)* compare recovery environment keys as OsStr

### Other

- *(governance)* review recovery-related publication contracts
- *(governance)* review current recovery interface source
- *(governance)* refresh official v0.123.4 entrypoints
- *(verify)* add real CLI historical recovery acceptance harness

## [0.123.4](https://github.com/DecapodLabs/decapod/compare/v0.123.3...v0.123.4) - 2026-11-03

### Fixed

- reconcile bootstrap ordering branch with accepted master
- *(init)* regenerate canonical entrypoints from CI-built template
- *(deps)* update Tokio for shared security advisory
- *(init)* orient-after-workspace

### Other

- *(specs)* align manifest with source-generated entrypoints
- *(specs)* refresh provenance after canonical entrypoint repair
- *(specs)* record publication reviews and refresh projections
- *(proof)* apply symlink-aware reviewed lock inventory
- *(proof)* reconcile reviewed Tokio lock inventory
- *(deps)* sync generated Bazel lock for Tokio
- *(specs)* refresh manifest after config reconciliation
- *(proof)* reconcile accepted release source inventory
- *(specs)* refresh issue 1479 projections
- *(specs)* define-initialization-order
- *(init)* align-quickstart-order
- *(init)* exercise-governed-order
- *(governance)* initialize issue 1479 with official release

## [0.123.3](https://github.com/DecapodLabs/decapod/compare/v0.123.2...v0.123.3) - 2026-11-03

### Fixed

- reconcile prompt context branch with accepted master
- satisfy prompt tokenizer Clippy lint
- synchronize derived Bazel Tokio lock
- update Tokio lock for reviewed security advisory
- preserve client-specific HTTP option semantics
- bound read-only HTTP option classification
- gate dynamic HTTP request arguments
- retain nested HTTP substitution context
- bound HTTP markers to command context
- retain HTTP credential and mutation markers
- distinguish HTTP diagnostics from unsafe execution

### Other

- preserve independent RPC bootstrap failure
- refresh prompt gate reviews after Clippy repair
- record current prompt gate spec reviews
- record prompt candidate security dependency repair
- reconcile reviewed Tokio source inventory
- record verified public prompt gate candidate
- record bounded prompt gate source review
- refresh HTTP option spec projections
- bound HTTP option classification contract
- cover opaque HTTP option review
- refresh dynamic HTTP spec projections
- specify dynamic request argument review
- cover dynamic HTTP argument boundaries
- cover nested remote fetch substitution
- refresh bounded HTTP spec projections
- define bounded HTTP diagnostic context
- cover bounded HTTP context regressions
- reconcile released source inventory
- refresh prompt context spec projections
- specify prompt context safety boundaries
- cover HTTP auth and request method variants
- verify prompt context gate through stdin CLI
- cover quoted HTTP and historical prompt contexts
- bootstrap governed prompt context repair

## [0.123.2](https://github.com/DecapodLabs/decapod/compare/v0.123.1...v0.123.2) - 2026-11-03

### Fixed

- reconcile handoff recovery with v0.123.1
- *(todo)* preserve IO causes with recovery context
- *(todo)* return agent-directed handoff recovery diagnostics
- *(build)* align Bazel lock with Tokio security update
- *(deps)* update Tokio for RUSTSEC-2026-0386
- *(policy)* preserve read-only diagnostic boundary
- *(handoff)* update docs/agent/command-contracts.md
- *(handoff)* update tests/plugins/policy.rs
- *(handoff)* update tests/plugins/todo.rs
- *(handoff)* update src/decapod/plugins/policy.rs
- *(handoff)* update src/decapod/core/todo.rs

### Other

- refresh caller fixture review projections
- clarify caller regression category preconditions
- use seeded categories for concurrent caller fixture
- clarify accepted architecture review disposition
- bind handoff recovery trajectory task
- bind reviewed recovery context projections
- *(specs)* preserve typed failures in recovery output
- *(todo)* assert normalized recovery reason
- bind runtime recovery diagnostic projections
- *(specs)* define runtime handoff recovery diagnostics
- describe handoff runtime recovery output
- *(todo)* enforce agent recovery output contract
- bind agent-only recovery contract projections
- *(specs)* preserve authority in harness-mediated approval
- *(specs)* define agent-only recovery execution
- keep ownership recovery agent-executed
- bind handoff CI fixture repair projections
- *(specs)* record executed handoff fixture findings
- *(todo)* repair executed handoff identity fixtures
- bind reviewed Bazel repair publication material
- *(validation)* review Tokio Bazel source inventory
- bind reviewed handoff publication material
- *(specs)* bound read-only diagnostic guarantee
- *(validation)* review Tokio security inventory
- bind read-only diagnostic repair projections
- *(specs)* preserve read-only policy diagnostic contract
- *(policy)* exercise configured read-only approval boundary
- *(policy)* keep read diagnostics free of mutation side effects
- *(validation)* reconcile accepted release source inventory
- bind reviewed specs to handoff candidate
- *(specs)* preserve security boundaries in ownership recovery
- refresh handoff proof projections
- *(todo)* reject expired recovery approvals
- *(specs)* define handoff caller and recovery authority
- initialize handoff repair with release-bound governance

## [0.123.1](https://github.com/DecapodLabs/decapod/compare/v0.123.0...v0.123.1) - 2026-11-03

### Fixed

- reconcile caller isolation with v0.123.0
- *(build)* synchronize Bazel lock with patched Tokio
- *(deps)* update Tokio past AsyncFd advisory
- *(broker)* resolve executable independently of caller cwd
- *(broker)* restore caller isolation group_broker_tests.rs
- *(broker)* restore caller isolation group_broker.rs

### Other

- *(governance)* refresh build repair spec bindings
- *(proof)* reconcile synchronized Bazel inventory
- *(governance)* bind caller publication spec reviews
- *(proof)* reconcile patched dependency inventory
- *(specs)* clarify caller context security custody
- *(specs)* define internal caller protocol boundary
- *(specs)* refresh shared leader regression attestations
- *(broker)* require shared leader claim routing
- *(specs)* refresh caller custody attestations
- *(proof)* reconcile reviewed release inventory
- *(specs)* define broker caller custody
- *(broker)* retain concurrent request identity
- *(governance)* initialize release controller workspace

## [0.123.0](https://github.com/DecapodLabs/decapod/compare/v0.122.1...v0.123.0) - 2026-11-03

### Fixed

- *(deps)* synchronize generated Bazel Tokio lock
- *(deps)* update Tokio to 1.53.3
- *(proof)* bind root workspace argument literals

### Other

- *(governance)* bind CI lint and docs input repair reviews
- *(proof)* reconcile reviewed dependency inventory

## [0.122.1](https://github.com/DecapodLabs/decapod/compare/v0.122.0...v0.122.1) - 2026-11-03

### Fixed

- reconcile native receipt branch with release 0.122.0
- *(governance)* reconcile generated Bazel source inventory
- *(build)* synchronize Bazel lock for Tokio security update
- *(governance)* reconcile Tokio source inventory
- *(deps)* update Tokio for RUSTSEC-2026-0386
- *(validation)* atomically publish native completion bundle
- *(governance)* reconcile reviewed release source inventory
- *(issue1474)* replay governance_artifacts.rs receipt custody repair
- *(issue1474)* replay consumer_readiness.rs receipt custody repair
- *(issue1474)* replay workspace_publication_tests.rs receipt custody repair
- *(issue1474)* replay validation_runtime.rs receipt custody repair
- *(issue1474)* replay workspace.rs receipt custody repair

### Other

- *(governance)* review final native receipt repair material
- *(governance)* refresh repaired proof input projections
- *(spec)* record bounded Tokio module lock repair
- *(validation)* apply CI formatting for consumer_readiness.rs
- *(validation)* apply CI formatting for tests.rs
- *(validation)* apply CI formatting for validation_runtime.rs
- *(governance)* record source-bound receipt spec reviews
- *(governance)* refresh reviewed receipt specifications
- *(spec)* reconcile native receipt SECURITY contract
- *(spec)* reconcile native receipt OPERATIONS contract
- *(spec)* reconcile native receipt ARCHITECTURE contract
- *(spec)* reconcile native receipt INTERFACES contract
- *(governance)* refresh atomic completion projections
- *(validation)* clarify completion overwrite assertion
- *(spec)* require atomic native success publication
- *(governance)* locate atomic native receipt bundle
- *(validation)* require paired native completion artifacts
- *(validation)* cover failed native completion writes
- *(governance)* refresh canonical receipt specs
- *(spec)* define native full-proof receipt custody
- *(governance)* initialize canonical native receipt repair

## [0.122.0](https://github.com/DecapodLabs/decapod/compare/v0.121.3...v0.122.0) - 2026-11-03

### Fixed

- recover completion proof without rewriting task history ([#1482](https://github.com/DecapodLabs/decapod/pull/1482))

## [0.121.3](https://github.com/DecapodLabs/decapod/compare/v0.121.2...v0.121.3) - 2026-11-03

### Fixed

- preserve distinct paths in source inventory ([#1481](https://github.com/DecapodLabs/decapod/pull/1481))

## [0.121.2](https://github.com/DecapodLabs/decapod/compare/v0.121.1...v0.121.2) - 2026-11-01

### Other

- Update README.md
- Update README.md

## [0.121.1](https://github.com/DecapodLabs/decapod/compare/v0.121.0...v0.121.1) - 2026-10-22

### Fixed

- *(validation)* support the documented Buildkite artifact origin ([#1466](https://github.com/DecapodLabs/decapod/pull/1466))

## [0.121.0](https://github.com/DecapodLabs/decapod/compare/v0.120.1...v0.121.0) - 2026-10-21

### Fixed

- *(native-worker)* reconcile released path dependency lock
- *(cli)* authorize all steps within the original deadline
- *(native-worker)* bound toolchain measurement
- *(repository-proof)* preserve seal deadline and cancellation
- *(validation)* retain complete native recipe evidence
- *(native-proof)* execute bounded command sequences

### Other

- *(governance)* attest reviewed native execution specifications
- *(specs)* refresh native execution manifest
- *(governance)* pin managed container to v0.120.1
- *(governance)* refresh GEMINI for released controller
- *(governance)* refresh CODEX for released controller
- *(governance)* refresh CLAUDE for released controller
- *(governance)* refresh AGENTS for released controller
- *(specs)* reconcile semantics for bounded native execution
- *(specs)* reconcile security for bounded native execution
- *(specs)* reconcile readme for bounded native execution
- *(specs)* reconcile operations for bounded native execution
- *(specs)* reconcile validation for bounded native execution
- *(specs)* reconcile interfaces for bounded native execution
- *(specs)* reconcile architecture for bounded native execution
- *(specs)* reconcile intent for bounded native execution
- *(readiness)* record accepted proof and remaining scope
- *(validation)* review released native source inventory
- *(validation)* cover stable selection and complete Cargo recipes
- *(native-proof)* cover sequence safety and failure evidence
- *(native-proof)* add shared artifact fixture

## [0.120.1](https://github.com/DecapodLabs/decapod/compare/v0.120.0...v0.120.1) - 2026-10-21

### Fixed

- remove vulnerable Thrift through pinned Parquet
- resolve patched TLS trust dependencies
- report material spec gate pass and skip dispositions
- preserve Dockerfile bytes during release header refresh

### Other

- bind reviewed security changes to the specs manifest
- refresh semantics fingerprint for security repairs
- refresh specs index fingerprint for security repairs
- refresh operations fingerprint for security repairs
- refresh validation fingerprint for security repairs
- refresh interface fingerprint for security repairs
- refresh architecture fingerprint for security repairs
- refresh intent fingerprint for security repairs
- record the reviewed security repair source inventory
- map Dependabot repair to native verification
- isolate worker evidence fixtures from shell umask
- create private scientific collection fixtures explicitly
- regenerate Bazel metadata for patched TLS dependencies
- lock the native reader and TLS security updates
- bind the complete reviewed source and specs manifest
- align Gemini entrypoint with the installed controller
- align Codex entrypoint with the installed controller
- align Claude entrypoint with the installed controller
- align agent instructions with the installed controller
- align the managed workspace image with Decapod 0.120.0
- refresh the semantics codebase attestation
- refresh the specs index codebase attestation
- refresh the operations codebase attestation
- preserve controller and private evidence boundaries
- distinguish command proof from diagnostics and publication
- specify material spec gate execution records
- explain byte-preserving release projection validation
- specify immutable CI and release projection outcomes
- review the unchanged CI graph with the corrected fixture
- map remaining readiness issues to code and proof
- replay immutable release validation through the real CLI
- parse permissive umask using the native platform type
- cover byte-preserving release header refresh
- canonicalize owned rustup dispatch fixtures on macOS
- resolve owned CI scratch paths before containment checks

## [0.120.0](https://github.com/DecapodLabs/decapod/compare/v0.119.1...v0.120.0) - 2026-10-20

### Added


### Fixed

- compile public review source diagnostics
- refresh Bazel input lock for research fixtures
- preserve readiness obligations and audit public inputs
- revoke readiness after late validation errors
- stop failed scientific reduction before model setup
- retain scientific diagnostics when strict aggregation fails
- keep scientific nonce validation inside the native worker
- isolate one-shot Metal state and collect independent proof
- pin compatible native Metal runtime dependencies

### Other

- construct synthetic credential fixtures at runtime
- balance required CLI recovery coverage within finite budgets
- *(readiness)* adopt released validation controller 0.117

## [0.119.1](https://github.com/DecapodLabs/decapod/compare/v0.119.0...v0.119.1) - 2026-10-18

### Other

- Fix reviewed golden fixture in native snapshots ([#1458](https://github.com/DecapodLabs/decapod/pull/1458))

## [0.119.0](https://github.com/DecapodLabs/decapod/compare/v0.118.0...v0.119.0) - 2026-10-18

### Added

- *(validation)* add bounded native Rust worker proof ([#1455](https://github.com/DecapodLabs/decapod/pull/1455))

## [0.118.0](https://github.com/DecapodLabs/decapod/compare/v0.117.0...v0.118.0) - 2026-10-17

### Added

- support explicit task-scoped custody transfer ([#1453](https://github.com/DecapodLabs/decapod/pull/1453))

## [0.117.0](https://github.com/DecapodLabs/decapod/compare/v0.116.0...v0.117.0) - 2026-10-16

### Fixed

- *(validation)* activate source-bound CI API attestation ([#1450](https://github.com/DecapodLabs/decapod/pull/1450))

## [0.116.0](https://github.com/DecapodLabs/decapod/compare/v0.115.0...v0.116.0) - 2026-10-15

### Added

- *(validation)* bootstrap opt-in CI-attested policy ([#1448](https://github.com/DecapodLabs/decapod/pull/1448))

## [0.115.0](https://github.com/DecapodLabs/decapod/compare/v0.114.3...v0.115.0) - 2026-10-15

### Added

- add durable task and workunit recovery with fenced execution resume ([#1446](https://github.com/DecapodLabs/decapod/pull/1446))

## [0.114.3](https://github.com/DecapodLabs/decapod/compare/v0.114.2...v0.114.3) - 2026-10-15

### Fixed

- *(container)* close five publication and work-custody gaps ([#1442](https://github.com/DecapodLabs/decapod/pull/1442))

## [0.114.2](https://github.com/DecapodLabs/decapod/compare/v0.114.1...v0.114.2) - 2026-10-15

### Fixed

- *(container)* preserve recoverable workspace work ([#1440](https://github.com/DecapodLabs/decapod/pull/1440))

## [0.114.1](https://github.com/DecapodLabs/decapod/compare/v0.114.0...v0.114.1) - 2026-10-15

### Fixed

- *(governance)* reject destructive checkpoint ID reuse ([#1438](https://github.com/DecapodLabs/decapod/pull/1438))

## [0.114.0](https://github.com/DecapodLabs/decapod/compare/v0.113.0...v0.114.0) - 2026-10-15

### Fixed

- *(obligation)* derive readiness from current proof and dependencies ([#1436](https://github.com/DecapodLabs/decapod/pull/1436))

## [0.113.0](https://github.com/DecapodLabs/decapod/compare/v0.112.0...v0.113.0) - 2026-10-14

### Fixed

- restore consumer-local readiness and preserve init configuration ([#1434](https://github.com/DecapodLabs/decapod/pull/1434))

## [0.112.0](https://github.com/DecapodLabs/decapod/compare/v0.111.6...v0.112.0) - 2026-10-14

### Fixed

- align task proof fixtures and spec reviews
- retain plan gates during proof recovery
- finalize recovered proof as an atomic batch
- bind durable task proof to current revision

## [0.111.6](https://github.com/DecapodLabs/decapod/compare/v0.111.5...v0.111.6) - 2026-10-14

### Fixed

- enforce atomic task completion and claim custody ([#1427](https://github.com/DecapodLabs/decapod/pull/1427))

## [0.111.5](https://github.com/DecapodLabs/decapod/compare/v0.111.4...v0.111.5) - 2026-10-14

### Fixed

- scope constitution events and native docs deployment ([#1422](https://github.com/DecapodLabs/decapod/pull/1422))

## [0.111.4](https://github.com/DecapodLabs/decapod/compare/v0.111.3...v0.111.4) - 2026-10-14

### Fixed

- update Quinn security lock and reviewed importer compatibility ([#1420](https://github.com/DecapodLabs/decapod/pull/1420))

## [0.111.3](https://github.com/DecapodLabs/decapod/compare/v0.111.2...v0.111.3) - 2026-10-14

### Fixed

- *(governance)* revoke stale plan acceptance after contract edits ([#1418](https://github.com/DecapodLabs/decapod/pull/1418))

## [0.111.2](https://github.com/DecapodLabs/decapod/compare/v0.111.1...v0.111.2) - 2026-10-13

### Fixed

- *(governance)* enforce candidate scope and preserve journal history ([#1415](https://github.com/DecapodLabs/decapod/pull/1415))

## [0.111.1](https://github.com/DecapodLabs/decapod/compare/v0.111.0...v0.111.1) - 2026-10-13

### Fixed

- require positive hosted identity for release ownership

## [0.111.0](https://github.com/DecapodLabs/decapod/compare/v0.110.0...v0.111.0) - 2026-10-13

### Added

- validate candidates with independently accepted executors

### Fixed

- bind release policy inputs and refresh governed projections
- repair candidate inputs and isolate native release ownership
- regenerate validation guidance and context output expectations
- make unsupported validation controllers actionable
- verify no-change release branch creation and CPU budgets

### Other

- prove accepted executor builds and verifies edited candidates
- isolate executor fixtures and bind current release policies
- regenerate validation authority and repair guidance
- steer validation through already authorized branch retries

## [0.110.0](https://github.com/DecapodLabs/decapod/compare/v0.109.0...v0.110.0) - 2026-10-13

### Fixed

- keep governed validation push noninteractive

### Other

- batch fresh validation metadata reads
- verify documented security nodes exist
- clarify contribution and security guidance
- reconcile reviewed v0.109.0 source inventory
- make the README clear and useful at a glance

## [0.109.0](https://github.com/DecapodLabs/decapod/compare/v0.108.1...v0.109.0) - 2026-10-12

### Fixed

- restore product-level specs and agent-owned validation ([#1406](https://github.com/DecapodLabs/decapod/pull/1406))

## [0.108.1](https://github.com/DecapodLabs/decapod/compare/v0.108.0...v0.108.1) - 2026-10-12

### Other

- show verifiable agent work and sync accepted release
- *(validate)* batch custody reads and reuse runtime compilation

## [0.108.0](https://github.com/DecapodLabs/decapod/compare/v0.107.5...v0.108.0) - 2026-10-12

### Added

- run Buildkite validation on the PR workspace branch
- *(validate)* enforce full source preflight readiness
- enforce source readiness before workbranch publication

### Fixed

- *(ci)* stabilize release inputs and reduce preflight collection overhead ([#1403](https://github.com/DecapodLabs/decapod/pull/1403))
- *(ci)* verify authored head from exact PR merge checkout
- *(ci)* preserve validation context across PR runtimes
- *(validate)* canonicalize authenticated workflow identity
- *(validate)* authenticate provider-owned job log redirects
- *(validate)* pin reviewed importer compiler and platform runtimes
- compile provider and history regression fixtures
- execute material verification on the selected provider
- *(validation)* avoid redundant RPC path borrows
- *(validation)* run configured preflight directly on Buildkite
- *(validation)* align branch iteration and historical template proof
- converge measured Buildkite source preflight
- preserve provider trigger for Buildkite-only preflight
- repair source fixtures and streamline Buildkite preflight
- *(ci)* authenticate imported runtime custody and restore source checks
- create release projection scratch with private permissions
- isolate offline consumer fixture assumptions
- create disposable CI test state privately
- restore Buildkite workflow compatibility

### Other

- *(governance)* construct invalid journal history explicitly
- *(governance)* bind final RPC repair reviews
- *(governance)* retain remote-bound sixth prerequisite receipt
- *(governance)* bind the sixth preflight execution state
- bind fifth source prerequisite receipt
- bind unmarked preflight prerequisite receipt
- bind fourth candidate prerequisite receipt
- *(governance)* bind reviewed contracts to current preflight repair
- *(governance)* retain exact third-candidate prerequisite receipt
- retain exact second preflight prerequisite receipt
- bind second preflight trajectory
- bind prerequisite receipt to exact server source
- bind temporary snapshot prerequisites to current epoch
- bind private scratch validation to remote source
- record exact-source offline repair validation
- bind offline repair proof to final material
- record exact-source CI fixture validation
- bind CI fixture proof to current task epoch
- bind Buildkite repair proof to remote source
- preserve Buildkite regression evidence

## [0.107.5](https://github.com/DecapodLabs/decapod/compare/v0.107.4...v0.107.5) - 2026-10-11

### Fixed

- restore Buildkite workflow compatibility ([#1394](https://github.com/DecapodLabs/decapod/pull/1394))

## [0.107.4](https://github.com/DecapodLabs/decapod/compare/v0.107.3...v0.107.4) - 2026-10-11

### Fixed

- repair post-merge host tests and version-only release checks

### Other

- bind shared integration matrix proof to remote source
- shard integration tests after one shared build
- bind hermetic fixture validation to remote source
- declare release workflow fixture for Bazel sandbox
- bind Gatling fixture correction to remote validation
- bound idle batching for serial Gatling fixtures
- bind repair validation to the remote source
- use borrowed fixture paths and record packaging proof

## [0.107.3](https://github.com/DecapodLabs/decapod/compare/v0.107.2...v0.107.3) - 2026-10-11

### Added

- initialize fresh workbranch governance and owned build cleanup

### Fixed

- preserve exact workspace context and owned mount targets
- *(build)* keep owned scratch paths within Unix socket limits
- *(build)* use owning package labels for cleanup tests

### Other

- bind repair proof to remote source ancestor
- bind short scratch validation to remote ancestor
- bind corrected build validation to remote ancestor
- establish current validation epoch for build correction
- bind fresh governance validation to remote ancestor

## [0.107.2](https://github.com/DecapodLabs/decapod/compare/v0.107.1...v0.107.2) - 2026-10-11

### Added

- adopt compact checkpointed governance and final proof bundle
- integrate Dactyl recovery, agent workflows, and normalized governance

### Fixed

- checkpoint documentation automation and canonical CI fixtures

### Other

- bind CI repair validation to exact remote ancestor
- record remote-bound validation and final proof checkpoint
- bind publication custody to the approved plan

## [0.107.1](https://github.com/DecapodLabs/decapod/compare/v0.107.0...v0.107.1) - 2026-10-10

### Fixed

- *(workspace)* preserve atomic publication on musl ([#1385](https://github.com/DecapodLabs/decapod/pull/1385))

## [0.107.0](https://github.com/DecapodLabs/decapod/compare/v0.106.1...v0.107.0) - 2026-10-10

### Added

- combine Supabase consumer and contextual credential validation

### Fixed

- default cloud routing to Supabase and repair native build inputs

## [0.106.1](https://github.com/DecapodLabs/decapod/compare/v0.106.0...v0.106.1) - 2026-10-09

### Fixed

- make span-locations dependency use explicit
- classify explicit runtime password formatting ([#1370](https://github.com/DecapodLabs/decapod/pull/1370))

### Other

- refresh current release scanner validation proof
- Merge current master into bounded scanner review ([#1370](https://github.com/DecapodLabs/decapod/pull/1370))
- bind validation receipt to proof checkpoint ([#1370](https://github.com/DecapodLabs/decapod/pull/1370))
- record bounded host proof refresh ([#1370](https://github.com/DecapodLabs/decapod/pull/1370))

## [0.106.0](https://github.com/DecapodLabs/decapod/compare/v0.105.1...v0.106.0) - 2026-10-09

### Fixed

- preserve resource approval boundaries and isolate runtime proof
- *(policy)* merge current base and correct approval expiry and targets

### Other

- refresh authentic approval validation proof
- *(governance)* record approval regression and container proof
- *(policy)* prove target isolation expiry and revocation
- Refresh Decapod 0.104.3 managed pins
- Fix target-scoped policy approvals ([#1361](https://github.com/DecapodLabs/decapod/pull/1361))
- Fix target-scoped policy approvals

## [0.105.1](https://github.com/DecapodLabs/decapod/compare/v0.105.0...v0.105.1) - 2026-10-09

### Fixed

- harden workspace snapshots while preserving shared stores

### Other

- record snapshot launcher validation evidence
- Isolate container SQLite state on shared VM filesystems
- Isolate container SQLite state on shared VM filesystems

## [0.105.0](https://github.com/DecapodLabs/decapod/compare/v0.104.3...v0.105.0) - 2026-10-01

### Fixed

- make cli contract harness bazel-safe
- resolve core test binaries under bazel
- stabilize remaining GitHub test suites
- repair GitHub Actions test harness
- bound todo claims and repair federation replay

### Other

- refresh governed projections for v0.104.3
- record governed validation proof

## [0.104.3](https://github.com/DecapodLabs/decapod/compare/v0.104.2...v0.104.3) - 2026-09-22

### Fixed

- *(ci)* make Buildkite release planning tokenless
- *(ci)* keep release artifacts workspace-relative
- *(ci)* stabilize Buildkite workflow compatibility
- *(ci)* preserve selective tests with full checkout history
- *(ci)* tolerate missing PR diff base in Buildkite
- *(ci)* ignore generated validation metadata drift
- *(ci)* stabilize validation and Bazel artifacts
- *(ci)* make Buildkite PR validation deterministic
- *(ci)* keep Buildkite env checks at step scope
- *(ci)* make GitHub Actions portable in Buildkite

### Other

- *(governance)* refresh validation projections
- *(governance)* separate Buildkite compatibility proof
- *(governance)* record Buildkite compatibility proof
- *(ci)* parallelize Bazel test execution
- *(governance)* refresh after master merge
- *(governance)* record Buildkite compatibility proof
- *(governance)* record Buildkite migration compatibility

## [0.104.2](https://github.com/DecapodLabs/decapod/compare/v0.104.1...v0.104.2) - 2026-09-20

### Other

- record refresh validation evidence
- add interactive initialization refresh
- record final Jev initialization validation
- record validated Jev initialization
- record Jev initialization governance context
- persist Jev credentials during initialization

## [0.104.1](https://github.com/DecapodLabs/decapod/compare/v0.104.0...v0.104.1) - 2026-09-20

### Fixed

- preserve current master files in conflict resolution
- *(buildkite)* make post-release gates native and bounded

### Other

- *(governance)* refresh current validation bundle
- Merge master and refresh Buildkite migration cleanup
- *(governance)* record latest Buildkite migration result
- Merge master and remove obsolete Buildkite pipeline files
- *(buildkite)* generalize escalation guidance
- *(buildkite)* document adapter-first migration path

## [0.104.0](https://github.com/DecapodLabs/decapod/compare/v0.103.0...v0.104.0) - 2026-09-20

### Other

- record validated Jev history task completion
- record published Jev history validation
- record final Jev history validation
- record passing Jev history validation
- record Jev history governance evidence
- refresh managed specs for Jev history
- persist Jev observations in trajectory history

## [0.103.0](https://github.com/DecapodLabs/decapod/compare/v0.102.2...v0.103.0) - 2026-09-20

### Other

- refresh validation receipt
- evaluate Jev trajectory observation
- make docs sync checkout adapter-compatible
- Add optional Jev decision provider seam
- Record governed validation for decision provider
- Record decision-provider governance boundary
- Add optional Jev decision provider seam

## [0.102.2](https://github.com/DecapodLabs/decapod/compare/v0.102.1...v0.102.2) - 2026-09-19

### Other

- refresh Decapod 0.102.1 release pins
- Migrate CI to native Buildkite pipeline-as-code

## [0.102.1](https://github.com/DecapodLabs/decapod/compare/v0.102.0...v0.102.1) - 2026-09-19

### Fixed

- *(ci)* make docs sync checkout adapter-safe
- *(container)* start Podman machines quietly
- *(ci)* make release planning adapter-safe
- *(ci)* restore Buildkite workflow compatibility

### Other

- *(governance)* record Buildkite proof
- *(governance)* bind final validation evidence
- *(governance)* record Buildkite failure issue

## [0.102.0](https://github.com/DecapodLabs/decapod/compare/v0.101.1...v0.102.0) - 2026-09-18

### Other

- Revert durable trajectory archives

## [0.101.1](https://github.com/DecapodLabs/decapod/compare/v0.101.0...v0.101.1) - 2026-09-17

### Fixed

- *(ci)* use explicit release target matrix
- *(ci)* guard release matrix on plan-only runs

### Other

- record final validation for explicit release matrix
- refresh validation proof for release workflow fix

## [0.101.0](https://github.com/DecapodLabs/decapod/compare/v0.100.1...v0.101.0) - 2026-09-17

### Fixed

- refresh specs after dependency remediation
- refresh release surfaces and patch rustls
- address governance and scaffolding issue bundle

### Other

- refresh proof after master rebase
- refresh governed validation receipt
- bind final validation proof

## [0.100.1](https://github.com/DecapodLabs/decapod/compare/v0.100.0...v0.100.1) - 2026-09-16

### Other

- Fix federation policy gate for rebuild and supersede ([#1323](https://github.com/DecapodLabs/decapod/pull/1323))
- Fix federation policy gate for rebuild and supersede ([#1323](https://github.com/DecapodLabs/decapod/pull/1323))

## [0.100.0](https://github.com/DecapodLabs/decapod/compare/v0.99.15...v0.100.0) - 2026-09-12

### Added

- *(storage)* consume Dactyl v0.10 SQLite maintenance contract ([#1321](https://github.com/DecapodLabs/decapod/pull/1321))

## [0.99.15](https://github.com/DecapodLabs/decapod/compare/v0.99.14...v0.99.15) - 2026-09-09

### Fixed

- clarify authored living-spec boundary ([#1319](https://github.com/DecapodLabs/decapod/pull/1319))

## [0.99.14](https://github.com/DecapodLabs/decapod/compare/v0.99.13...v0.99.14) - 2026-09-08

### Fixed

- satisfy strict storage lock lint
- coordinate workspace trajectories and local storage

### Other

- attest final v0.99.13 repository state
- record v0.99.13 validation receipt
- refresh v0.99.13 governed entrypoints
- record trajectory and coordination claims

## [0.99.13](https://github.com/DecapodLabs/decapod/compare/v0.99.12...v0.99.13) - 2026-09-08

### Fixed

- harden governance compatibility paths

### Other

- record governed validation evidence

## [0.99.12](https://github.com/DecapodLabs/decapod/compare/v0.99.11...v0.99.12) - 2026-09-05

### Fixed

- reconcile orphan audit entries and preserve authored spec prose

### Other

- autogenerate/sync command contracts
- record passing governed validation
- refresh governed publication artifacts

## [0.99.11](https://github.com/DecapodLabs/decapod/compare/v0.99.10...v0.99.11) - 2026-09-04

### Fixed

- fix deterministic specs and repomap traversal

### Other

- record validation proof for projection fixes
- govern deterministic projection fixes

## [0.99.10](https://github.com/DecapodLabs/decapod/compare/v0.99.9...v0.99.10) - 2026-09-03

### Fixed

- make config spec hashing portable
- hash declared config deterministically
- recognize compact todo worktree scopes
- stabilize worktree control plane and validation

### Other

- record final validation proof
- validate the checked-out decapod binary
- bind validation receipt to final tip
- refresh release projections and validation proof
- record validation proof for issues 1294-1300
- bind governance artifacts to issues 1294-1300

## [0.99.9](https://github.com/DecapodLabs/decapod/compare/v0.99.8...v0.99.9) - 2026-09-01

### Fixed

- report current workspace during prune
- report current workspace during prune

### Other

- align governance projections with master

## [0.99.8](https://github.com/DecapodLabs/decapod/compare/v0.99.7...v0.99.8) - 2026-09-01

### Fixed

- bound stale workspace validation

### Other

- record validation evidence

## [0.99.7](https://github.com/DecapodLabs/decapod/compare/v0.99.6...v0.99.7) - 2026-08-28

### Fixed

- normalize canonical event sequences deterministically

### Other

- record 0.99.6 container validation
- refresh Decapod 0.99.6 projections
- record governed validation
- resolve validation publication scope

## [0.99.6](https://github.com/DecapodLabs/decapod/compare/v0.99.5...v0.99.6) - 2026-08-28

### Other

- record PR 1274 validation blocker
- Merge origin/master into PR #1274 branch

## [0.99.5](https://github.com/DecapodLabs/decapod/compare/v0.99.4...v0.99.5) - 2026-08-27

### Fixed

- bound event migration and validation replay

### Other

- record governed validation

## [0.99.4](https://github.com/DecapodLabs/decapod/compare/v0.99.3...v0.99.4) - 2026-08-13

### Added

- *(cloud)* resolve dactyl through ambient runtime values
- *(cloud)* route todo get and release through dactyl
- *(cloud)* make dactyl todo transitions event-atomic
- *(storage)* expose keyed todo reads and release transition

### Fixed

- *(cloud)* keep ambient route cleanup warning-free
- *(ci)* skip release spec inspection and repair master gates

### Other

- autogenerate/sync command contracts
- *(governance)* bind final container validation
- *(governance)* refresh ambient routing validation receipt
- *(cloud)* specify ambient dactyl routing contract
- *(governance)* bind cloud proof and validation receipt
- *(governance)* document dactyl 0.9 and release gates
- *(local)* tolerate missing host sqlite in broad init suite
- *(storage)* lock dactyl-db v0.9.0
- *(storage)* upgrade dactyl-db to v0.9.0

## [0.99.3](https://github.com/DecapodLabs/decapod/compare/v0.99.2...v0.99.3) - 2026-08-13

### Added

- integrate backend cloud through Dactyl ([#1272](https://github.com/DecapodLabs/decapod/pull/1272))

## [0.99.2](https://github.com/DecapodLabs/decapod/compare/v0.99.1...v0.99.2) - 2026-08-13

### Other

- Multi-arch Docker Image
- Update claims.json for Issue 1269
- Update governance artifacts
- Publish multi-arch Docker image for Apple Silicon

## [0.99.1](https://github.com/DecapodLabs/decapod/compare/v0.99.0...v0.99.1) - 2026-08-13

### Added

- preflight native sqlite for local dactyl

### Other

- record container validation proof
- record governed validation receipt

## [0.99.0](https://github.com/DecapodLabs/decapod/compare/v0.98.3...v0.99.0) - 2026-08-13

### Added

- *(storage)* integrate dactyl v0.8.2 local persistence

### Fixed

- *(storage)* keep read-only todo paths non-mutating

### Other

- *(governance)* bind final validation receipt
- *(governance)* record dactyl v0.8.2 proof

## [0.98.3](https://github.com/DecapodLabs/decapod/compare/v0.98.2...v0.98.3) - 2026-08-12

### Fixed

- *(verify)* resolve --artifact against the claim workspace
- *(validate)* write validation.json without skip-git-gates
- *(container)* snapshot clones from origin/base and copy remotes
- *(workspace)* publish local-clones via the parent GitHub remote

### Other

- *(governance)* rebind receipt after rustfmt
- rustfmt validate, container, and verify #1260 surfaces
- *(governance)* record validation receipt for #1259
- *(specs)* author #1259 publication and local-clone custody
- record the 0.98.2 first-PR publication sequence

### Fixed

- write validation receipts without `DECAPOD_VALIDATE_SKIP_GIT_GATES` and stop the receipt rewrite chase
- publish local-clone workspaces through the parent GitHub remote
- snapshot workspaces from the fetched remote base tip
- bind `todo done` and `--artifact` to the host store and workspace worktree

## [0.98.2](https://github.com/DecapodLabs/decapod/compare/v0.98.1...v0.98.2) - 2026-08-12

### Fixed

- keep managed spec projections inside the claimed workspace
- *(workspace)* fail closed on protected-root spec projection writes

### Other

- *(governance)* keep publication-bundle receipt current
- *(governance)* rebind receipt to the post-validate tip
- *(governance)* record validation receipt for #1255
- *(governance)* bind plan, claims, and trajectory to #1255
- *(specs)* author workspace-owned projection custody
- record workspace ownership for living-spec projections
- prove spec projections stay off dirty main/master roots

## [0.98.1](https://github.com/DecapodLabs/decapod/compare/v0.98.0...v0.98.1) - 2026-08-12

### Fixed

- keep bootstrap diagnostics independent of migration state

### Other

- record emergency bootstrap proof
- bind emergency proof plan

## [0.98.0](https://github.com/DecapodLabs/decapod/compare/v0.97.0...v0.98.0) - 2026-08-11

### Added

- bind backend routes and durable sessions

### Fixed

- make local coordination mutations atomic

### Other

- run Nix builds only after release merges
- record session validation proof
- define cloud atomicity handoff
- bind validation receipt to final tip
- record successful v0.97 validation
- record governed local persistence boundary
- target unified lcm event stream
- automated container updates

## [0.97.0](https://github.com/DecapodLabs/decapod/compare/v0.96.21...v0.97.0) - 2026-08-11

### Added

- harden shared task and event mutations

### Fixed

- satisfy clippy in todo output merge

### Other

- refresh specs after clippy fix
- refresh validation receipt before publication
- bind final validation to published wave
- record governed validation receipt
- bind architecture wave governance artifacts
- refresh governed spec attestations

## [0.96.21](https://github.com/DecapodLabs/decapod/compare/v0.96.20...v0.96.21) - 2026-08-11

### Fixed

- *(validate)* require full release-bound refresh on version advance

### Other

- rustfmt release_workflow_policy tests
- *(governance)* final trajectory/validation tip refresh
- *(governance)* refresh validation receipt for PR tip
- *(governance)* update claims, plan, trajectory for PR tip
- #1065 coherent governance bundle and pin flywheel
- remove Release Artifact Sync; pins advance only on user PRs

## [0.96.20](https://github.com/DecapodLabs/decapod/compare/v0.96.19...v0.96.20) - 2026-08-11

### Other

- sync release-bound entrypoints and living specs

## [0.96.19](https://github.com/DecapodLabs/decapod/compare/v0.96.18...v0.96.19) - 2026-08-11

### Fixed

- *(managed)* rewrite Dockerfile.decapod to canonical 0.96.18 profile

### Other

- position Decapod as bounded, provable, shippable work

## [0.96.18](https://github.com/DecapodLabs/decapod/compare/v0.96.17...v0.96.18) - 2026-08-11

### Fixed

- *(ci)* tree-local monorepo validate; update claims/plan for #1234
- *(validate)* three-tier PR contract on #1233 currency base

### Other

- refresh validation receipt after CI fixes
- bind validation receipt after rebase
- refresh pins/specs after rebase onto v0.96.17 master
- refresh governance and specs after three-tier validate

## [0.96.17](https://github.com/DecapodLabs/decapod/compare/v0.96.16...v0.96.17) - 2026-08-11

### Fixed

- *(ci)* restore release-bound sync so release-plz PRs pass validation

### Other

- refresh governance receipt after release-sync fix

## [0.96.16](https://github.com/DecapodLabs/decapod/compare/v0.96.15...v0.96.16) - 2026-08-11

### Fixed

- *(validate)* honest currency predicate and hard #1232 boundary tests
- *(ci)* heal entrypoint pins and satisfy clippy/fmt for #1233
- *(validate)* publication-bundle currency instead of per-commit churn ([#1232](https://github.com/DecapodLabs/decapod/pull/1232))
- *(validate)* prove publication-bundle currency instead of per-commit churn

### Other

- refresh specs and validation receipt after review fixes
- rebind validation receipt
- refresh validation receipt after entrypoint heal
- sync governance receipt before publish
- sync post-validate governance cookie
- bind latest validation receipt to trajectory
- refresh validation receipt and specs after currency-gate validate
- automated container updates

## [0.96.15](https://github.com/DecapodLabs/decapod/compare/v0.96.14...v0.96.15) - 2026-08-07

### Fixed

- preserve stale spec metadata during recovery
- preserve generated manifest bytes
- match published validator spec manifest
- align release-bound validation projections
- pass governed validation and clippy
- complete governed migration refresh bundle
- deepen specs and govern migrations

## [0.96.14](https://github.com/DecapodLabs/decapod/compare/v0.96.13...v0.96.14) - 2026-08-06

### Other

- run pull request checks from manual dispatch
- *(governance)* refresh specs after CI trigger update
- document pull request check trigger
- *(governance)* record final storage seam validation
- *(storage)* prepare dactyl migration seams

## [0.96.13](https://github.com/DecapodLabs/decapod/compare/v0.96.12...v0.96.13) - 2026-08-06

### Other

- include claims governance artifact
- speed project validation installs

## [0.96.12](https://github.com/DecapodLabs/decapod/compare/v0.96.11...v0.96.12) - 2026-08-06

### Other

- Revise README structure and content

## [0.96.11](https://github.com/DecapodLabs/decapod/compare/v0.96.10...v0.96.11) - 2026-08-06

### Fixed

- keep release merges outside validation

## [0.96.10](https://github.com/DecapodLabs/decapod/compare/v0.96.9...v0.96.10) - 2026-08-06

### Other

- sync release-bound entrypoints and living specs

## [0.96.9](https://github.com/DecapodLabs/decapod/compare/v0.96.8...v0.96.9) - 2026-08-06

### Fixed

- keep workspace publication artifacts current

## [0.96.8](https://github.com/DecapodLabs/decapod/compare/v0.96.7...v0.96.8) - 2026-08-06

### Other

- sync release-bound entrypoints and living specs

## [0.96.7](https://github.com/DecapodLabs/decapod/compare/v0.96.6...v0.96.7) - 2026-08-06

### Fixed

- satisfy clippy in promotion diagnostics
- make workspace promotion fast-forward only
- make stale-spec recovery actionable

## [0.96.6](https://github.com/DecapodLabs/decapod/compare/v0.96.5...v0.96.6) - 2026-08-06

### Other

- sync release-bound entrypoints and living specs
- Add Quick start section to README

## [0.96.5](https://github.com/DecapodLabs/decapod/compare/v0.96.4...v0.96.5) - 2026-08-06

### Other

- refresh validation receipt after claims review
- record positioning claims review
- refresh validation receipt
- record validation evidence
- define Decapod's reliability layer

## [0.96.4](https://github.com/DecapodLabs/decapod/compare/v0.96.3...v0.96.4) - 2026-08-04

### Fixed

- *(governance)* repair trajectory and validation receipts for PR #1195
- *(ci)* skip post-merge fingerprint gates; heal via PR under ruleset

### Other

- refresh 0.96.3 entrypoint fingerprints, Dockerfile pin, and specs

## [0.96.3](https://github.com/DecapodLabs/decapod/compare/v0.96.2...v0.96.3) - 2026-08-04

### Fixed

- *(ci)* stop post-release entrypoint/spec drift on master

### Other

- rustfmt release_workflow_policy tests

### Fixed

- *(ci)* stop post-release entrypoint/spec drift failures on master (regression since #1170 / v0.95.4): sync release-bound pins in the release-plz job, heal master on push, and avoid re-init inventing drift

## [0.96.2](https://github.com/DecapodLabs/decapod/compare/v0.96.1...v0.96.2) - 2026-08-04

### Fixed

- *(nix)* prove Darwin packaging and guard Rust overlay drift

### Other

- *(nix)* move packaging notes off README; refresh validation receipt

### Fixed

- *(nix)* remove Darwin `-fuse-ld=/usr/bin/ld` host path so Cargo and Nix share the Apple system linker ([#1171](https://github.com/DecapodLabs/decapod/issues/1171))

### Added

- *(nix)* native Darwin (`aarch64-darwin`) CI packaging proof alongside Linux; focused `checks.rust-toolchain` for locked rust-overlay lockstep ([#1171](https://github.com/DecapodLabs/decapod/issues/1171), [#1172](https://github.com/DecapodLabs/decapod/issues/1172))

## [0.96.1](https://github.com/DecapodLabs/decapod/compare/v0.96.0...v0.96.1) - 2026-08-03

### Fixed

- *(ci)* commit clean-tree ARCHITECTURE template_hash
- *(ci)* rustfmt entrypoint heal path and harden release artifact sync
- *(release)* stop post-release entrypoint/spec drift failures

### Other

- record validation proof after release-sync harden
- sync validation receipt after 0.96.0 artifact refresh
- integrate master v0.96.0 into material living-specs PR

### Added

- *(validate)* require material living-spec rewrites beyond fingerprint/attestation refresh on feature PRs ([#1183](https://github.com/DecapodLabs/decapod/issues/1183))

### Fixed

- *(release)* heal stale release-bound entrypoint pins after version bumps and stop CI `init --force` from inventing living-spec drift; sync release-labeled PRs automatically

## [0.96.0](https://github.com/DecapodLabs/decapod/compare/v0.95.5...v0.96.0) - 2026-08-03

### Added

- implement override splicing and fix dry_run issues

### Other

- add claims and plan governance artifacts for PR #1182
- commit verified trajectory and validation receipt
- commit validation receipt and trajectory for rebased commit
- refresh entrypoints to v0.95.5
- format core_tests and commit validation receipt
- format files and refresh specs

## [0.95.5](https://github.com/DecapodLabs/decapod/compare/v0.95.4...v0.95.5) - 2026-08-03

### Fixed

- *(federation)* lossless rebuild + retire residual JSONL into decapod.db ([#1181](https://github.com/DecapodLabs/decapod/pull/1181))

## [0.95.4](https://github.com/DecapodLabs/decapod/compare/v0.95.3...v0.95.4) - 2026-08-03

### Fixed

- *(ci)* check for spec and entrypoint drift after validation ([#1170](https://github.com/DecapodLabs/decapod/pull/1170))

## [0.95.3](https://github.com/DecapodLabs/decapod/compare/v0.95.2...v0.95.3) - 2026-08-03

### Added

- *(nix)* expose flake.nix on master with packages.default ([#1157](https://github.com/DecapodLabs/decapod/pull/1157)) ([#1169](https://github.com/DecapodLabs/decapod/pull/1169))

## [0.95.2](https://github.com/DecapodLabs/decapod/compare/v0.95.1...v0.95.2) - 2026-08-03

### Added

- surface project tooling standard across CONTRIBUTING.md + docs/agent (refs #1157)

### Other

- refresh managed specs after merge with master
- resolve conflicts with master for PR #1162
- rebump entrypoint fingerprints + Dockerfile ARG to v0.95.1

## [0.95.1](https://github.com/DecapodLabs/decapod/compare/v0.95.0...v0.95.1) - 2026-08-03

### Fixed

- *(ci)* resolve PR #1160 clippy and governance artifact gates
- *(proof)* bind project proof commands to a single authority

### Other

- refresh 0.95.0 entrypoint fingerprints, Dockerfile pin, and specs

## [0.95.0](https://github.com/DecapodLabs/decapod/compare/v0.94.1...v0.95.0) - 2026-08-02

### Added

- Houseboat wave 4 lease-aware handoff + entrypoint/Dockerfile integrity (#852 #1154)
- *(validate)* enforce entrypoint and Dockerfile release pins ([#1154](https://github.com/DecapodLabs/decapod/pull/1154))
- *(houseboat)* make todo handoff lease-aware
- *(houseboat)* add pure handoff lease-transfer helpers

### Other

- recapture verification baselines with source-built validate
- recapture verification baselines for stuck done todos
- bind houseboat wave 4 governance plan and receipts
- regenerate v0.94.1 entrypoints, Dockerfile, and specs

### Added

- lease-aware todo handoff with generation advance, intent preservation, and dependency gates (#852)
- validate managed Dockerfile release pin against the evaluating Decapod version (#1154)

### Fixed

- derive entrypoint release fingerprints from the evaluating binary so version bumps no longer require hand-maintained SHA tables (#1154)
- regenerate governed entrypoints and managed Dockerfile headers for v0.94.1

## [0.94.1](https://github.com/DecapodLabs/decapod/compare/v0.94.0...v0.94.1) - 2026-08-02

### Fixed

- avoid deprecated schema constants in core tests
- resolve PR #1152 CI failures for schema fold
- restore valid claims ledger shape for CI validate

### Other

- raise mermaid diagram contrast in README
- polish README badges and opening sections
- bind governance artifacts for schema consolidation PR
- consolidate SQLite schema (#1126–#1131)

## [0.94.0](https://github.com/DecapodLabs/decapod/compare/v0.93.0...v0.94.0) - 2026-08-02

### Fixed

- satisfy fmt and refresh PR governance artifacts
- address validation vocabulary, workspace contracts, JSONL seal, and source/test boundary

### Other

- enforce src may only reference unit tests under tests/unit
- refresh managed specs fingerprints and bump Dockerfile to 0.93.0
- autogenerate/sync command contracts
- place fleet coherence after Quick Start and tighten prose
- promote fleet coherence and research foundation in README

## [0.93.0](https://github.com/DecapodLabs/decapod/compare/v0.92.0...v0.93.0) - 2026-08-02

### Fixed

- preserve governance authority and canonical evidence

### Fixed

- scaffold each repository override subsection as a fenced documentation body, preserve legacy body bytes during upgrade, fail closed on ambiguous non-empty authority, and expose derived authority provenance in resolved context
- remove unconditional spec-drift warnings so healthy repositories can report `warn=0`
- migrate validation, health, heartbeat, co-player policy, broker replay, and flight-recorder event reads to canonical SQLite with autonomous idempotent legacy import
- use durable consolidation proof to retire imported JSONL and copy forward then remove legacy SQLite stores recreated by older binaries, avoiding an unbounded backup/import loop

## [0.92.0](https://github.com/DecapodLabs/decapod/compare/v0.91.0...v0.92.0) - 2026-08-01

### Added

- gate Houseboat leases on proof-ready dependencies (#852/#857/#860)

### Other

- complete Houseboat governance bundle
- record Houseboat validation receipt

## [0.91.0](https://github.com/DecapodLabs/decapod/compare/v0.90.0...v0.91.0) - 2026-08-01

### Added

- houseboat wave 2 lease-graph stratum (#852/#857/#860) ([#1136](https://github.com/DecapodLabs/decapod/pull/1136))

## [0.90.0](https://github.com/DecapodLabs/decapod/compare/v0.89.4...v0.90.0) - 2026-08-01

### Added

- add lease-aware multi-agent fleet coordination

### Fixed

- resolve PR #1133 clippy and governance artifact gates

### Other

- regenerate entrypoint fingerprints and specs for 0.89.4
- refresh validation receipt for houseboat fleet PR

## [0.89.4](https://github.com/DecapodLabs/decapod/compare/v0.89.3...v0.89.4) - 2026-07-31

### Fixed

- harden single datastore migration and recovery

### Other

- refresh governance proof artifacts

## [0.89.3](https://github.com/DecapodLabs/decapod/compare/v0.89.2...v0.89.3) - 2026-07-31

### Fixed

- catch up receipt freshness on v0.89.2

### Other

- record PR #1109 claims custody

## [0.89.2](https://github.com/DecapodLabs/decapod/compare/v0.89.1...v0.89.2) - 2026-07-31

### Added

- consolidate local event streams into decapod.db
- consolidate local state into one SQLite datastore

### Fixed

- migrate legacy event tables by shared columns

### Other

- refresh governed artifacts for datastore PR

## [0.89.1](https://github.com/DecapodLabs/decapod/compare/v0.89.0...v0.89.1) - 2026-07-31

### Added

- make Propodus init the canonical cloud setup

### Other

- finalize Propodus governance evidence
- record Propodus lifecycle claim
- record Propodus lifecycle validation

## [0.89.0](https://github.com/DecapodLabs/decapod/compare/v0.88.0...v0.89.0) - 2026-07-31

### Fixed

- fix Propodus client repository binding

### Other

- record Propodus integration governance note
- record Propodus verification evidence
- record successful Decapod validation
- refresh governed validation artifacts

## [0.88.0](https://github.com/DecapodLabs/decapod/compare/v0.87.0...v0.88.0) - 2026-07-28

### Added

- govern claims artifact updates
- add Hermes governance readiness substrate

### Fixed

- align dirty classes with Decapod runtime state
- keep artifact inventory lint clean

### Other

- record Hermes validation evidence
- refresh governance projections for Hermes substrate
- using local for necessary work

## [0.87.0](https://github.com/DecapodLabs/decapod/compare/v0.86.2...v0.87.0) - 2026-07-28

### Fixed

- make backend cloud session acquisition seamless

## [0.86.2](https://github.com/DecapodLabs/decapod/compare/v0.86.1...v0.86.2) - 2026-07-28

### Other

- Refactor Mermaid diagram for clarity and structure

## [0.86.1](https://github.com/DecapodLabs/decapod/compare/v0.86.0...v0.86.1) - 2026-07-28

### Other

- Fix governance artifacts: trajectory hash, validation receipt hash, sync with origin/master schema
- Fix trajectory and validation artifact hashes for CI
- Remove destination field from trajectory.json and update validation artifact hashes
- Update governance files for Issue #1050: fix trajectory and validation artifacts
- Update plan.json
- Update governance files for Issue #1050: claims, plan, trajectory, validation
- Update plan.json
- Update governance artifacts per Issue #1050 and PR #1081: plan.json title, intent, todo_ids, proof_hooks updated; claims.json authority.updated_at set to today
- Update governance artifacts with substantive changes: claims.json purpose now references 'governance kernel'; plan.json updated_at set to proper ISO timestamp
- Update plan.json
- Update governance files to reflect governance kernel positioning per Issue #1050 and PR #1081 (fix updated_at to string)
- Update governance files to reflect governance kernel positioning per Issue #1050 and PR #1081
- Ensure plan.json ends with newline
- Ensure claims.json ends with newline
- regenerate governance artifacts and spec files for PR #1081
- refresh specs and agent entrypoints from workspace unknown-todo-01kyj6-agent-unknown-code_01kyj63vg7abpjva
- refresh governance artifacts: claims, plan, trajectory, validation
- Update README.md
- final fixes for PR #1051
- final review fixes
- fix review blockers for PR #1051
- beautify Mermaid diagram with subgraphs and horizontal layout
- rename Governance Kernel node to Decapod in Mermaid diagram
- remove AI slop patterns from README
- complete README uplift per Issue #1050
- update install command to cargo binstall per Issue #1050

## [0.86.0](https://github.com/DecapodLabs/decapod/compare/v0.85.0...v0.86.0) - 2026-07-27

### Added

- add automatic cloud login bootstrap

### Fixed

- align release entrypoint manifest

### Other

- record final validation proof
- refresh specs for validation auth harness
- mock cloud auth in validation harness
- record cloud auth validation proof
- refresh specs and governance for cloud auth

## [0.85.0](https://github.com/DecapodLabs/decapod/compare/v0.84.0...v0.85.0) - 2026-07-26

### Added

- activate Propodus cloud todo cutover

### Other

- preserve stable validation job id
- refresh validation after ci fanout
- fan out validation from shared build
- validate with the branch decapod binary
- refresh post-push validation receipt
- autogenerate/sync command contracts
- record cloud cutover validation
- make cloud backend binary-owned
- make backend the sole config selector
- record v0.84.0 validation proof
- refresh cloud cutover claims

## [0.84.0](https://github.com/DecapodLabs/decapod/compare/v0.83.2...v0.84.0) - 2026-07-26

### Other

- Record final publication evidence
- Record container validation proof
- Record v0.83.2 onboarding proof boundary
- Record PR publication
- Record publish validation attempt
- Record container validation proof
- Advance cloud onboarding contract toward Propodus dogfood

## [0.83.2](https://github.com/DecapodLabs/decapod/compare/v0.83.1...v0.83.2) - 2026-07-26

### Added

- align cloud backend contract with onboarding handoff

### Other

- record container-mode validation proof
- record backend alignment claim context
- close backend alignment phase
- record validation proof
- refresh living specs manifest
- refresh release integrity after backend alignment

## [0.83.1](https://github.com/DecapodLabs/decapod/compare/v0.83.0...v0.83.1) - 2026-07-26

### Added

- activate verified Propodus cloud todo routing
- start propodus wave two proof boundary

### Other

- Record Propodus review validation proof
- Refresh specs after Propodus review closure
- Document Propodus dogfood delivery boundary
- Test cloud CLI preflight and Propodus dogfood
- Align cloud todo boundary with Propodus contract
- record final governed validation
- close governed Propodus alignment phase
- record Propodus alignment proof trajectory
- record governed Propodus alignment phase
- refresh generated Propodus specs
- document Propodus cloud identity and live proof
- prove cloud command and repository dogfood boundaries
- align Propodus proof with dogfood auth contract
- record wave two governed proof

## [0.83.0](https://github.com/DecapodLabs/decapod/compare/v0.82.1...v0.83.0) - 2026-07-25

### Added

- make governance proof artifacts explicit
- add governed Propodus todo client boundary

### Fixed

- include proof template in Bazel build

### Other

- record container validation proof
- record final phase validation
- align governance fixture expectations

## [0.82.1](https://github.com/DecapodLabs/decapod/compare/v0.82.0...v0.82.1) - 2026-07-24

### Fixed

- rename managed workspace Dockerfile for decapod

### Other

- refresh final validation receipts
- record verified governance bundle proof
- enforce complete PR governance artifact bundle
- record issue 1019 validation receipts
- refresh managed spec attestation

## [0.82.0](https://github.com/DecapodLabs/decapod/compare/v0.81.1...v0.82.0) - 2026-07-24

### Fixed

- retire generated state path in favor of managed
- validate publication from active worktree
- govern plan and managed workspace publication
- surface governed plans during inference

### Other

- bind final managed-path validation proof
- refresh managed specs manifest
- refresh managed spec attestations
- bind issue 1003 proof artifacts
- align governed metadata with v0.81.1

## [0.81.1](https://github.com/DecapodLabs/decapod/compare/v0.81.0...v0.81.1) - 2026-07-24

### Fixed

- use native glob in Bazel build macro
- preserve Bazel module root contract and record build claim

### Other

- bind validation receipt to final commit
- align release policy with Bazel native glob
- record claims and v0.81 validation evidence
- refresh v0.81 build layout proof
- centralize build configuration under .config

## [0.81.0](https://github.com/DecapodLabs/decapod/compare/v0.80.4...v0.81.0) - 2026-07-24

### Fixed

- replay recovered verification events
- recover batch proof backlog deterministically

### Other

- record proof recovery governance
- refresh governed specs for validation changes
- record issue 998 validation evidence
- refresh governed release artifacts
- move Rust tests out of src for smaller releases

## [0.80.4](https://github.com/DecapodLabs/decapod/compare/v0.80.3...v0.80.4) - 2026-07-24

### Other

- Record hosted verification and proof blocker
- Fix cargo-deny config invocation
- Record consolidation validation evidence
- Consolidate repository assets and governance schemas

## [0.80.3](https://github.com/DecapodLabs/decapod/compare/v0.80.2...v0.80.3) - 2026-07-24

### Fixed

- satisfy selective test clippy checks

### Other

- refresh generated specs
- fold selective tests into qa

## [0.80.2](https://github.com/DecapodLabs/decapod/compare/v0.80.1...v0.80.2) - 2026-07-23

### Fixed

- align release-bound artifacts with v0.80.1

### Other

- refresh specs attestation timestamp
- refresh generated spec attestation
- nest Rust runtime under src/decapod

## [0.80.1](https://github.com/DecapodLabs/decapod/compare/v0.80.0...v0.80.1) - 2026-07-23

### Fixed

- scope validation temp artifacts to todo tasks ([#999](https://github.com/DecapodLabs/decapod/pull/999))

## [0.80.0](https://github.com/DecapodLabs/decapod/compare/v0.79.1...v0.80.0) - 2026-07-23

### Fixed

- make validation parallel and agent-readable

### Other

- bind validation proof to final commit
- record validation proof for 986 987

## [0.79.1](https://github.com/DecapodLabs/decapod/compare/v0.79.0...v0.79.1) - 2026-07-23

### Fixed

- include claims schema in Bazel build
- require validation proof artifacts
- require validation proof artifacts

### Other

- govern research claims as JSON

## [0.79.0](https://github.com/DecapodLabs/decapod/compare/v0.78.0...v0.79.0) - 2026-07-23

### Added

- add durable intent custody model

### Other

- keep intent custody in root crate

## [0.78.0](https://github.com/DecapodLabs/decapod/compare/v0.77.0...v0.78.0) - 2026-07-22

### Added

- capture governed loop trajectories

### Fixed

- satisfy trajectory clippy checks

### Other

- validate the checked-out decapod binary
- align decapod 0.77 governance metadata

## [0.77.0](https://github.com/DecapodLabs/decapod/compare/v0.76.0...v0.77.0) - 2026-07-22

### Added

- project todos as governed work claims ([#983](https://github.com/DecapodLabs/decapod/pull/983))

## [0.76.0](https://github.com/DecapodLabs/decapod/compare/v0.75.0...v0.76.0) - 2026-07-22

### Added

- consolidate governed runtime receipts

## [0.75.0](https://github.com/DecapodLabs/decapod/compare/v0.74.0...v0.75.0) - 2026-07-22

### Added

- advance houseboat drift governance

## [0.74.0](https://github.com/DecapodLabs/decapod/compare/v0.73.3...v0.74.0) - 2026-07-22

### Added

- expose governed trajectory motion status

### Other

- refresh governed entrypoint fingerprints

## [0.73.3](https://github.com/DecapodLabs/decapod/compare/v0.73.2...v0.73.3) - 2026-07-22

### Fixed

- initialize git by default during init

## [0.73.2](https://github.com/DecapodLabs/decapod/compare/v0.73.1...v0.73.2) - 2026-07-22

### Fixed

- make houseboat workspace cleanup recoverable

## [0.73.1](https://github.com/DecapodLabs/decapod/compare/v0.73.0...v0.73.1) - 2026-07-22

### Added

- add run trajectory proof artifacts

## [0.73.0](https://github.com/DecapodLabs/decapod/compare/v0.72.17...v0.73.0) - 2026-07-21

### Added

- complete guided init governance configuration

### Fixed

- surface tracked decapod runtime files

### Other

- refresh v0.72.17 release fingerprints
- autogenerate/sync command contracts

## [0.72.17](https://github.com/DecapodLabs/decapod/compare/v0.72.16...v0.72.17) - 2026-07-21

### Other

- refresh governed validation artifacts
- clarify idiomatic error handling and CLI failures

## [0.72.16](https://github.com/DecapodLabs/decapod/compare/v0.72.15...v0.72.16) - 2026-07-21

### Fixed

- fall back when machine session storage is unavailable

### Other

- allow container boundary doctrine

## [0.72.15](https://github.com/DecapodLabs/decapod/compare/v0.72.14...v0.72.15) - 2026-07-21

### Fixed

- satisfy clippy test module ordering
- enforce application Dockerfile boundaries

### Other

- refresh v0.72.14 entrypoint fingerprints

## [0.72.14](https://github.com/DecapodLabs/decapod/compare/v0.72.13...v0.72.14) - 2026-07-21

### Fixed

- protect the actual validation cwd during pruning
- preserve authored specs while refreshing inputs
- reconcile capability markers during force scaffold
- preserve active worktree during validation cleanup
- complete PR 940 issue follow-up

### Other

- narrow disabled container sequence assertion

## [0.72.13](https://github.com/DecapodLabs/decapod/compare/v0.72.12...v0.72.13) - 2026-07-21

### Added

- apply envelope adherence to interface nodes
- enforce v2 interfaces constitution doctrine

### Other

- keep interface constitution version neutral
- refresh v0.72.12 governance fingerprints
- design aggressive interfaces v2 contract

## [0.72.12](https://github.com/DecapodLabs/decapod/compare/v0.72.11...v0.72.12) - 2026-07-21

### Added

- uplift constitution research doctrine

### Other

- refresh v0.72.11 entrypoint fingerprints

## [0.72.11](https://github.com/DecapodLabs/decapod/compare/v0.72.10...v0.72.11) - 2026-07-21

### Added

- uplift constitution documentation doctrine

### Other

- format constitution doctrine assertions
- align governed release metadata with v0.72.10

## [0.72.10](https://github.com/DecapodLabs/decapod/compare/v0.72.9...v0.72.10) - 2026-07-21

### Fixed

- prune stale Decapod image versions
- add stale workspaces cleanup gate during validation

### Other

- Use GHCR version authority for workspace images
- Reclaim stale Decapod container images and layers
- Refresh Decapod 0.72.9 release metadata
- Pin workspace image tags to release versions

## [0.72.9](https://github.com/DecapodLabs/decapod/compare/v0.72.8...v0.72.9) - 2026-07-21

### Other

- Uplift specification constitution doctrine

## [0.72.8](https://github.com/DecapodLabs/decapod/compare/v0.72.7...v0.72.8) - 2026-07-21

### Other

- Uplift plugin subsystem constitution doctrine

## [0.72.7](https://github.com/DecapodLabs/decapod/compare/v0.72.6...v0.72.7) - 2026-07-21

### Other

- Uplift metadata constitution doctrine

## [0.72.6](https://github.com/DecapodLabs/decapod/compare/v0.72.5...v0.72.6) - 2026-07-21

### Fixed

- make decapod init robust and resolve test suite failures

## [0.72.5](https://github.com/DecapodLabs/decapod/compare/v0.72.4...v0.72.5) - 2026-07-21

### Other

- Fix specs refresh test fixture
- Uplift data constitution doctrine

## [0.72.4](https://github.com/DecapodLabs/decapod/compare/v0.72.3...v0.72.4) - 2026-07-20

### Other

- Keep all interface decision labels schema-safe
- Keep constitution decision labels within schema bounds
- Uplift interface doctrine and release version tests

## [0.72.3](https://github.com/DecapodLabs/decapod/compare/v0.72.2...v0.72.3) - 2026-07-20

### Fixed

- derive Bazel package version from Cargo

### Other

- refresh v0.72.2 release metadata

## [0.72.2](https://github.com/DecapodLabs/decapod/compare/v0.72.1...v0.72.2) - 2026-07-20

### Fixed

- make decapod init bulletproof (issues #928, #930)
- make decapod init bulletproof (issues #928, #930)

## [0.72.1](https://github.com/DecapodLabs/decapod/compare/v0.72.0...v0.72.1) - 2026-07-20

### Other

- align living specs with v0.72.0 transport contracts

## [0.72.0](https://github.com/DecapodLabs/decapod/compare/v0.71.5...v0.72.0) - 2026-07-20

### Added

- complete identity provenance and HTTP transport issues

## [0.71.5](https://github.com/DecapodLabs/decapod/compare/v0.71.4...v0.71.5) - 2026-07-20

### Fixed

- enforce configured identity trust roots ([#876](https://github.com/DecapodLabs/decapod/pull/876))

## [0.71.4](https://github.com/DecapodLabs/decapod/compare/v0.71.3...v0.71.4) - 2026-07-18

### Fixed

- restore architect-grade compliance guidance

### Other

- refresh generated validation artifacts

## [0.71.3](https://github.com/DecapodLabs/decapod/compare/v0.71.2...v0.71.3) - 2026-07-17

### Security

- enforce claim-specific identity verification

## [0.71.2](https://github.com/DecapodLabs/decapod/compare/v0.71.1...v0.71.2) - 2026-07-17

### Fixed

- compute entrypoint hashes for the running release
- build source binary in validation workflow
- refresh entrypoint fingerprints for v0.71.1
- restore capability and worktree validation contracts

## [0.71.1](https://github.com/DecapodLabs/decapod/compare/v0.71.0...v0.71.1) - 2026-07-17

### Added

- add pre-inference prompt evaluation gate

### Other

- autogenerate/sync command contracts

## [0.71.0](https://github.com/DecapodLabs/decapod/compare/v0.70.0...v0.71.0) - 2026-07-17

### Fixed

- enforce per-file release entrypoint fingerprints

## [0.70.0](https://github.com/DecapodLabs/decapod/compare/v0.69.1...v0.70.0) - 2026-07-17

### Added

- bind generated entrypoints to binary release identity ([#911](https://github.com/DecapodLabs/decapod/pull/911))

## [0.69.1](https://github.com/DecapodLabs/decapod/compare/v0.69.0...v0.69.1) - 2026-07-16

### Other

- add governed activation conformance fixture ([#908](https://github.com/DecapodLabs/decapod/pull/908))

## [0.69.0](https://github.com/DecapodLabs/decapod/compare/v0.68.0...v0.69.0) - 2026-07-16

### Added

- add portable completion evidence custody ([#906](https://github.com/DecapodLabs/decapod/pull/906))

## [0.68.0](https://github.com/DecapodLabs/decapod/compare/v0.67.0...v0.68.0) - 2026-07-16

### Added

- add reproducible completion evidence verification ([#904](https://github.com/DecapodLabs/decapod/pull/904))

## [0.67.0](https://github.com/DecapodLabs/decapod/compare/v0.66.10...v0.67.0) - 2026-07-15

### Fixed

- make validation recovery and publication base-safe ([#902](https://github.com/DecapodLabs/decapod/pull/902))

## [0.66.10](https://github.com/DecapodLabs/decapod/compare/v0.66.9...v0.66.10) - 2026-07-15

### Added

- support declared_capabilities in decapod init ([#900](https://github.com/DecapodLabs/decapod/pull/900))

## [0.66.9](https://github.com/DecapodLabs/decapod/compare/v0.66.8...v0.66.9) - 2026-07-15

### Fixed

- detect and honor repository base branch ([#898](https://github.com/DecapodLabs/decapod/pull/898))

## [0.66.8](https://github.com/DecapodLabs/decapod/compare/v0.66.7...v0.66.8) - 2026-07-15

### Fixed

- explain stable validation proof failures ([#896](https://github.com/DecapodLabs/decapod/pull/896))

## [0.66.7](https://github.com/DecapodLabs/decapod/compare/v0.66.6...v0.66.7) - 2026-07-15

### Added

- record handshake identity evidence ([#894](https://github.com/DecapodLabs/decapod/pull/894))

## [0.66.6](https://github.com/DecapodLabs/decapod/compare/v0.66.5...v0.66.6) - 2026-07-15

### Added

- bake agent compliance and lifecycle rules directly into constitution ([#888](https://github.com/DecapodLabs/decapod/pull/888))

### Fixed

- prevent local-clone workspace publication ([#893](https://github.com/DecapodLabs/decapod/pull/893))

## [0.66.5](https://github.com/DecapodLabs/decapod/compare/v0.66.4...v0.66.5) - 2026-07-15

### Other

- verify public GHCR workspace image access ([#890](https://github.com/DecapodLabs/decapod/pull/890))

## [0.66.4](https://github.com/DecapodLabs/decapod/compare/v0.66.3...v0.66.4) - 2026-07-14

### Fixed

- stabilize docs, workspace, and container contracts ([#885](https://github.com/DecapodLabs/decapod/pull/885))

## [0.66.3](https://github.com/DecapodLabs/decapod/compare/v0.66.2...v0.66.3) - 2026-07-13

### Other

- (docs) add citation to paper link ([#883](https://github.com/DecapodLabs/decapod/pull/883))

## [0.66.2](https://github.com/DecapodLabs/decapod/compare/v0.66.1...v0.66.2) - 2026-07-13

### Other

- add research paper link to README ([#881](https://github.com/DecapodLabs/decapod/pull/881))

## [0.66.1](https://github.com/DecapodLabs/decapod/compare/v0.66.0...v0.66.1) - 2026-07-13

### Added

- add portable context bundle handoff ([#866](https://github.com/DecapodLabs/decapod/pull/866))

## [0.66.0](https://github.com/DecapodLabs/decapod/compare/v0.65.0...v0.66.0) - 2026-07-13

### Fixed

- close Issue 845 projection provenance gaps ([#864](https://github.com/DecapodLabs/decapod/pull/864))

## [0.65.0](https://github.com/DecapodLabs/decapod/compare/v0.64.0...v0.65.0) - 2026-07-13

### Added

- add capability-driven spec generation and repository scaffolding ([#849](https://github.com/DecapodLabs/decapod/pull/849))

## [0.64.0](https://github.com/DecapodLabs/decapod/compare/v0.63.7...v0.64.0) - 2026-07-11

### Added

- add projection-consistency validation for Decapod-governed surfaces ([#847](https://github.com/DecapodLabs/decapod/pull/847))

## [0.63.7](https://github.com/DecapodLabs/decapod/compare/v0.63.6...v0.63.7) - 2026-07-11

### Fixed

- use decapod docs ingest for agent orientation corpus ([#843](https://github.com/DecapodLabs/decapod/pull/843))

## [0.63.6](https://github.com/DecapodLabs/decapod/compare/v0.63.5...v0.63.6) - 2026-07-11

### Fixed

- *(specs)* re-evaluate living specs from codebase ([#841](https://github.com/DecapodLabs/decapod/pull/841))

## [0.63.5](https://github.com/DecapodLabs/decapod/compare/v0.63.4...v0.63.5) - 2026-07-11

### Added

- *(governance)* enforce ordered phase gates ([#839](https://github.com/DecapodLabs/decapod/pull/839))

## [0.63.4](https://github.com/DecapodLabs/decapod/compare/v0.63.3...v0.63.4) - 2026-07-09

### Other

- Fix release workflow reruns for existing releases ([#834](https://github.com/DecapodLabs/decapod/pull/834))

## [0.63.3](https://github.com/DecapodLabs/decapod/compare/v0.63.2...v0.63.3) - 2026-07-09

### Other

- Sharpen Decapod substrate constitution routing ([#831](https://github.com/DecapodLabs/decapod/pull/831))

## [0.63.2](https://github.com/DecapodLabs/decapod/compare/v0.63.1...v0.63.2) - 2026-07-09

### Other

- Fix AARCH64 Linux cross-compilation linking failures ([#829](https://github.com/DecapodLabs/decapod/pull/829))

## [0.63.1](https://github.com/DecapodLabs/decapod/compare/v0.63.0...v0.63.1) - 2026-07-09

### Other

- Standardize Rust Developer Workflow Tooling ([#827](https://github.com/DecapodLabs/decapod/pull/827))

## [0.63.0](https://github.com/DecapodLabs/decapod/compare/v0.62.7...v0.63.0) - 2026-07-08

### Other

- Stop tracking validation epoch receipt ([#820](https://github.com/DecapodLabs/decapod/pull/820))

## [0.62.7](https://github.com/DecapodLabs/decapod/compare/v0.62.6...v0.62.7) - 2026-07-08

### Other

- Uplift methodology constitution doctrine ([#818](https://github.com/DecapodLabs/decapod/pull/818))

## [0.62.6](https://github.com/DecapodLabs/decapod/compare/v0.62.5...v0.62.6) - 2026-07-08

### Other

- Uplift architecture constitution doctrine model ([#815](https://github.com/DecapodLabs/decapod/pull/815))

## [0.62.5](https://github.com/DecapodLabs/decapod/compare/v0.62.4...v0.62.5) - 2026-07-07

### Other

- Uplift core constitution routing doctrine ([#811](https://github.com/DecapodLabs/decapod/pull/811))

## [0.62.4](https://github.com/DecapodLabs/decapod/compare/v0.62.3...v0.62.4) - 2026-07-07

### Other

- Expand constitution scaffolding doctrine ([#799](https://github.com/DecapodLabs/decapod/pull/799))

## [0.62.3](https://github.com/DecapodLabs/decapod/compare/v0.62.2...v0.62.3) - 2026-07-07

### Added

- publish decapod workspace image ([#797](https://github.com/DecapodLabs/decapod/pull/797))

## [0.62.2](https://github.com/DecapodLabs/decapod/compare/v0.62.1...v0.62.2) - 2026-07-07

### Other

- Enforce generated specs and PR workunit trajectories ([#795](https://github.com/DecapodLabs/decapod/pull/795))

## [0.62.1](https://github.com/DecapodLabs/decapod/compare/v0.62.0...v0.62.1) - 2026-07-07

### Other

- bump all deps to latest, relax version pins, add rust-toolchain.toml ([#791](https://github.com/DecapodLabs/decapod/pull/791))

## [0.62.0](https://github.com/DecapodLabs/decapod/compare/v0.61.1...v0.62.0) - 2026-07-07

### Other

- consolidate similar active todos ([#790](https://github.com/DecapodLabs/decapod/pull/790))

## [0.61.1](https://github.com/DecapodLabs/decapod/compare/v0.61.0...v0.61.1) - 2026-07-07

### Other

- Migrate to Bazel build system and update CI/validation workflows ([#785](https://github.com/DecapodLabs/decapod/pull/785))

## [0.61.0](https://github.com/DecapodLabs/decapod/compare/v0.60.17...v0.61.0) - 2026-07-07

### Other

- Add validation epoch provenance ([#786](https://github.com/DecapodLabs/decapod/pull/786))

## [0.60.17](https://github.com/DecapodLabs/decapod/compare/v0.60.16...v0.60.17) - 2026-07-07

### Other

- Clarify Decapod repo-native substrate docs ([#783](https://github.com/DecapodLabs/decapod/pull/783))

## [0.60.16](https://github.com/DecapodLabs/decapod/compare/v0.60.15...v0.60.16) - 2026-07-06

### Other

- Update README.md
- Update README.md
- Update README.md

## [0.60.15](https://github.com/DecapodLabs/decapod/compare/v0.60.14...v0.60.15) - 2026-06-30

### Other

- Fix workspace container Decapod image

## [0.60.14](https://github.com/DecapodLabs/decapod/compare/v0.60.13...v0.60.14) - 2026-06-27

### Fixed

- *(ci)* preserve specs and update manifest logic when force-initializing
- *(scaffold)* skip overwriting customized spec files during init
- *(scaffold)* skip workflow overwrites during init if file exists
- *(ci)* use local binary in validate action and format code
- *(validate)* fail on stale template or fingerprint unless refresh-specs is true
- *(scaffold,validate)* make spec templates generic and auto-refresh specs on validate

### Other

- collapse nested if let blocks
- autogenerate/sync command contracts
- *(specs)* populate detailed specification content for decapod project
- *(specs)* regenerate specs from new generic templates for decapod project

## [0.60.13](https://github.com/DecapodLabs/decapod/compare/v0.60.12...v0.60.13) - 2026-06-27

### Other

- Update tool names in README.md

## [0.60.12](https://github.com/DecapodLabs/decapod/compare/v0.60.11...v0.60.12) - 2026-06-26

### Other

- Solve GitHub Issue #738 task ID regex
- *(entrypoint)* sync template assets and shims

## [0.60.11](https://github.com/DecapodLabs/decapod/compare/v0.60.10...v0.60.11) - 2026-06-26

### Other

- Wire Decapod cloud init to Propodus backend seam

## [0.60.10](https://github.com/DecapodLabs/decapod/compare/v0.60.9...v0.60.10) - 2026-06-26

### Other

- Fix QA verify replay for completed todos

## [0.60.9](https://github.com/DecapodLabs/decapod/compare/v0.60.8...v0.60.9) - 2026-06-24

### Fixed

- *(entrypoint)* sync template assets with Interface abstraction boundary anchor

## [0.60.8](https://github.com/DecapodLabs/decapod/compare/v0.60.7...v0.60.8) - 2026-06-24

### Other

- fix mdBook deployment and remove redundant Jekyll page

## [0.60.7](https://github.com/DecapodLabs/decapod/compare/v0.60.6...v0.60.7) - 2026-06-24

### Other

- Merge branch 'master' into agent/unknown/code-01kvv9czgh47307y

## [0.60.6](https://github.com/DecapodLabs/decapod/compare/v0.60.5...v0.60.6) - 2026-06-24

### Fixed

- record verification proof and fix integration test failures

## [0.60.5](https://github.com/DecapodLabs/decapod/compare/v0.60.4...v0.60.5) - 2026-06-23

### Fixed

- *(workspace)* refine task ID extraction regex to support hyphens and underscores for all categories
- allow hyphen category separator in todo-scoped branch name check

### Other

- format files with cargo fmt and add workunit manifest

## [0.60.4](https://github.com/DecapodLabs/decapod/compare/v0.60.3...v0.60.4) - 2026-06-23

### Added

- *(release)* configure cargo-dist and github actions workflow for release v0.60.3

### Other

- *(release)* update github action runner version to ubuntu-24.04 and configure allow-dirty for CI
- *(release)* integrate release-plz cargo publishing into cargo-dist release flow

## [0.60.3](https://github.com/DecapodLabs/decapod/compare/v0.60.2...v0.60.3) - 2026-06-23

### Other

- format src/lib.rs with cargo fmt
- Solve GitHub Issue #733 docs and styling

## [0.60.2](https://github.com/DecapodLabs/decapod/compare/v0.60.1...v0.60.2) - 2026-06-21

### Added

- *(init)* expand architecture choices to 20 project types and update language inference

### Other

- Reorder and clean up project categories in lib.rs

## [0.60.1](https://github.com/DecapodLabs/decapod/compare/v0.60.0...v0.60.1) - 2026-06-21

### Added

- *(validate)* validate git branch push and PR status, and restrict workspace prune to merged branches

### Fixed

- *(workspace)* resolve clippy collapsible_if warnings
- *(issue-721)* remove global skip backdoor, implement secure multi-task verification, and verify prune/regen commands

### Other

- format files with cargo fmt

## [0.60.0](https://github.com/DecapodLabs/decapod/compare/v0.59.6...v0.60.0) - 2026-06-20

### Fixed

- *(issue-721)* remove global skip backdoor, implement secure multi-task verification, and verify prune/regen commands

### Other

- format files with cargo fmt

## [0.59.6](https://github.com/DecapodLabs/decapod/compare/v0.59.5...v0.59.6) - 2026-06-20

### Fixed

- *(issue-721)* validation deadlock on stale task verification

### Other

- format regression test with cargo fmt

## [0.59.5](https://github.com/DecapodLabs/decapod/compare/v0.59.4...v0.59.5) - 2026-06-20

### Other

- Workspace Pruning
- autogenerate/sync command contracts
- Workspace Pruning
- Workspace Pruning

## [0.59.4](https://github.com/DecapodLabs/decapod/compare/v0.59.3...v0.59.4) - 2026-06-20

### Other

- code formatting issues for git init changes
- Fix git init detection and provisioning

## [0.59.3](https://github.com/DecapodLabs/decapod/compare/v0.59.2...v0.59.3) - 2026-06-18

### Other

- enhance index.md with GitHub-specific styling to match custom.css light theme ([#713](https://github.com/DecapodLabs/decapod/pull/713))

## [0.59.2](https://github.com/DecapodLabs/decapod/compare/v0.59.1...v0.59.2) - 2026-06-18

### Fixed

- resolve clippy warnings in PR #707

### Other

- Add safety comments explaining unsafe env var usage
- translate relative links in docs/index.md to live pages and fix decapod verify deadlock
- Fix Deploy Docs: proper mdBook install, CSS path, and premium styling

## [0.59.1](https://github.com/DecapodLabs/decapod/compare/v0.59.0...v0.59.1) - 2026-06-18

### Other

- Fix Deploy Docs: proper mdBook install, CSS path, premium styling (applies to PR #704)
- Update README documentation section & style mdBook

## [0.59.0](https://github.com/DecapodLabs/decapod/compare/v0.58.5...v0.59.0) - 2026-06-18

### Added

- *(specs)* generate richer live project docs
- auto-refresh project specs when stale during validation

### Fixed

- *(specs)* ignore init-local workflow churn in fingerprints
- *(specs)* avoid fingerprint churn for source-only edits
- *(specs)* distinguish generated specs from raw templates

### Other

- *(validate)* pass explicit specs refresh flag
- interlink book files with relative cross-references
- add Jekyll landing page index.md and cross-reference book files

## [0.58.5](https://github.com/DecapodLabs/decapod/compare/v0.58.4...v0.58.5) - 2026-06-18

### Other

- document cloud vs local session token lifecycles and locations

## [0.58.4](https://github.com/DecapodLabs/decapod/compare/v0.58.3...v0.58.4) - 2026-06-17

### Added

- migrate cloud session token path to ~/.local/share/decapod/session_token.json and clean up .gitignore

### Other

- run cargo fmt and update specs manifest fingerprint

## [0.58.3](https://github.com/DecapodLabs/decapod/compare/v0.58.1...v0.58.3) - 2026-06-17

### Added

- *(init)* implement cloud backend choice and auth0 authentication flow ([#669](https://github.com/DecapodLabs/decapod/pull/669))

### Fixed

- *(release)* restore release environment and bump to 0.58.3 for Issue 693

### Other

- autogenerate/sync command contracts
- Add experimental cloud init opt-in
- Fix public release propodus dependency boundary
- Update README.md
- Update README.md
- Update README.md
- Update README.md
- Update README.md
- Update README.md
- release v0.58.2 ([#676](https://github.com/DecapodLabs/decapod/pull/676))
- Fix release-plz version PR flow ([#675](https://github.com/DecapodLabs/decapod/pull/675))
- Update README.md
- Update README.md
- Update README.md
- Update README.md

## [0.58.2](https://github.com/DecapodLabs/decapod/compare/v0.58.1...v0.58.2) - 2026-06-04

### Added

- *(init)* implement cloud backend choice and auth0 authentication flow ([#669](https://github.com/DecapodLabs/decapod/pull/669))

### Other

- Fix release-plz version PR flow ([#675](https://github.com/DecapodLabs/decapod/pull/675))
- Update README.md
- Update README.md
- Update README.md
- Update README.md

## [0.58.1](https://github.com/DecapodLabs/decapod/compare/v0.58.0...v0.58.1) - 2026-05-30

### Added

- *(init)* implement cloud backend choice and auth0 authentication flow

## [0.58.0](https://github.com/DecapodLabs/decapod/compare/v0.57.5...v0.58.0) - 2026-05-30

### Other

- drop skills ([#667](https://github.com/DecapodLabs/decapod/pull/667))

## [0.57.5](https://github.com/DecapodLabs/decapod/compare/v0.57.4...v0.57.5) - 2026-05-29

### Other

- fix CI lint, fmt, and clippy failures ([#664](https://github.com/DecapodLabs/decapod/pull/664))

## [0.57.4](https://github.com/DecapodLabs/decapod/compare/v0.57.3...v0.57.4) - 2026-05-29

### Added

- *(cli)* consolidate subcommands and align test suite ([#660](https://github.com/DecapodLabs/decapod/pull/660)) ([#662](https://github.com/DecapodLabs/decapod/pull/662))

## [0.57.3](https://github.com/DecapodLabs/decapod/compare/v0.57.2...v0.57.3) - 2026-05-28

### Added

- *(constitution)* library of 80 seminal research papers and core router ([#658](https://github.com/DecapodLabs/decapod/pull/658))

## [0.57.2](https://github.com/DecapodLabs/decapod/compare/v0.57.1...v0.57.2) - 2026-05-28

### Added

- *(constitution)* comprehensive expansion and 80 seminal research papers ([#655](https://github.com/DecapodLabs/decapod/pull/655))

## [0.57.1](https://github.com/DecapodLabs/decapod/compare/v0.57.0...v0.57.1) - 2026-05-28

### Other

- add Agent-First Architecture guide and Skill override details ([#653](https://github.com/DecapodLabs/decapod/pull/653))

## [0.57.0](https://github.com/DecapodLabs/decapod/compare/v0.56.2...v0.57.0) - 2026-05-28

### Other

- Restrict 'decapod docs' to 'docs/agent/' paths ([#648](https://github.com/DecapodLabs/decapod/pull/648))

## [0.56.2](https://github.com/DecapodLabs/decapod/compare/v0.56.1...v0.56.2) - 2026-05-28

### Other

- expand agent-first documentation for Skills and MCP ([#650](https://github.com/DecapodLabs/decapod/pull/650))

## [0.56.1](https://github.com/DecapodLabs/decapod/compare/v0.56.0...v0.56.1) - 2026-05-28

### Other

- Convert bash test scripts to Rust ([#627](https://github.com/DecapodLabs/decapod/pull/627))

## [0.56.0](https://github.com/DecapodLabs/decapod/compare/v0.55.2...v0.56.0) - 2026-05-28

### Added

- scaffold GitHub Action for project validation in decapod init ([#622](https://github.com/DecapodLabs/decapod/pull/622)) ([#625](https://github.com/DecapodLabs/decapod/pull/625))

## [0.55.2](https://github.com/DecapodLabs/decapod/compare/v0.55.1...v0.55.2) - 2026-05-28

### Added

- implement strict spec maintenance with specs.refresh RPC (closes #620) ([#623](https://github.com/DecapodLabs/decapod/pull/623))

## [0.55.1](https://github.com/DecapodLabs/decapod/compare/v0.55.0...v0.55.1) - 2026-05-28

### Other

- Enhance description of Decapod's role in software engineering
- Clarify Decapod's role as a kernel for governance
- Clarify agent commands for human users
- Enhance governance requirements section
- Enhance initialization instructions in quickstart.md

## [0.55.0](https://github.com/DecapodLabs/decapod/compare/v0.54.0...v0.55.0) - 2026-05-28

### Added

- Rebuild constitution with legacy non-core nodes ([#618](https://github.com/DecapodLabs/decapod/pull/618))

## [0.54.0](https://github.com/DecapodLabs/decapod/compare/v0.53.3...v0.54.0) - 2026-05-27

### Added

- constitution v2 upgrade, container best-practices, and multi-agent coordination ([#615](https://github.com/DecapodLabs/decapod/pull/615))

## [0.53.3](https://github.com/DecapodLabs/decapod/compare/v0.53.2...v0.53.3) - 2026-05-26

### Fixed

- align constitution CLI Surface with double-dash flags and clarify constitution vs docs in AGENTS.md ([#612](https://github.com/DecapodLabs/decapod/pull/612))

## [0.53.2](https://github.com/DecapodLabs/decapod/compare/v0.53.1...v0.53.2) - 2026-05-26

### Fixed

- workspace ergonomics and detection (#601, #602, #603, #604, #605) ([#606](https://github.com/DecapodLabs/decapod/pull/606))

## [0.53.1](https://github.com/DecapodLabs/decapod/compare/v0.53.0...v0.53.1) - 2026-05-26

### Added

- implement non-interactive initialization with --proof flag ([#599](https://github.com/DecapodLabs/decapod/pull/599))

## [0.53.0](https://github.com/DecapodLabs/decapod/compare/v0.52.2...v0.53.0) - 2026-05-26

### Added

- implement comprehensive dual-audience documentation system ([#596](https://github.com/DecapodLabs/decapod/pull/596))

## [0.52.2](https://github.com/DecapodLabs/decapod/compare/v0.52.1...v0.52.2) - 2026-05-26

### Added

- add container_workspaces config to disable container workspace requirement (fixes #568) ([#595](https://github.com/DecapodLabs/decapod/pull/595))

## [0.52.1](https://github.com/DecapodLabs/decapod/compare/v0.52.0...v0.52.1) - 2026-05-25

### Other

- Align constitution assets and scaffold entrypoints ([#576](https://github.com/DecapodLabs/decapod/pull/576))

## [0.52.0](https://github.com/DecapodLabs/decapod/compare/v0.51.4...v0.52.0) - 2026-05-25

### Added

- implement epistemic custody preservation ([#592](https://github.com/DecapodLabs/decapod/pull/592))

## [0.51.4](https://github.com/DecapodLabs/decapod/compare/v0.51.3...v0.51.4) - 2026-05-25

### Other

- *(workspace)* remove legacy OVERRIDE.md tracker marker logic ([#589](https://github.com/DecapodLabs/decapod/pull/589))

## [0.51.3](https://github.com/DecapodLabs/decapod/compare/v0.51.2...v0.51.3) - 2026-05-25

### Fixed

- *(workspace)* resolve Issue #586 - yield branch-naming authority to external task trackers ([#587](https://github.com/DecapodLabs/decapod/pull/587))

## [0.51.2](https://github.com/DecapodLabs/decapod/compare/v0.51.1...v0.51.2) - 2026-05-23

### Added

- implement living specs governance rules in templates ([#584](https://github.com/DecapodLabs/decapod/pull/584))

## [0.51.1](https://github.com/DecapodLabs/decapod/compare/v0.51.0...v0.51.1) - 2026-05-23

### Added

- refine agent entrypoint adoption with structured consolidation ([#582](https://github.com/DecapodLabs/decapod/pull/582))

## [0.51.0](https://github.com/DecapodLabs/decapod/compare/v0.50.1...v0.51.0) - 2026-05-23

### Added

- adopt existing agent entrypoints into OVERRIDE.md during init ([#580](https://github.com/DecapodLabs/decapod/pull/580))

## [0.50.1](https://github.com/DecapodLabs/decapod/compare/v0.50.0...v0.50.1) - 2026-05-23

### Other

- fix Mermaid diagram rendering in README.md ([#577](https://github.com/DecapodLabs/decapod/pull/577))

## [0.50.0](https://github.com/DecapodLabs/decapod/compare/v0.49.2...v0.50.0) - 2026-05-23

### Other

- densify constitution and restore safety invariants ([#574](https://github.com/DecapodLabs/decapod/pull/574))

## [0.49.2](https://github.com/DecapodLabs/decapod/compare/v0.49.1...v0.49.2) - 2026-05-23

### Fixed

- fix workspace todo coordination ([#572](https://github.com/DecapodLabs/decapod/pull/572))

## [0.49.1](https://github.com/DecapodLabs/decapod/compare/v0.49.0...v0.49.1) - 2026-05-22

### Fixed

- resolve container workspace deadlock and restore agent invariants ([#570](https://github.com/DecapodLabs/decapod/pull/570))

## [0.49.0](https://github.com/DecapodLabs/decapod/compare/v0.48.8...v0.49.0) - 2026-05-22

### Other

- Typed JSON-RPC Handlers and Constitution Alignment ([#567](https://github.com/DecapodLabs/decapod/pull/567))

### Internal
- *(constitution)* templatize constitution into Rust source via JSON graph
- *(constitution)* normalize document IDs to remove extensions (.md, .json)
- *(build)* embed and compress constitution assets for hermetic distribution
- *(interfaces)* schema-backed constitution access via `assets::get_embedded_doc`
## [0.48.8](https://github.com/DecapodLabs/decapod/compare/v0.48.7...v0.48.8) - 2026-05-20

### Other

- Update README.md

## [0.48.7](https://github.com/DecapodLabs/decapod/compare/v0.48.6...v0.48.7) - 2026-05-20

### Other

- Clarify scoped Decapod invocation guidance

## [0.48.6](https://github.com/DecapodLabs/decapod/compare/v0.48.5...v0.48.6) - 2026-05-19

### Other

- Add init diagram notation selector

## [0.48.5](https://github.com/DecapodLabs/decapod/compare/v0.48.4...v0.48.5) - 2026-05-19

### Fixed

- *(init)* render selector as interactive tui

## [0.48.4](https://github.com/DecapodLabs/decapod/compare/v0.48.3...v0.48.4) - 2026-05-19

### Fixed

- *(init)* satisfy selector lint gates
- *(init)* ensure interactive selector always works with fallback

### Other

- Merge pull request #558 from DecapodLabs/agent/codex/code_01kryy3egw85p7kr-init-selector-interactive

## [0.48.3](https://github.com/DecapodLabs/decapod/compare/v0.48.2...v0.48.3) - 2026-05-18

### Fixed

- *(init)* enable arrow key selector even when no default exists

### Other

- Merge pull request #556 from DecapodLabs/agent/codex/bugs_01krypq0j289xabc-fix-init-selector

## [0.48.2](https://github.com/DecapodLabs/decapod/compare/v0.48.1...v0.48.2) - 2026-05-18

### Added

- *(init)* track active row in raw-mode selector prompt

## [0.48.1](https://github.com/DecapodLabs/decapod/compare/v0.48.0...v0.48.1) - 2026-05-18

### Fixed

- ci lint and fmt failures
- soften agent-facing decapod workflow errors

### Other

- style mermaid loop with gen z colors and add agent ping paths
- normalize architecture doc links
- show validation failure loop in README
- consolidate architecture constitution docs

## [0.48.0](https://github.com/DecapodLabs/decapod/compare/v0.47.37...v0.48.0) - 2026-05-17

### Added

- harden root isolation and mandatory Docker execution
- enforce strict root repository isolation for agents

### Fixed

- rustfmt in tests/commit_often_gate.rs

### Other

- sync entrypoints with hardened templates
- Merge master into feat/orientation-precision and resolve conflicts

## [0.47.37](https://github.com/DecapodLabs/decapod/compare/v0.47.36...v0.47.37) - 2026-05-17

### Fixed

- use embedded constitution paths in AGENTS.md template

## [0.47.36](https://github.com/DecapodLabs/decapod/compare/v0.47.35...v0.47.36) - 2026-05-17

### Fixed

- add decapod docs show literal to agent entrypoint template
- remove malformed test and garbage lines

### Other

- Merge branch 'master' into feat/constitution-links-20260516171153

## [0.47.35](https://github.com/DecapodLabs/decapod/compare/v0.47.34...v0.47.35) - 2026-05-17

### Fixed

- ci lint fmt and clippy
- allow local-only validation containers
- add static sqlite to validation image
- include sqlite headers in validation image
- preserve rust path in validation shell
- expose cargo in generated validation image
- preserve container toolchain path
- run validation inside podman workspaces
- align spec extraction and runtime reporting
- *(architecture)* proper markdown links between architecture files

### Other

- Merge branch 'master' into agent/unknown/todo-01krsn-1778978357
- align README with governance loop

## [0.47.34](https://github.com/DecapodLabs/decapod/compare/v0.47.33...v0.47.34) - 2026-05-17

### Other

- Revise governance loop and Decapod description
- Enhance README with Decapod workflow details
- Improve README.md content for clarity and detail

## [0.47.33](https://github.com/DecapodLabs/decapod/compare/v0.47.32...v0.47.33) - 2026-05-17

### Added

- *(constitution)* expand METRICS.md to meet 1500+ line requirement
- *(constitution)* add dense architecture leaf documents
- *(constitution)* expand architecture files to dense knowledge base
- *(constitution)* add dense ENCRYPTION leaf
- *(constitution)* add dense leaf docs with comprehensive LINKS
- *(build)* add compression build script for constitution
- *(constitution)* add dense knowledge base with verbose leaf docs

### Fixed

- resolve embedded constitution .decapod/ reference validation
- use expanded CLAIMS.md from origin/master with subsections and tables

### Other

- Expand constitution knowledge base with dense documents

## [0.47.32](https://github.com/DecapodLabs/decapod/compare/v0.47.31...v0.47.32) - 2026-05-16

### Other

- refactor README and AGENTS with generated substrate

## [0.47.31](https://github.com/DecapodLabs/decapod/compare/v0.47.30...v0.47.31) - 2026-05-16

### Other

- List project override sections in docs CLI

## [0.47.30](https://github.com/DecapodLabs/decapod/compare/v0.47.29...v0.47.30) - 2026-05-16

### Other

- Add governed recursive improvement gate

## [0.47.29](https://github.com/DecapodLabs/decapod/compare/v0.47.28...v0.47.29) - 2026-05-16

### Added

- *(constitution)* expand security standards with supply chain, cryptography, SECCOMP

### Other

- Merge branch 'master' into secu_01krs6saggx2z6r5/constitution-overhaul

## [0.47.28](https://github.com/DecapodLabs/decapod/compare/v0.47.27...v0.47.28) - 2026-05-15

### Other

- Update README.md

## [0.47.27](https://github.com/DecapodLabs/decapod/compare/v0.47.26...v0.47.27) - 2026-05-04

### Other

- add init+validate green field integration tests

## [0.47.26](https://github.com/DecapodLabs/decapod/compare/v0.47.25...v0.47.26) - 2026-05-04

### Fixed

- resolve Rust syntax errors and clippy warnings introduced in PR #522

### Other

- Add agent‑oriented validation error envelopes to core, config, context, health, and aptitude modules

## [0.47.25](https://github.com/DecapodLabs/decapod/compare/v0.47.24...v0.47.25) - 2026-05-04

### Other

- Update README.md

## [0.47.24](https://github.com/DecapodLabs/decapod/compare/v0.47.23...v0.47.24) - 2026-05-04

### Other

- Improve validation diagnostics and branch gates

## [0.47.23](https://github.com/DecapodLabs/decapod/compare/v0.47.22...v0.47.23) - 2026-05-04

### Added

- update Rust deps, GitHub Actions, and enhance AGENTS.md

### Fixed

- keep agent template within validation limit

### Other

- Merge pull request #516 from DecapodLabs/feat/update-deps-agents-contract
- fix artifact upload action pin

## [0.47.22](https://github.com/DecapodLabs/decapod/compare/v0.47.21...v0.47.22) - 2026-05-04

### Other

- Update README.md

## [0.47.21](https://github.com/DecapodLabs/decapod/compare/v0.47.20...v0.47.21) - 2026-05-03

### Other

- soften expected gate failure output

## [0.47.20](https://github.com/DecapodLabs/decapod/compare/v0.47.19...v0.47.20) - 2026-05-03

### Added

- Add enhanced prompts for init
- Add language prompt to init questions

### Other

- Merge pull request #512 from DecapodLabs/agent/docs/readme-portability
- surface project context in agent entrypoints
- Add config.toml explanation in README
- Remove RPC instructions, keep init simple
- Document init questions and scaffold RPC flow
- Add Kilo to universal agent contract
- Simplify to lighter agent sentence
- Simplify integrations to comma-separated sentence
- Fix formatting in README.md
- Add Kilo and Agent Workbench Gaps section
- Sharpen README with portability and integration sections

## [0.47.19](https://github.com/DecapodLabs/decapod/compare/v0.47.18...v0.47.19) - 2026-05-03

### Added

- Auto version check and update on session acquire
- Auto version check and update on session acquire

### Other

- Merge pull request #510 from DecapodLabs/agent/feat/auto-version-update

## [0.47.18](https://github.com/DecapodLabs/decapod/compare/v0.47.17...v0.47.18) - 2026-05-03

### Added

- Add default configuration values in INCIDENT_RESPONSE.md

### Fixed

- Reference OVERRIDE.md instead of config.yaml
- Remove invalid .decapod/ reference in INCIDENT_RESPONSE.md

### Other

- Add 5 new constitution files for metrics, incident response, API design, release management, cost optimization
- Revise README for clarity and terminology updates
- add OVERRIDE.md section

## [0.47.17](https://github.com/DecapodLabs/decapod/compare/v0.47.16...v0.47.17) - 2026-05-03

### Other

- Update README for clarity and terminology changes
- add official description - daemonless local-first control plane
- fix prescription spelling
- full rewrite - killer positioning
- Update README to specify local state storage
- add context bounds + ETH Zurich reference
- constitution - 94 docs, entire software industry
- constitution embedded - user doesn't see it
- fix constitution structure
- fix constitution section - embedded not override
- add constitution section
- prescription README - install init done
- Update diagram in README for clarity
- alpha version - agents execute but dont verify
- Update governance loop diagram in README.md
- articulate why without namedrops
- rename hijack section - OVERRIDE.md interface
- finalize README - no comparisons, checksum updated
- *(readme)* rewrite - Docker/Rails moment category positioning
- *(readme)* governance loop diagram - minted fresh
- *(readme)* refine - agent defers to Decapod, not competes
- *(readme)* rewrite for category positioning

## [0.47.16](https://github.com/DecapodLabs/decapod/compare/v0.47.15...v0.47.16) - 2026-05-03

### Other

- Merge pull request #503 from DecapodLabs/feature/urgent-fixes

### Security

- replace unsafe env::set_var with OnceLock

## [0.47.15](https://github.com/DecapodLabs/decapod/compare/v0.47.14...v0.47.15) - 2026-05-03

### Added

- *(cli)* add infer command for inference context governance

### Fixed

- format and clippy fixes for infer commands

### Other

- Merge pull request #501 from DecapodLabs/feature/infer-commands
- fmt fix for long boolean expression
- *(readme)* add Inference Governance section

## [0.47.14](https://github.com/DecapodLabs/decapod/compare/v0.47.13...v0.47.14) - 2026-05-03

### Added

- *(ci)* add selective test automation

### Other

- Merge origin/master into feature/selective-test-automation

## [0.47.13](https://github.com/DecapodLabs/decapod/compare/v0.47.12...v0.47.13) - 2026-05-03

### Other

- *(init)* validate clean after fresh init

## [0.47.12](https://github.com/DecapodLabs/decapod/compare/v0.47.11...v0.47.12) - 2026-05-03

### Other

- share decapod binary across test jobs

## [0.47.11](https://github.com/DecapodLabs/decapod/compare/v0.47.10...v0.47.11) - 2026-05-02

### Other

- Improve init bootstrap validation and project creation
- Update README.md
- Update README.md

## [0.47.10](https://github.com/DecapodLabs/decapod/compare/v0.47.9...v0.47.10) - 2026-03-07

### Other

- move flake input to 25.11

## [0.47.9](https://github.com/DecapodLabs/decapod/compare/v0.47.8...v0.47.9) - 2026-03-07

### Other

- rewrite README tables in plain english

## [0.47.8](https://github.com/DecapodLabs/decapod/compare/v0.47.7...v0.47.8) - 2026-03-07

### Fixed

- make integration shard routing one-based
- use explicit integration shard labels in ci
- export sqlite runtime libs in nix shell

### Other

- use one-based integration shard matrix
- use one-based integration shard labels
- add optional nix dev shell and ci path

## [0.47.7](https://github.com/DecapodLabs/decapod/compare/v0.47.6...v0.47.7) - 2026-03-07

### Fixed

- use internal ulid helper in rpc tests
- stop auto-disabling container validation
- add lifetime annotations and suppress unused var warning
- resolve three build failures

### Other

- apply rustfmt formatting updates
- inline ulid/thiserror/rustc-hash, remove 7 direct deps
- replace regex with shared fancy-regex dep
- remove colored and rayon dependencies
- remove unused 'anyhow' from direct dependencies

## [0.47.6](https://github.com/DecapodLabs/decapod/compare/v0.47.3...v0.47.4) - 2026-03-07

### Fixed

- fixes\
## [0.47.5](https://github.com/DecapodLabs/decapod/compare/v0.47.4...v0.47.5) - 2026-03-07

### Other

- Merge pull request #478 from DecapodLabs/agent/unknown/todo-01kk3w-plus-6-1772886360
- Bump Rust to 1.91.1 and optimize cargo install speed

## [0.47.4](https://github.com/DecapodLabs/decapod/compare/v0.47.3...v0.47.4) - 2026-03-07
https://github.com/DecapodLabs/decapod/pull/480/conflict?name=Cargo.toml&ancestor_oid=1ef44710ac168673b8c4a38c4d6cb57566eaa2a2&base_oid=50932162f6a5d01e18a18c2c27671a54d5e6082a&head_oid=d18e26a8a021e05eb988ad43221cb1c97d8fb9f2
### Added

- embed ENGINEERING_EXCELLENCE.md and register in OVERRIDE template

### Other

- refactor constitution files to eliminate role-labeled Oracle sections
- expand the Oracle's Verdict deep into cloud, web, frontend, and methodology

## [0.47.3](https://github.com/DecapodLabs/decapod/compare/v0.47.2...v0.47.3) - 2026-03-07

### Other

- Strip stale container override during validate
- Self-heal stale container override markers
- Avoid override writes on protected host checkouts

## [0.47.2](https://github.com/DecapodLabs/decapod/compare/v0.47.1...v0.47.2) - 2026-03-07

### Other

- remove pre-merge drift gate (redundant, fragile)
- fix drift gate grep exit code under set -euo pipefail
- revert binary artifact approach, use Swatinem cache + 20 shards
- run health and golden-vectors in parallel with build
- run clippy in parallel with build (no longer needs artifact)
- build once, share artifact across 20 test shards + pre-merge drift gate

## [0.47.1](https://github.com/DecapodLabs/decapod/compare/v0.47.0...v0.47.1) - 2026-03-07

### Other

- Format validation changes
- Unblock workspace tests on auto-generated override
- Self-heal validate and add structured reports

## [0.47.0](https://github.com/DecapodLabs/decapod/compare/v0.46.4...v0.47.0) - 2026-03-07

### Fixed

- update Four Invariants Gate patterns to match normative AGENTS.md rewrite
- sync template_agents() with AGENTS.md normative content
- resolve CI test failures from merged branches
- silence dead_code and unused-variable clippy lints in contract/conformance tests
- update artifact manifest hash and add changelog entry for capsule fix

### Other

- Merge remote-tracking branch 'origin/docs/contracts-and-conformance' into agent/unknown/todo-01kk3r-1772874431
- Merge fix/release-capsule-empty-file into combined branch
- capture why-this-exists philosophy in README
- Add governed internalization artifacts

### Fixed

- tolerate empty capsule files in release check and manifest schema/interface validation

## [0.46.4](https://github.com/DecapodLabs/decapod/compare/v0.46.3...v0.46.4) - 2026-03-01

### Other

- uplift README with voice, edge, and plain-English agent-first framing

## [0.46.3](https://github.com/DecapodLabs/decapod/compare/v0.46.2...v0.46.3) - 2026-03-01

### Added

- add internalized context artifacts + activation-first README rewrite

### Fixed

- add changelog entry for schema/interface change, fix .decapod/ path in constitution doc
- apply rustfmt, fix contract alignment test, update artifact manifest hash

### Other

- release v0.46.2
- release v0.46.1

## [0.46.2](https://github.com/DecapodLabs/decapod/compare/v0.46.1...v0.46.2) - 2026-03-01

### Added

- add internalized context artifacts + activation-first README rewrite

### Fixed

- add changelog entry for schema/interface change, fix .decapod/ path in constitution doc
- apply rustfmt, fix contract alignment test, update artifact manifest hash

### Other

- release v0.46.1

## [0.46.1](https://github.com/DecapodLabs/decapod/compare/v0.46.0...v0.46.1) - 2026-02-28

### Added

- add internalized context artifacts + activation-first README rewrite

### Fixed

- add changelog entry for schema/interface change, fix .decapod/ path in constitution doc
- apply rustfmt, fix contract alignment test, update artifact manifest hash

### Added

- schema/interface: add `interfaces/INTERNALIZATION_SCHEMA` — internalized context artifact schema and lifecycle contract
- feat: add `decapod internalize` subsystem (create, attach, inspect) for governed context internalization artifacts

## [0.46.0](https://github.com/DecapodLabs/decapod/compare/v0.45.0...v0.46.0) - 2026-02-26

### Other

- Merge branch 'master' into agent/codex/test-01kjc4cm11smbmz1
- ship scaffold-v2 Ferrari project specs surface

### Added

- schema/interface: expand canonical project specs set to include `SEMANTICS.md`, `OPERATIONS.md`, and `SECURITY.md`
- docs/scaffold: scaffold-v2 project specs with adaptive topology/sequence diagrams, richer interface contracts, validation decision flow, and security/operations directives

### Changed

- validate: add architecture runtime/deployment section enforcement and conditional structure checks for semantics/operations/security specs
- docs/specs: upgrade Decapod's checked-in generated specs to industry-grade operational/security semantics with explicit proof surfaces

## [0.44.6](https://github.com/DecapodLabs/decapod/compare/v0.44.5...v0.44.6) - 2026-02-25

### Fixed

- update branch task ID extraction to support task_type_ prefix
- fix tests: use task_type prefix instead of deprecated R_ prefix
- replace legacy R_ ID prefix with test_ in test files
- formatting
- clippy in test files
- formatting and clippy
- clippy warnings
- handle missing task in test_todo_state_machine gracefully
- optimize spec_conformance tests and todo list default to open
- optimize spec_conformance tests and todo list default to open

### Other

- optimize with rustc-hash and inline hints
- update Rust version to 1.90 and edition to 2026
- 10 parallel shards for test execution with --test-threads=4
- run all integration tests in single runner with high parallelism

## [0.44.5](https://github.com/DecapodLabs/decapod/compare/v0.44.4...v0.44.5) - 2026-02-25

### Added

- Interlock - preflight + impact for predictive governance

### Fixed

- make preflight/impact work without worktree, skip git gates in tests
- test setup with worktree
- test error handling

### Other

- fmt

## [0.44.4](https://github.com/DecapodLabs/decapod/compare/v0.44.3...v0.44.4) - 2026-02-25

### Added

- Interlock - preflight + impact for predictive governance

## [0.44.3](https://github.com/DecapodLabs/decapod/compare/v0.44.2...v0.44.3) - 2026-02-25

### Fixed

- allowlist kcr trend artifact and hard-shard integration tests

### Other

- add generated decapod specs and fix interop evidence test paths

## [0.44.2](https://github.com/DecapodLabs/decapod/compare/v0.44.1...v0.44.2) - 2026-02-25

### Other

- consolidate repo - remove stale templates/, docs/, project/, crates/, artifacts/ dirs

## [0.44.1](https://github.com/DecapodLabs/decapod/compare/v0.44.0...v0.44.1) - 2026-02-25

### Added

- add skills section to .decapod/README.md template

### Other

- run cargo fmt
- move skill cards from .decapod/governance/skills to .decapod/skills

## [0.44.0](https://github.com/DecapodLabs/decapod/compare/v0.43.1...v0.44.0) - 2026-02-25

### Added

- move broker sockets to data and add noninteractive spec seeds
- add release lineage-sync command
- auto-stamp release provenance policy lineage
- require lineage consistency across release manifests
- enforce release provenance policy lineage
- auto-bind written capsules into workunit state refs
- require workunit state_ref binding for capsule lineage
- enforce capsule policy lineage at workunit promotion gate
- policy-bound deterministic context capsule issuance

### Fixed

- reconcile merged capsule schema and lineage artifacts

### Other

- run cargo fmt after rebase
- fail release check on lineage capsule drift
- harden capsule verification and RPC fail-closed coverage
- pin JIT capsule policy verification flow

## [0.43.1](https://github.com/DecapodLabs/decapod/compare/v0.43.0...v0.43.1) - 2026-02-25

### Added

- add allowed_next_ops to context.resolve RPC response

## [0.43.0](https://github.com/DecapodLabs/decapod/compare/v0.42.1...v0.43.0) - 2026-02-25

### Added

- add migration for one_shot column
- add one_shot column to TODO schema

### Fixed

- update migration sequence test to expect 400
- add one_shot field to test TodoCommand::Add initializers

### Other

- run cargo fmt
- run cargo fmt
- bump integration test runners from 8 to 10

## [0.42.1](https://github.com/DecapodLabs/decapod/compare/v0.42.0...v0.42.1) - 2026-02-25

### Added

- add meta-skills for agent-decapod and human-agent interaction

## [0.42.0](https://github.com/DecapodLabs/decapod/compare/v0.41.2...v0.42.0) - 2026-02-25

### Added

- *(init)* dynamic scaffolds and validate-driven living spec tasks
- *(init)* upgrade generated specs templates for day-0 onboarding

### Fixed

- enforce strict broker bypass and skip user-store schema gate

### Other

- split hot integration shards 3 and 5 into 7 and 8
- rename integration shard labels to 1..6
- Merge remote-tracking branch 'origin/master' into agent/unknown/todo-r_01kj8n80zyk4qamd4v8g4bpfe0-1771964773
- enforce versioned db schema checks and ordered migrations
- scale plan metadata and catalog for long histories
- run migration-script tests only when sql migrations change
- add version-gated ledger and generated version counter
- scope worktree and branch naming by todo hash
- auto-upgrade legacy todo ids on activate/startup
- typed ids with hash ledger and refresh decapod readme template
- normalize .decapod layout and enforce startup workspace flow
- split slow integration shards 3 and 4 into subshards
- stabilize group broker test and relocate project support dirs

### Other

- todo: migrate task IDs to typed format `<type4>_<16-alnum>`, add task `hash` field, and align workspace scope checks
- migration: add startup SQL-backed todo ID rewrite for legacy stores (DB + events log) on first post-upgrade activation
- cli: add `decapod activate` as explicit first-run activation surface to trigger migrations/bootstrap
- migration: add version-gated migration registry (`min_version` + `target_version`) with applied ledger at `.decapod/generated/migrations/applied.json`
- init: seed `.decapod/generated/version_counter.json` and track binary-version transitions for safe migration orchestration
- ci: add PR-only migration script test gate that runs migration tests only when `src/core/sql/*.sql` changes
- migration: add sequence/scope metadata, duplicate/order guards, and generated migration catalog for long-horizon schema evolution
- validate: add database schema version gate to verify versioned DBs match this decapod binary expectations
- schema/interface: update TODO schema contract with typed ID and hash invariants
- docs/scaffold: refresh `.decapod/README.md` template with Decapod harness positioning and canonical control-plane layout

## [0.41.2](https://github.com/DecapodLabs/decapod/compare/v0.41.1...v0.41.2) - 2026-02-24

### Added

- *(broker)* enforce strict must-route guard for routed mutators
- *(broker)* add request-id dedupe ledger and recovery retry semantics
- *(broker)* add ephemeral CLI-boundary group broker runtime

### Other

- fix clippy useless_vec in broker concurrency env setup
- *(broker)* isolate session state per worker to avoid concurrent parse race
- *(broker)* harden concurrent mutator gate with idempotent retry
- format strict broker guard test
- shard integration tests across 4 runners and fix lint regressions
- *(broker)* add protocol mismatch and phase crash injection proof harness
- *(broker)* add phase hooks and crash-safe lease recovery primitives
- *(broker)* add concurrency and dedupe proof tests
- *(sqlite)* tighten routed mutator boundaries and brokered init paths
- *(broker)* allow ephemeral local cross-process socket mode

## [0.41.1](https://github.com/DecapodLabs/decapod/compare/v0.41.0...v0.41.1) - 2026-02-24

### Other

- *(intent)* enforce intent->context->spec flow across runtime and constitution
- *(readme)* encode intent->context->spec flow in hero line
- *(init)* elevate interactive form to product-grade prompt flow
- *(init)* polish interactive setup prompts and summary

## [0.41.0](https://github.com/DecapodLabs/decapod/compare/v0.40.1...v0.41.0) - 2026-02-23

### Added

- *(init)* move project specs to generated path and deepen architecture scaffold

### Fixed

- *(readme)* link constitution note to core DECAPOD doc
- *(readme)* correct constitution directory link
- *(readme)* route constitution via docs show and sync sha
- *(release)* sync README sha manifest to pinned readme
- *(readme)* route constitution access via docs show
- *(readme)* route constitution access through decapod docs show
- *(release)* refresh README artifact manifest hash
- *(validate)* allow tracked generated specs artifacts and normalize specs naming

### Other

- *(entrypoints)* allow README link to core constitution doc
- *(readme)* restore pinned readme wording
- *(readme)* restore README from eaa291ea
- Update README.md
- *(specs)* standardize generated specs paths to uppercase filenames

## [0.40.1](https://github.com/DecapodLabs/decapod/compare/v0.40.0...v0.40.1) - 2026-02-23

### Other

- bump Cargo.toml

## [0.40.0](https://github.com/DecapodLabs/decapod/compare/v0.39.0...v0.40.0) - 2026-02-23

### Other

- consolidate unreleased changelog for init/specs kernel rollout
- hardcode canonical local specs contract and runtime mapping
- separate intent purpose from architecture direction
- enforce intent-first scaffolding and config anchors
- infer repo context into config and add interactive init with mode
- scaffold project specs docs with diagram style and architecture gate

### Other

- init: add `decapod init with` (alias `wtih`) and `.decapod/config.toml` schema-backed repo context
- init: infer repo purpose/architecture signals from prominent files (`README.md`, manifests, repo surfaces)
- init: scaffold canonical local project specs set (`specs/README`, `intent.md`, `architecture.md`, `interfaces.md`, `validation.md`)
- init: support diagram style selection (`ascii` or `mermaid`) for architecture topology generation
- init: seed local specs content from inferred/config context and enforce intent-purpose vs architecture-direction separation
- validate: add project config + canonical local specs gates, including placeholder rejection for intent/architecture content
- runtime: surface canonical local specs context and constitution mapping from `decapod rpc --op context.resolve`

### Other

- schema/interface: add `interfaces/PROJECT_SPECS` and register claim `claim.project_specs.canonical_set_enforced`
- schema/interface: bind hardcoded local specs registry in binary to constitution dependencies and control-plane sequencing docs

## [0.39.0](https://github.com/DecapodLabs/decapod/compare/v0.38.13...v0.39.0) - 2026-02-23

### Other

- remove teammate legacy aliases; keep aptitude as sole subsystem name
- rename teammate subsystem to aptitude and elevate README feature list
- Merge master and resolve AGENTS entrypoint conflicts

### Other

- schema/interface: rename aptitude subsystem across CLI/docs/contracts as canonical memory surface

## [0.38.13](https://github.com/DecapodLabs/decapod/compare/v0.38.12...v0.38.13) - 2026-02-23

### Other

- Merge master into PR branch and resolve README/gitignore conflicts
- templatize decapod gitignore policy and surface shared skills memory

### Other

- schema/interface: merge eval + gitignore governance surface updates and keep deterministic whitelist enforcement in init/validate

## [0.38.12](https://github.com/DecapodLabs/decapod/compare/v0.38.11...v0.38.12) - 2026-02-23

### Other

- Refresh README hash in artifact manifest after feature-line split
- Refine feature descriptions in README
- Resolve CHANGELOG merge conflict with master release entries
- Add eval kernel to README feature checklist
- Add eval governance kernel and tighten decapod artifact allowlists

### Other

- schema/interface: add eval governance kernel interfaces, claims, and deterministic proof tests

## [0.38.11](https://github.com/DecapodLabs/decapod/compare/v0.38.10...v0.38.11) - 2026-02-23

### Other

- Tighten generated artifact whitelist and simplify gitignore
- Enforce generated artifact whitelist in init and validate
- Keep generated Dockerfile tracked while ignoring runtime outputs
- Ignore .decapod/generated runtime artifacts

## [0.38.10](https://github.com/DecapodLabs/decapod/compare/v0.38.9...v0.38.10) - 2026-02-23

### Other

- Merge pull request #412 from DecapodLabs/agent/unknown/todo-r_01kj562ftvxcpe8def7gqb8vgb-plus-3-1771863796
- Harden sqlite contention paths and stabilize validate/release checks

## [0.38.9](https://github.com/DecapodLabs/decapod/compare/v0.38.8...v0.38.9) - 2026-02-23

### Other

- add top feature checklist with interfaces pointer

## [0.38.8](https://github.com/DecapodLabs/decapod/compare/v0.38.7...v0.38.8) - 2026-02-23

### Other

- add phase 4 regression and daemonless lifecycle gates

## [0.38.7](https://github.com/DecapodLabs/decapod/compare/v0.38.6...v0.38.7) - 2026-02-23

### Other

- enforce promotion firewall for procedural knowledge writes

## [0.38.6](https://github.com/DecapodLabs/decapod/compare/v0.38.5...v0.38.6) - 2026-02-23

### Fixed

- fix clippy filter-next lint in knowledge promotion test

### Other

- add knowledge promotion firewall ledger command

## [0.38.5](https://github.com/DecapodLabs/decapod/compare/v0.38.4...v0.38.5) - 2026-02-23

### Other

- split fmt clippy and core integration test jobs
- stabilize context capsule CLI tests under CI gates
- add rpc context capsule query operation
- add optional context capsule artifact writes
- add deterministic context capsule query command

## [0.38.4](https://github.com/DecapodLabs/decapod/compare/v0.38.3...v0.38.4) - 2026-02-23

### Other

- enforce workunit verified gate before publish
- *(workunit)* enforce proof recording and status transitions
- *(workunit)* add attach-spec/state and proof-plan primitives

## [0.38.3](https://github.com/DecapodLabs/decapod/compare/v0.38.2...v0.38.3) - 2026-02-23

### Other

- *(workunit)* add init/get/status manifest commands
- add optional artifact integrity gates for new kernel schemas
- *(schema)* add deterministic workunit and context capsule models

## [0.38.2](https://github.com/DecapodLabs/decapod/compare/v0.38.1...v0.38.2) - 2026-02-23

### Other

- *(contract)* pin phase-0 kernel interfaces and embed new docs

## [0.38.1](https://github.com/DecapodLabs/decapod/compare/v0.38.0...v0.38.1) - 2026-02-23

### Other

- Harden daemonless validate startup and lock resilience

## [0.38.0](https://github.com/DecapodLabs/decapod/compare/v0.37.11...v0.38.0) - 2026-02-23

### Added

- *(context)* add scoped constitution query via docs search and rpc

### Other

- *(release)* refresh README hash in artifact manifest
- *(entrypoints)* use file-specific headers for agent files
- move agent guidance out of source comments
- split human README from agent entrypoint contracts

## [0.37.11](https://github.com/DecapodLabs/decapod/compare/v0.37.10...v0.37.11) - 2026-02-23

### Fixed

- *(broker)* replace per-DB mutex with SqlitePool for read/write separation
- *(release)* update README.md sha256 in artifact manifest

### Other

- Merge pull request #383 from DecapodLabs/fix/sqlite-pool-contention
- run rustfmt for sqlite pool contention changes
- update crate description and categories

## [0.37.10](https://github.com/DecapodLabs/decapod/compare/v0.37.9...v0.37.10) - 2026-02-23

### Other

- *(readme)* remove agent-ops line and neutralize research callout

## [0.37.9](https://github.com/DecapodLabs/decapod/compare/v0.37.8...v0.37.9) - 2026-02-22

### Other

- bump OVERRIDE

## [0.37.8](https://github.com/DecapodLabs/decapod/compare/v0.37.7...v0.37.8) - 2026-02-22

### Other

- Merge pull request #377 from DecapodLabs/agent/unknown/todo-r_01kj2c415q0y14c6e1fzncdtjd-1771753844
- Stabilize chaos replay under concurrent todo add contention
- Fix constitution path validators for architecture directives
- Keep architecture directives constitution-only
- Add architecture foundations artifact gate for governed execution

## [0.37.7](https://github.com/DecapodLabs/decapod/compare/v0.37.6...v0.37.7) - 2026-02-22

### Other

- Merge pull request #374 from DecapodLabs/agent/unknown/todo-r_01kj23h4vkwzjs7mze87xkv737-plus-1-1771744859
- stabilize plan-governed test harness under canonical worktree gate
- remove literal non-canonical path examples from agent entrypoints
- relax canonical-worktree checks for validate and negative path mentions
- enforce canonical decapod workspaces and startup sequence

## [0.37.6](https://github.com/DecapodLabs/decapod/compare/v0.37.5...v0.37.6) - 2026-02-22

### Added

- beautify CLI output for init and validate commands

### Fixed

- ignore broken verify_mvp test (fails on master)

## [0.37.5](https://github.com/DecapodLabs/decapod/compare/v0.37.4...v0.37.5) - 2026-02-22

### Other

- Trim runtime deps by replacing chrono/colored/which

### Added

- *(interfaces)* add plan-governed execution contract and typed pushback markers

### Changed

- *(governance)* enforce plan approval/proof-hook readiness in execute/publish/validate paths

## [0.37.4](https://github.com/DecapodLabs/decapod/compare/v0.37.3...v0.37.4) - 2026-02-22

### Added

- *(release)* ship 5 one-shot governance gates for intent convergence

### Other

- Merge pull request #362 from DecapodLabs/agent/unknown/r-01kj1n50qe34xkvq6c30s28np9

## [0.37.3](https://github.com/DecapodLabs/decapod/compare/v0.37.2...v0.37.3) - 2026-02-22

### Added

- auto-acquire session in ensure_session_valid (entrypoint funnel)

## [0.37.2](https://github.com/DecapodLabs/decapod/compare/v0.37.1...v0.37.2) - 2026-02-22

### Other

- Rename LEVIE_GOVERNANCE_AUDIT.md to GOVERNANCE_AUDIT.md
- Update and rename docs/LEVIE_GOVERNANCE_AUDIT to constitution/docs/GOVERNANCE_AUDIT.json

## [0.37.1](https://github.com/DecapodLabs/decapod/compare/v0.37.0...v0.37.1) - 2026-02-22

### Other

- *(audit)* map Levie capability buckets to kernel primitives

## [0.37.0](https://github.com/DecapodLabs/decapod/compare/v0.36.7...v0.37.0) - 2026-02-22

### Other

- Merge pull request #354 from DecapodLabs/agent/unknown/rustify-init-docker-1771726265

## [0.36.7](https://github.com/DecapodLabs/decapod/compare/v0.36.6...v0.36.7) - 2026-02-22

### Added

- add intent refinement requirement for agents

### Fixed

- sync templates with AGENTS.md golden rules

## [0.36.6](https://github.com/DecapodLabs/decapod/compare/v0.36.5...v0.36.6) - 2026-02-22

### Other

- *(container)* model Dockerfile template as schema component

## [0.36.5](https://github.com/DecapodLabs/decapod/compare/v0.36.4...v0.36.5) - 2026-02-22

### Other

- *(constitution)* tighten foundation demands and liveness contract

## [0.36.4](https://github.com/DecapodLabs/decapod/compare/v0.36.3...v0.36.4) - 2026-02-21

### Added

- *(validate)* enforce commit-often dirty file limit

### Other

- Merge pull request #347 from DecapodLabs/agent/unknown/commit-often-mandate-1771715984
- *(validate)* add commit-often gate integration coverage

## [0.36.3](https://github.com/DecapodLabs/decapod/compare/v0.36.2...v0.36.3) - 2026-02-21

### Other

- Merge remote-tracking branch 'origin/master' into agent/unknown/entrypoint-constitution-docs-1771714881

## [0.36.2](https://github.com/DecapodLabs/decapod/compare/v0.36.1...v0.36.2) - 2026-02-21

### Added

- add map and lcm events to flight-recorder timeline
- add worktree exemption for schema commands
- add safe validate diagnostics and contention gate

### Other

- Merge pull request #341 from DecapodLabs/agent/unknown/validate-diagnostics-dedicated-1771713199
- update todo.md with completed items
- Merge branch 'master' into agent/unknown/validate-diagnostics-dedicated-1771713199
- enforce validate diagnostics sanitization

## [0.36.1](https://github.com/DecapodLabs/decapod/compare/v0.36.0...v0.36.1) - 2026-02-21

### Added

- prune stale worktree config sections routinely

### Other

- Merge pull request #342 from DecapodLabs/agent/unknown/worktree-config-cleanup-1771713742

## [0.36.0](https://github.com/DecapodLabs/decapod/compare/v0.35.8...v0.36.0) - 2026-02-21

### Added

- wire LCM/Map into capabilities, schema, and add rebuild command

### Fixed

- KCR trend - all enforced claims have gate mappings (KCR=1.0)
- fmt, clippy, and update KCR trend for new LCM claims

### Other

- Merge pull request #339 from DecapodLabs/feat/lcm-work

## [0.35.8](https://github.com/DecapodLabs/decapod/compare/v0.35.7...v0.35.8) - 2026-02-21

### Added

- add safe validate diagnostics and contention gate

## [0.35.7](https://github.com/DecapodLabs/decapod/compare/v0.35.6...v0.35.7) - 2026-02-21

### Added

- implement Phase 3 LCM + Map operators

## [0.35.6](https://github.com/DecapodLabs/decapod/compare/v0.35.5...v0.35.6) - 2026-02-21

### Other

- Rename PLAYBOOK.md to docs/PLAYBOOK

## [0.35.5](https://github.com/DecapodLabs/decapod/compare/v0.35.4...v0.35.5) - 2026-02-21

### Other

- Remove top-level non-essential docs and purge non-Rust shim code

## [0.35.4](https://github.com/DecapodLabs/decapod/compare/v0.35.3...v0.35.4) - 2026-02-21

### Added

- add coplayer policy tightening gate + instruction stack hardening

### Fixed

- update artifact manifest SHA256 for README.md

## [0.35.3](https://github.com/DecapodLabs/decapod/compare/v0.35.2...v0.35.3) - 2026-02-21

### Other

- Speed up RPC suite and split CI test load
- Harden validate lock handling and RPC suite contention retries

## [0.35.2](https://github.com/DecapodLabs/decapod/compare/v0.35.1...v0.35.2) - 2026-02-21

### Added

- enforce provenance manifest validity in release check
- harden control-plane contracts and bound validate termination

### Fixed

- keep CLAUDE template in sync with root entrypoint
- *(ci)* raise health validate timeout and refresh KCR trend
- satisfy CLAUDE line gate and self-heal knowledge schema in validate

### Other

- drop non-rust SDK shims and keep interop rust-native

## [0.35.1](https://github.com/DecapodLabs/decapod/compare/v0.35.0...v0.35.1) - 2026-02-21

### Added

- harden control-plane contracts and bound validate termination

### Fixed

- keep CLAUDE template in sync with root entrypoint
- *(ci)* raise health validate timeout and refresh KCR trend
- satisfy CLAUDE line gate and self-heal knowledge schema in validate

## [0.35.0](https://github.com/DecapodLabs/decapod/compare/v0.34.0...v0.35.0) - 2026-02-21

### Other

- remove unused code and deprecated modules

## [0.34.0](https://github.com/DecapodLabs/decapod/compare/v0.33.0...v0.34.0) - 2026-02-21

### Other

- remove unused code and add tests

## [0.33.0](https://github.com/DecapodLabs/decapod/compare/v0.32.4...v0.33.0) - 2026-02-21

### Added

- add secret redaction, gatekeeper CLI, and doctor preflight checks

### Other

- Merge pull request #315 from DecapodLabs/feat/oneshot-batch

## [0.32.4](https://github.com/DecapodLabs/decapod/compare/v0.32.3...v0.32.4) - 2026-02-20

### Other

- remove plankton bash hooks - keep multi-language validation

## [0.32.3](https://github.com/DecapodLabs/decapod/compare/v0.32.2...v0.32.3) - 2026-02-20

### Added

- add Dockerfile template that explodes to .decapod/generated/

## [0.32.2](https://github.com/DecapodLabs/decapod/compare/v0.32.1...v0.32.2) - 2026-02-20

### Added

- add multi-language tooling gates and config protection to validation

## [0.32.1](https://github.com/DecapodLabs/decapod/compare/v0.32.0...v0.32.1) - 2026-02-20

### Added

- integrate Plankton write-time enforcement into Decapod

## [0.32.0](https://github.com/DecapodLabs/decapod/compare/v0.31.1...v0.32.0) - 2026-02-20

### Other

- added to ai category
- Fix clippy warnings and simplify lineage validation
- Add ObligationNode test suite
- Phase 1: Enforce derived completion in ObligationNode

## [0.31.1](https://github.com/DecapodLabs/decapod/compare/v0.31.0...v0.31.1) - 2026-02-20

### Added

- *(core)* implement ObligationNode governance-native primitive

### Other

- Merge pull request #303 from DecapodLabs/feat/R_01KHY5A2HF1F8P50FQZB2HBC2A/obligation-primitive
- Add architecture memo: filesystem task abstraction decision

## [0.31.0](https://github.com/DecapodLabs/decapod/compare/v0.30.0...v0.31.0) - 2026-02-20

### Fixed

- *(verify)* strip elapsed timing from validate output before hashing
- revert schema determinism parallelization to avoid shared state conflicts

### Other

- fix fmt and clippy warnings, fix test compilation
- *(validate)* add --verbose timing and parallelize expensive gates

## [0.30.0](https://github.com/DecapodLabs/decapod/compare/v0.29.6...v0.30.0) - 2026-02-20

### Added

- *(core)* implement gatekeeper safety gates and co-player inference

### Other

- fix formatting in coplayer and gatekeeper

## [0.29.6](https://github.com/DecapodLabs/decapod/compare/v0.29.5...v0.29.6) - 2026-02-20

### Fixed

- speed up validation

### Other

- add governance kernel architecture review (codex_analysis.md)

## [0.29.5](https://github.com/DecapodLabs/decapod/compare/v0.29.4...v0.29.5) - 2026-02-20

### Added

- improve trace/docs integration and validation workflows

### Fixed

- guard knowledge migration against concurrent table creation race

### Other

- Merge branch 'master' into agent/unknown/task-1771394863

## [0.29.4](https://github.com/DecapodLabs/decapod/compare/v0.29.3...v0.29.4) - 2026-02-19

### Other

- update CHANGELOG with packaging fix

### Fixed

- *(packaging)* add missing symlink target and exclude test fixtures from crate

## [0.29.3](https://github.com/DecapodLabs/decapod/compare/v0.29.2...v0.29.3) - 2026-02-19

### Added

- *(state_commit)* implement STATE_COMMIT v1 protocol

## [0.29.2](https://github.com/DecapodLabs/decapod/compare/v0.29.1...v0.29.2) - 2026-02-19

### Added

- *(claims)* add KCR evidence gate test and trend baseline

### Fixed

- use rfind instead of filter().next_back() for clippy

## [0.29.1](https://github.com/DecapodLabs/decapod/compare/v0.29.0...v0.29.1) - 2026-02-19

### Added

- *(broker,flight-recorder)* crash consistency and governance timeline

## [0.29.0](https://github.com/DecapodLabs/decapod/compare/v0.28.12...v0.29.0) - 2026-02-19

### Added

- harvest knowledge lifecycle, broker audit, health cleanup, and CI health from stale branches

### Fixed

- *(ci)* skip git worktree gates in CI health job
- *(tests)* resolve agent_rpc_suite flake and chaos_replay IOERR
- *(federation)* eliminate drift window and downgrade determinism gates

## [0.28.12](https://github.com/DecapodLabs/decapod/compare/v0.28.11...v0.28.12) - 2026-02-18

### Fixed

- *(workspace)* implement publish and wire --container flag for constitution parity

## [0.28.11](https://github.com/DecapodLabs/decapod/compare/v0.28.10...v0.28.11) - 2026-02-18

### Other

- Fix typo in README.md

## [0.28.10](https://github.com/DecapodLabs/decapod/compare/v0.28.9...v0.28.10) - 2026-02-18

### Other

- Update README with constitution info and typo fix
- *(readme)* add research links, proof-gate example, context philosophy

## [0.28.9](https://github.com/DecapodLabs/decapod/compare/v0.28.8...v0.28.9) - 2026-02-18

### Other

- *(readme)* add research links, proof-gate example, validate output

## [0.28.8](https://github.com/DecapodLabs/decapod/compare/v0.28.7...v0.28.8) - 2026-02-18

### Fixed

- *(clippy)* resolve denied lint violations
- *(tests)* acquire session before validate in rpc suite
- *(validate)* require session password before worktree gate

### Other

- *(fmt)* apply rustfmt-normalized ordering and wrapping

## [0.28.7](https://github.com/DecapodLabs/decapod/compare/v0.28.6...v0.28.7) - 2026-02-18

### Fixed

- *(ci)* restore session-first gating and thin-file threshold alignment
- *(ci)* stabilize rpc suite and ensure schema init on startup
- *(tests)* harden schema bootstrap and parallel trace assertions
- resolve -D warnings failures blocking tests

### Other

- Merge branch 'master' into agent/codex/r-01khqw3kvtbtpzmchtq7s9azmn
- *(gitignore)* ignore generated awareness artifacts
- *(constitution)* add testing and ci/cd methodology guides

## [0.28.6](https://github.com/DecapodLabs/decapod/compare/v0.28.5...v0.28.6) - 2026-02-18

### Other

- *(release)* add manual dispatch mode for release-pr

## [0.28.5](https://github.com/DecapodLabs/decapod/compare/v0.28.4...v0.28.5) - 2026-02-18

### Other

- *(readme)* add Ko-fi callout, emoji polish, and linked file refs

## [0.28.4](https://github.com/DecapodLabs/decapod/compare/v0.28.3...v0.28.4) - 2026-02-18

### Other

- Enforce constitutional bootstrap and todo-scoped worktrees

## [0.28.3](https://github.com/DecapodLabs/decapod/compare/v0.28.2...v0.28.3) - 2026-02-18

### Added

- enforce strict agent dependency and automated initialization

## [0.28.2](https://github.com/DecapodLabs/decapod/compare/v0.28.1...v0.28.2) - 2026-02-18

### Added

- implement mandatory todo enforcement for agents

## [0.28.1](https://github.com/DecapodLabs/decapod/compare/v0.28.0...v0.28.1) - 2026-02-18

### Added

- enforce worktree path and add to .gitignore

## [0.28.0](https://github.com/DecapodLabs/decapod/compare/v0.27.0...v0.28.0) - 2026-02-18

### Added

- implement on-demand container sandboxing for worktrees
- enable agent-invoked git worktrees and isolation mandates

## [0.27.0](https://github.com/DecapodLabs/decapod/compare/v0.26.3...v0.27.0) - 2026-02-18

### Added

- promote todo to core control plane

## [0.26.3](https://github.com/DecapodLabs/decapod/compare/v0.26.2...v0.26.3) - 2026-02-18

### Added

- automate database normalization and entrypoint blending

## [0.26.2](https://github.com/DecapodLabs/decapod/compare/v0.26.1...v0.26.2) - 2026-02-18

### Added

- consolidate fragmented sqlite databases into 4 core bins

## [0.26.1](https://github.com/DecapodLabs/decapod/compare/v0.26.0...v0.26.1) - 2026-02-18

### Added

- implement local trace sink and binding transparency

## [0.26.0](https://github.com/DecapodLabs/decapod/compare/v0.25.5...v0.26.0) - 2026-02-17

### Added

- implement deterministic agent-facing RPC interface

## [0.25.5](https://github.com/DecapodLabs/decapod/compare/v0.25.4...v0.25.5) - 2026-02-17

### Other

- fresh .decapod init

## [0.25.4](https://github.com/DecapodLabs/decapod/compare/v0.25.3...v0.25.4) - 2026-02-17

### Other

- *(init)* make init instant by deferring DB setup to runtime

## [0.25.3](https://github.com/DecapodLabs/decapod/compare/v0.25.2...v0.25.3) - 2026-02-17

### Other

- *(readme)* clarify platform-agnostic operating model
- *(readme)* add high-level ascii architecture model
- *(readme)* sharpen positioning and differentiate value
- *(readme)* hint assurance model and capability surface
- *(readme)* remove demo gif and tighten public positioning

## [0.25.2](https://github.com/DecapodLabs/decapod/compare/v0.25.1...v0.25.2) - 2026-02-17

### Added

- *(init)* bootstrap schema-only stores and enforce workspace isolation

### Other

- release v0.25.1

## [0.25.1](https://github.com/DecapodLabs/decapod/compare/v0.25.0...v0.25.1) - 2026-02-17

### Added

- *(init)* bootstrap schema-only stores and enforce workspace isolation

## [0.25.0](https://github.com/DecapodLabs/decapod/compare/v0.24.0...v0.25.0) - 2026-02-17

### Added

- *(governance)* add weights and balances enforcement

### Other

- remove health check job
- add DECAPOD_SESSION_PASSWORD env var for health check
- add DECAPOD_CONTAINER=1 for GitHub Actions health check

## [0.24.0](https://github.com/DecapodLabs/decapod/compare/v0.23.10...v0.24.0) - 2026-02-17

### Other

- *(release)* set release-plz allow_dirty to boolean
- *(release)* allow runtime session dirt in release-plz

## [0.23.10](https://github.com/DecapodLabs/decapod/compare/v0.23.9...v0.23.10) - 2026-02-17

### Other

- README.md and lingering file catchup

## [0.23.9](https://github.com/DecapodLabs/decapod/compare/v0.23.8...v0.23.9) - 2026-02-17

### Other

- ignore session files in .decapod/generated/sessions/
- route policy.rs DB access through DbBroker

## [0.23.8](https://github.com/DecapodLabs/decapod/compare/v0.23.7...v0.23.8) - 2026-02-17

### Fixed

- add agent.session.cleanup event handler in todo rebuild

## [0.23.7](https://github.com/DecapodLabs/decapod/compare/v0.23.6...v0.23.7) - 2026-02-17

### Other

- automated container updates

## [0.23.6](https://github.com/DecapodLabs/decapod/compare/v0.23.5...v0.23.6) - 2026-02-17

### Other

- Add demo image to README

## [0.23.5](https://github.com/DecapodLabs/decapod/compare/v0.23.4...v0.23.5) - 2026-02-17

### Other

- verify docker workspace

## [0.23.4](https://github.com/DecapodLabs/decapod/compare/v0.23.3...v0.23.4) - 2026-02-17

### Added

- persist worktrees, auto-push branch, create PR after container

### Fixed

- remove needless as_deref calls

## [0.23.3](https://github.com/DecapodLabs/decapod/compare/v0.23.2...v0.23.3) - 2026-02-17

### Added

- code factory
- code factory

## [0.23.2](https://github.com/DecapodLabs/decapod/compare/v0.23.1...v0.23.2) - 2026-02-17

### Added

- code factory
- code factory
- code factory
- code factory
- code factory
- code factory
- code factory
- code factory
- code factory
- code factory

## [0.23.1](https://github.com/DecapodLabs/decapod/compare/v0.23.0...v0.23.1) - 2026-02-17

### Added

- workspace enhancements

## [0.23.0](https://github.com/DecapodLabs/decapod/compare/v0.22.0...v0.23.0) - 2026-02-16

### Other

- Change output filename and clean up commands
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- *(demo)* refresh decapod VHS GIF with local build
- README uplift
- rebake vhs demo in /tmp/studio
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift
- README uplift

## [0.22.0](https://github.com/DecapodLabs/decapod/compare/v0.21.0...v0.22.0) - 2026-02-16

### Added

- gitainers fixes
- gitainers fixes
- gitainers fixes
- gitainers fixes
- gitainers fixes
- gitainers fixes
- gitainers fixes

### Other

- sync container plugin state
- move readiness docs to dev/ (force track) and remove docs dir
- *(readiness)* record final ship decision with timestamp and provenance
- *(readiness)* finalize production-readiness package and proof gate

## [0.21.0](https://github.com/DecapodLabs/decapod/compare/v0.20.0...v0.21.0) - 2026-02-16

### Added

- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- gitainers
- require gh auth for automated PR creation
- gitainers
- gitainers
- gitainers

## [0.20.0](https://github.com/DecapodLabs/decapod/compare/v0.19.5...v0.20.0) - 2026-02-16

### Added

- x
- x
- x
- x
- x
- x
- x
- x
- x
- x
- x
- x
- x

### Other

- Merge branch 'master' into ahr/auto-schema-migrate

## [0.19.5](https://github.com/DecapodLabs/decapod/compare/v0.19.4...v0.19.5) - 2026-02-16

### Added

- gitainer envs

## [0.19.4](https://github.com/DecapodLabs/decapod/compare/v0.19.3...v0.19.4) - 2026-02-16

### Added

- gitainer envs
- gitainer envs
- gitainer envs

## [0.19.3](https://github.com/DecapodLabs/decapod/compare/v0.19.2...v0.19.3) - 2026-02-16

### Added

- task dependencies

## [0.19.2](https://github.com/DecapodLabs/decapod/compare/v0.19.1...v0.19.2) - 2026-02-16

### Added

- task dependencies
- task dependencies
- task dependencies
- task dependencies

## [0.19.1](https://github.com/DecapodLabs/decapod/compare/v0.19.0...v0.19.1) - 2026-02-16

### Added

- x

## [0.19.0](https://github.com/DecapodLabs/decapod/compare/v0.18.0...v0.19.0) - 2026-02-16

### Added

- x
- x
- x

## [0.18.0](https://github.com/DecapodLabs/decapod/compare/v0.17.0...v0.18.0) - 2026-02-16

### Added

- autonomy lineage loop
- autonomy lineage loop

## [0.17.0](https://github.com/DecapodLabs/decapod/compare/v0.16.1...v0.17.0) - 2026-02-16

### Added

- reflex
- reflex
- reflex
- reflex
- reflex

## [0.16.1](https://github.com/DecapodLabs/decapod/compare/v0.16.0...v0.16.1) - 2026-02-16

### Added

- broker enhancements
- broker enhancements
- broker enhancements
- broker enhancements
- broker enhancements
- broker enhancements

### Other

- 60+ validation checks
- validation improvement
- Merge branch 'master' into ahr/control-plane-broker-risk-lineage

## [0.16.0](https://github.com/DecapodLabs/decapod/compare/v0.15.2...v0.16.0) - 2026-02-16

### Added

- *(control-plane)* stabilize broker envelope and add chaos replay gate

## [0.15.2](https://github.com/DecapodLabs/decapod/compare/v0.15.1...v0.15.2) - 2026-02-16

### Added

- human-in-the-loop
- human-in-the-loop

## [0.15.1](https://github.com/DecapodLabs/decapod/compare/v0.15.0...v0.15.1) - 2026-02-16

### Added

- todo trust grants
- todo trust grants

## [0.15.0](https://github.com/DecapodLabs/decapod/compare/v0.14.1...v0.15.0) - 2026-02-16

### Added

- better todo verification
- better todo verification
- better todo verification

## [0.14.1](https://github.com/DecapodLabs/decapod/compare/v0.14.0...v0.14.1) - 2026-02-16

### Added

- better testing

## [0.14.0](https://github.com/DecapodLabs/decapod/compare/v0.13.0...v0.14.0) - 2026-02-16

### Added

- constitutional control surface optimizations
- constitutional control surface optimizations
- constitutional control surface optimizations
- constitutional control surface optimizations
- constitutional control surface optimizations

## [0.13.0](https://github.com/DecapodLabs/decapod/compare/v0.12.1...v0.13.0) - 2026-02-15

### Added

- better updates

## [0.12.1](https://github.com/DecapodLabs/decapod/compare/v0.12.0...v0.12.1) - 2026-02-15

### Added

- decision queries
- decision queries
- decision queries
- decision queries
- decision queries
- decision queries
- decision queries
- decision queries

## [0.12.0](https://github.com/DecapodLabs/decapod/compare/v0.11.2...v0.12.0) - 2026-02-15

### Added

- additional fixes
- additional fixes
- additional fixes
- additional fixes
- additional fixes
- additional fixes
- additional fixes

### Other

- fix 429 crates.io backoff

## [0.11.2](https://github.com/DecapodLabs/decapod/compare/v0.11.1...v0.11.2) - 2026-02-15

### Other

- init clarification

## [0.11.1](https://github.com/DecapodLabs/decapod/compare/v0.11.0...v0.11.1) - 2026-02-15

### Other

- fmt

## [0.11.0](https://github.com/DecapodLabs/decapod/compare/v0.10.0...v0.11.0) - 2026-02-15

### Added

- *(todo)* implement multi-agent task ownership system (v0.10.0)

## [0.10.0](https://github.com/DecapodLabs/decapod/compare/v0.9.0...v0.10.0) - 2026-02-15

### Added

- todo and federation determinism

## [0.9.0](https://github.com/DecapodLabs/decapod/compare/v0.8.1...v0.9.0) - 2026-02-15

### Added

- federation
- federation

## [0.8.1](https://github.com/DecapodLabs/decapod/compare/v0.8.0...v0.8.1) - 2026-02-15

### Added

- knowledge graph
- knowledge graph

## [0.8.0](https://github.com/DecapodLabs/decapod/compare/v0.7.0...v0.8.0) - 2026-02-15

### Added

- multi-agent todo
- multi-agent todo schema

### Fixed

- *(schemas)* satisfy clippy doc comment spacing
- *(todo)* resolve CI fmt and duplicate type errors

### Other

- Merge branch 'master' into ahr/work

## [0.7.0](https://github.com/DecapodLabs/decapod/compare/v0.6.9...v0.7.0) - 2026-02-15

### Added

- multi-user schema
- mult-agent

## [0.6.9](https://github.com/DecapodLabs/decapod/compare/v0.6.8...v0.6.9) - 2026-02-15

### Other

- Contributing doc

## [0.6.8](https://github.com/DecapodLabs/decapod/compare/v0.6.7...v0.6.8) - 2026-02-15

### Added

- MEMORY + KNOWLEDGE refinement

## [0.6.7](https://github.com/DecapodLabs/decapod/compare/v0.6.6...v0.6.7) - 2026-02-15

### Added

- control surface opacity

## [0.6.6](https://github.com/DecapodLabs/decapod/compare/v0.6.5...v0.6.6) - 2026-02-15

### Added

- validation override for updates
- validation override for updates

## [0.6.5](https://github.com/DecapodLabs/decapod/compare/v0.6.4...v0.6.5) - 2026-02-15

### Added

- source code restructure
- constitution cleanup

### Other

- apply rustfmt module ordering

## [0.6.4](https://github.com/DecapodLabs/decapod/compare/v0.6.3...v0.6.4) - 2026-02-15

### Other

- entrypoint
- fix formatting in validate.rs
- entrypoint
- entrypoint

## [0.6.3](https://github.com/DecapodLabs/decapod/compare/v0.6.2...v0.6.3) - 2026-02-15

### Other

- improve release workflow to sync version file with Cargo.toml

## [0.6.2](https://github.com/DecapodLabs/decapod/compare/v0.6.1...v0.6.2) - 2026-02-14

### Other

- improve release workflow to sync version file with Cargo.toml

## [0.6.1](https://github.com/DecapodLabs/decapod/compare/v0.6.0...v0.6.1) - 2026-02-14

### Fixed

- clippy redundant closure warning

### Other

- fix import ordering for cargo fmt
- fix import ordering for CI formatting
- fix formatting and update release workflow
- finalizing versioning
- finalizing versioning
- finalizing versioning

## [0.6.0](https://github.com/DecapodLabs/decapod/compare/v0.5.2...v0.6.0) - 2026-02-14

### Other

- fixing versioning
- fixing versioning
- README
- README

## [0.5.2](https://github.com/DecapodLabs/decapod/compare/v0.5.1...v0.5.2) - 2026-02-14

### Other

- README
- REAME

## [0.5.1](https://github.com/DecapodLabs/decapod/compare/v0.5.0...v0.5.1) - 2026-02-14

### Added

- enhancements
- enhancements

## [0.5.0](https://github.com/DecapodLabs/decapod/compare/v0.4.0...v0.5.0) - 2026-02-14

### Added

- restructure constitution with proper architectural layers

### Fixed

- update validation to check for methodology/ARCHITECTURE instead of specs/ARCHITECTURE

## [0.4.0](https://github.com/DecapodLabs/decapod/compare/v0.3.3...v0.4.0) - 2026-02-14

### Added

- add `decapod qa gatling` command with native Rust test harness

### Other

- Merge pull request #110 from DecapodLabs/ahr/work
- fix rustfmt formatting in lib.rs
- add CLI gatling test and full regression audit

## [0.3.3](https://github.com/DecapodLabs/decapod/compare/v0.3.2...v0.3.3) - 2026-02-14

### Other

- stop managing CODEX.md in init cleanup lists

## [0.3.2](https://github.com/DecapodLabs/decapod/compare/v0.3.1...v0.3.2) - 2026-02-14

### Added

- **Task claiming and release**: New `decapod todo claim` and `decapod todo release` commands enable agents to claim tasks for active work, preventing coordination conflicts
- **Smart auto-assignment by category**: When creating tasks, system automatically assigns them to agents already working in the same category (inferred from title/tags)
- **Task assignment tracking**: Added `assigned_to` and `assigned_at` fields to task schema for visibility into who's working on what
- **Category-based agent routing**: Tasks are intelligently routed to the appropriate agent based on category affinity and existing work allocation

### Changed

- Bumped TODO schema version to 7 with automatic migration
- Enhanced task.add events with category inference and auto-assignment metadata
- Updated Task struct and all SQL queries to include assignment fields

## [0.3.1](https://github.com/DecapodLabs/decapod/compare/v0.3.0...v0.3.1) - 2026-02-14

### Other

- Merge pull request #101 from DecapodLabs/ahr/work

## [0.3.0](https://github.com/DecapodLabs/decapod/compare/v0.2.2...v0.3.0) - 2026-02-14

### Added

- consolidate CLI migration into grouped command architecture
- add summary and autonomy subcommands to health module

### Fixed

- update CI workflow to use new health summary command
- resolve CI regressions for verify fmt, schema test, and watcher command
- resolve clippy manual_map warning in verify.rs

### Other

- update README subsystems section with new CLI structure
- run cargo fmt for formatting consistency
- update constitution with new CLI command structure

## [0.2.2](https://github.com/DecapodLabs/decapod/compare/v0.2.1...v0.2.2) - 2026-02-14

### Added

- lock down entrypoint correctness and add verification subsystem

### Other

- run cargo fmt for formatting consistency

## [0.2.1](https://github.com/DecapodLabs/decapod/compare/v0.2.0...v0.2.1) - 2026-02-13

### Added

- deploy all 5 agent entrypoints and enforce 4 invariants
- rewrite agent entrypoints as engineering organization metaphor

### Fixed

- rewrite agent entrypoints as thin routing shims

### Other

- untrack generated entrypoint files
- run cargo fmt for consistent formatting

## [0.2.0](https://github.com/DecapodLabs/decapod/compare/v0.1.18...v0.2.0) - 2026-02-13

### Added

- [**breaking**] migrate to release-plz for automated releases
- autotag
- autotag
- autotag
- autotag
- autotag
- autotag
- autotag
- readme screenshots
- autotag
- autotag
- autotag
- autotag
- readme video
- readme video
- readme video
- readme video
- autotag
- ui, todo, etc
- readme video

### Fixed

- use GitHub App token for PR creation
- correct auto-tag and push-tag workflow sequence
- add push-tag for bump PR merge
- remove auto-PR creation, push branch+tag for manual merge

### Other

- reset version to 0.1.18 (last published on crates.io)
- reset version to 0.1.19 for release-plz
- update Cargo.lock for v0.1.19
- bump version to v0.1.19
- add GitHub App setup instructions for auto-tag workflow
- Update Cargo.toml
- bump version to v0.1.19
- Update Cargo.toml
- bump version to v0.1.19
- bump version to v0.1.19
- bump version to v0.1.19
- bump version to v0.1.19
