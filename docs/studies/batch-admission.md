# Eight-head admission study (#2636 → #2637 → #2638)

**Decision: continue offline qualification only.** Keep serial admission. One
candidate reduced repeated integration work in the controlled case. The history
sample does not establish that generated churn dominates hosted cost, and
the current forge contract does not establish atomic publication authority.

## Historical control

The merge of release #2629 at `0373797c028350bafe7a51ff98a2c50c22f14db7`
advanced Cargo to 0.198.0 from parent `5f593e199`. Only Cargo.toml, Cargo.lock
and CHANGELOG.md changed. The four entrypoint headers and Dockerfile remained
at 0.197.0, consistent with .github/workflows/release.yml lines 120–123 and
#1167. The installed tool observed during this study was 0.198.0. Historical
runner binaries and individual generation times were unavailable.

The 150 Actions runs returned for 2026-12-21 07:24:46–15:10:13 UTC
(edge IDs 50750973388 and 50830558641) included 15 distinct agent tips.
Five had both push and pull_request runs with five common workflow names
each. These 25 same-name pairs have distinct event contracts. Counts cannot
establish redundant execution, elapsed compute or billed minutes. #2399's
serial handoff is context, not a timing baseline.

* `0a9849bb6..3a5da2297` changed Docker pins and governance on the #2631
  branch. Subsequent `2a620e921` and `5584c78fc` changed only governance.
  Push run examples include 50826451474, 50827003558 and 50828954974.
* `618b3942f..162a6a0d1` changed spec attestations, manifest and governance.
  The preceding update also changed a Rust test. On the docs branch
  `01f26d657..f73878c67` was a governance change. All four 0.198.0
  entrypoint fingerprints at the latter tip matched regeneration from the
  release boundary bodies.
* `4cc4daaca` (#2635) and `5584c78fc` both descend from #2629.
  Their merge conflicts include governance, manifest and eight specs.
  Both add different authored paragraphs at line one of ARCHITECTURE.md.
  A pin resolver must leave that conflict to authors. The accepted base
  advanced to `737606f29` during the investigation.

Recheck with `git diff --stat 0373797c0^1 0373797c0`,
`git diff 0373797c0 f73878c67 -- AGENTS.md` and
`git merge-tree --write-tree --name-only 4cc4daaca 5584c78fc`
(the conflict returns 1). The latter two need the original branch objects.
For run history use `gh run list --created '2026-12-21T07:24:46Z..2026-12-21T15:10:13Z' --limit 150 --json headSha,headBranch,event,workflowName,databaseId,createdAt`,
group agent branches by SHA, and intersect event workflow names. Retention
and later updates can change availability.

## Repeat offline

Use Python 3.9+, Git with SSH signing, OpenSSH and a checkout containing
the #2629 object. From the project root run

```sh
python3 -B tests/batch_admission/replay.py
python3 -B -m unittest discover -s tests/batch_admission -v
```

Each run creates a private temporary Git repository with no remote, a
disposable signer, fixed dates and a signed base containing the five real
release projections. Eight synthetic PR tips fork that same commit. Two
also carry identical regenerated projections. Each adds a service port and
its authored contract. The signer is shared by the lab. Custody generations
and approvals are fixture observations. Neither represents a live identity.
Commit IDs change with the key. JSON records the ordered manifest, exact
parents, policy and generator hashes, member receipts, candidate, tree,
raw diff and checks. Keep these outputs private. Reproduction compares trees
and predicates within a run, without exporting keys.

The first #2636 pilot used signed no-fast-forward merges. Clean serial and
batch validation took 7.83 and 2.56 seconds respectively with identical
trees, eight member checks, five changed pin files and zero repushes each.
That justified testing a stricter single writer. The following paired rerun
uses the same final assembler and validation rules for both strategies.
Seconds are one local observation on macOS with Git 2.54 and Python 3.9.6.
All heads arrive together. Mean readiness measures elapsed time to each
accepted fixture verdict, excluding setup and provider publication.

| Scenario | Passes / retries | Reconciliations / file writes | Member checks | Elapsed s | Mean ready s | Validation s / contribution |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Serial | 8 / 0 | 8 / 5 | 8 | 8.50 | 4.29 | 0.610 |
| Batch | 1 / 0 | 1 / 5 | 8 | 4.13 | 3.97 | 0.143 |
| Serial with release | 9 / 1 | 9 / 10 | 9 | 9.09 | 4.96 | 0.630 |
| Batch with release | 2 / 1 | 2 / 10 | 16 | 8.32 | 8.16 | 0.287 |

All four runs preserved the eight branch tips. Both strategies reached
`48a51186fbb4c618b23d0ad007fc8dd42973a25f` clean and
`96520888ecb77968a6f3e525424f5d906aba9415` after a simulated 0.199.0
release invalidated the first candidate. The race increased mean batch
latency. Serial integration already inherits the first refresh, so the
benefit is fewer passes, with no observed reduction in changed files.
CI minutes and real queue wait are unknown.

## Scope of proof

The assembler accepts only the fixture grammar. It verifies signed direct
parents, exact review and lease observations, regular files, source/spec
agreement, ordered dependencies and canonical generated bytes before
importing material. One writer renders the four release headers and two
Docker arguments. A second rendering checks equality without writing.
A signed multi-parent commit retains all original tips. Full fixture
validation checks the exact parent vector, signatures, manifest, tree
contents and port uniqueness. Two equal ports fail together. Diagnosis
uses at most three additional validations for independent halves and their
union. A cross-cut dependency stops diagnosis. No split is published.

Real worktrees also require canonical spec attestations, manifest, review
bindings, task custody and journal reconciliation. This lab rejects those
unmodeled edits. It cannot substitute for the repository's generator,
`decapod validate`, `PublicationReadiness` or a provider-authenticated
observation. In src/decapod/core/source_merge_verdict.rs the separate
`shadow_batch_evidence` comparison uses the #2248 evaluator on the exact
source candidate and rejects changed member receipts, ambiguous required
jobs and incomplete rules. It consumes trusted observations and returns
only a diagnostic digest. There is no bridge from lab receipts to production.

## Publication and recovery

The disposable provider rejects ordinary pushes. Its owner uses a
[Git ref transaction](https://git-scm.com/docs/git-update-ref) to verify
the expected base, each PR tip and a single observation generation binding
review, policy, custody, proof and lease. The owner must advance that
generation for every authority change. While locks are held it checks
expiry and commits the candidate and acceptance record together. Two
synchronized workers contend for that transition. The exercise covers
acknowledgement loss after success, not a storage failure during Git's
individual ref writes. Git readers may see partial updates. Treat a missing
record or inconsistent ancestry as unresolved.

[GitHub's merge endpoint](https://docs.github.com/en/rest/pulls/pulls#merge-a-pull-request)
can condition on the PR head. It exposes no joint expected-base, exact
resulting tree, constituent review or custody comparison. The
[ref update endpoint](https://docs.github.com/en/rest/git/refs#update-a-reference)
does not supply these guarantees either. Never replace protection with
a read followed by a merge, a force push or an administrative override.
An external protected forge, independent signer trust, actual per-PR
review enforcement and real closure remain unqualified.

To drain, stop issuing tickets, rotate the observation generation and let
in-flight transactions settle. Read the accepted ref and record before
retrying. For an accepted candidate, verify its exact tree, signed ancestry,
reviewed tips and custody generations. Reconcile only still-matching heads,
idempotently. For an unchanged base without a record, reacquire authority
and revalidate. For a moved base or release, discard stale aggregate proof,
retain independent heads and reassemble only if compatible. Quarantine
inconsistent records. Return unaccepted PRs to serial validation. Never
rewind an accepted branch. Reverting accepted material requires ordinary
reviewed changes. Production activation remains absent pending review.

## Live activation decision after release #2639

On 2026-12-21 at 17:27–17:28 UTC, the protected target was
`6eddac8c866070458b38312ca55d5c80e5231f22` before and after the probe.
All open PRs to master were observed twice. GitHub verified the signatures
of all 43 PR commits. No contributor ref was updated. No aggregate was
eligible for validation or acceptance, so time per accepted PR is undefined.

| PR | Observed tip | Verified commits | Integration result |
| --- | --- | ---: | --- |
| #2634 | `667129b1914777411629db7c37748d291d1fcbbc` | 19 | Clean merge tree, behind base, review required |
| #2484 | `4e3ff00de27cca60d246c7ef8706038ea9c8bde3` | 8 | Conflicts in action admission and its test, review required |
| #2482 | `2f6e2843a522c9e81b37b1da7a4fa4736b911452` | 16 | Conflicts in governance, checkpoint history, source provenance and tests, review required |

Reproduce the observations with read-only GitHub access and the named Git
objects. Treat changed heads or base as a new observation.

```sh
gh pr list --base master --json number,headRefOid,reviewDecision,mergeStateStatus
gh api repos/DecapodLabs/decapod/rules/branches/master
for n in 2634 2484 2482; do
  gh api --paginate "repos/DecapodLabs/decapod/pulls/$n/commits?per_page=100" \
    --jq '.[] | [.sha, .commit.verification.verified] | @tsv'
done
gh api graphql -f query='query { merge:__type(name:"MergePullRequestInput"){inputFields{name}} queue:__type(name:"EnqueuePullRequestInput"){inputFields{name}} }'
gh api graphql -f query='query { __type(name:"RefUpdate"){inputFields{name description}} }'
```

Run `git merge-tree --write-tree --name-only <base> <tip>` for each row
in a disposable object store. Ignore generated conflicts only after trusted
regeneration, never by selecting one side wholesale.

Active rulesets 12701816 and 28735085 protect master. They require signed
commits, one approving review and strict checks for Tests (core) and
Supabase consumer (offline fixtures) from App 15368. They leave the #2248
integration check outside the required set. No workflow consumes
[merge group events](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue).
The live GraphQL merge and enqueue inputs offer `expectedHeadOid`.
`RefUpdate` offers both `beforeOid` and `afterOid`, which can guard the
ref transition, but cannot also predicate it on individual review and task
generations. A direct update would lose the protected PR contract. Independent
approvals on a combined PR cannot stand in for the constituent approvals.
Keep serial admission until a trusted enforcement point can perform all
comparisons together and a protected end-to-end trial succeeds.

### Recheck on the successor base

At 19:12 UTC on December 21, #2634 had merged separately at
`daa9f281608b9e6e28a3657b0cb3b9e2aa2d32ba`. The previous three-head
observation was no longer applicable. Repeating the inventory and merge
checks on that exact base found both remaining tips unchanged. Both still
required review and conflicted in the source paths described above.
The required check set remained the same. No batch was admitted.

### Release #2640 and the publication boundary

On December 22 at 00:04 UTC, master was
`06c2889d6d691568abc0ebf15ecca1a89222415f`. Release #2640 advanced Cargo
and the changelog. Both remaining source tips in the table were unchanged.
GitHub classified both as conflicting and requiring review. The live merge
and enqueue inputs still exposed only a head precondition. No eligible
cohort existed, and no protected publication was attempted.

The last paired eight-head fixture on the pre-release checkout measured
13.156 versus 1.998 seconds of validation, 24.711 versus 7.557 seconds
elapsed, and eight versus one reconciliation passes, serial first. Each
wrote five files and required zero contributor repushes. In the release race
each retried once and wrote ten files. Batching increased mean ready time
from 9.149 to 11.455 seconds in that race. These are local fixture timings.

[Hosted push CI](https://github.com/DecapodLabs/decapod/actions/runs/50900942365)
on `ed221db87` had 38 successful jobs, four skips and two cancellations.
The Docker job timed out and the macOS job never acquired a runner.
Deploy Docs was inactive. That attempt supplies no publication proof.
