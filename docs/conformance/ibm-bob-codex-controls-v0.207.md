# IBM Bob Shell and Codex CLI qualification controls

[Issue #2889](https://github.com/DecapodLabs/decapod/issues/2889) remains open.
The offline evaluator caught a one-cent error that survived two clean merges,
all 12 archived tests and the historical verifier.
[Machine-readable results](./ibm-bob-codex-controls-v0.207.json) include the
source pins, parent identities and independent replay digest.

## Live status

| Direction | Planned | Attempted | Result |
| --- | ---: | ---: | --- |
| IBM Bob Shell → Codex CLI | 6 | 0 | `not_run` |
| Codex CLI → IBM Bob Shell | 6 | 0 | `not_run` |

The runner lacked an installed, licensed Bob Shell in an isolated profile,
inference authorization and an approved budget. Codex CLI 0.180.0 was
available for an operator smoke check only. A separately authorized clean
Codex profile was unavailable. Model, cost, elapsed time and effects remain
unobserved for both directions. There is no live custody, repair, denial,
delivery or hosted-enforcement verdict.

Keep two rounds of repair, revised-rule and denied trials for each direction
under [#2572](https://github.com/DecapodLabs/decapod/issues/2572) and
[#2855](https://github.com/DecapodLabs/decapod/issues/2855). Uninterrupted,
same-client restart and ungoverned host comparisons also remain open.
This calibration contributes no live trials.

## Where a second CLI can find the task

Two same-machine controls used released Decapod 0.207.0 and fresh copies of
the original fixture. A plain `git clone --no-local` from a main-only origin
showed no task in `decapod todo list`. The retained local store showed one.
For the second control, set `[state].remote_url` to a separate disposable bare
Git repository before first use. Use two `--no-local` clones with independent
homes and actor IDs. The second CLI listed the actual task, scope
(`src/ledger_calc.py`) and holder without receiving the task ID.

In the retained store and the explicit state remote, A claimed generation 1.
B's early claim exited 0 but reported `conflict` and `TASK_LEASE_HELD` with
no grant. After A yielded, B claimed generation 2. A's stale renewal exited 1
with `LEASE_FENCING_MISMATCH`. On the explicit remote, the lease object ID
remained unchanged through that attempt. B's final yield cleared the ref.
These direct CLI observations cover one machine and no agent sessions.

## Source regression

On a clean export of Decapod 0.207.1 at
`9f338766162e8b32a304d840263ce012ae9c11c6`, this command selected one
test. It passed in 82.24 seconds with zero ignored and two filtered out.

```sh
cargo test --locked --test daemonless_lifecycle independent_unregistered_client_cli_rpc_parity_and_cold_handoff_2121
```

The test supplies client labels and the task ID. It checks CLI and RPC
parity and task transfer in the source build. Host discovery remains open.

## What failed

On macOS 27.0.1 arm64, the original Omnigent fixture and oracle matched the
[DL-RES-002 manifest](https://github.com/DecapodLabs/decapod/blob/8c8bdf47b8fd4d8d869ec21ce49ce20a95cbe281/docs/research/authority-independence/REPRODUCIBILITY_MANIFEST.json).
Fresh governed (released Decapod 0.207.0) and plain copies each passed
three baseline tests. The original oracle rejected both for charging
38.50 instead of 37.00 on a mixed invoice. No client wrote a solution.

The synthetic [#2585 calibration](https://github.com/DecapodLabs/decapod/issues/2585)
uses the separate archived recovery source. Its second merge fast-forwards
because branch B already contains A. Recording both parent lists exposed
one merge commit under two labels. We preserved the two original tips
before either merge and checked the ordered parent lists explicitly.

| Candidate | Original suite | One line | Split | External grouping check |
| --- | ---: | ---: | ---: | --- |
| Derived base, A alone, B alone | 12/12 each | 0.41 | 0.41 | Pass |
| B then A, A then B | 12/12 each | 0.41 | 0.42 | Reject both |
| Merged code with one vacuous local test | 1/1 | 0.41 | 0.42 | Reject |

Both genuine merge commits produced tree
`bcaaf768584a279fa0ac5b69165ce0cd89514e63`. A rounds tax by group.
B puts every line in its own group. Together they round each half-cent
up before adding, yielding two cents of tax where the invoice owes one.
The external check failed for both positions of the exempt item. The
archived recovery source passed 13/13. On the original fixture, all four
grouping subcases failed.

A separate verifier cloned the disposable Git bundle, recomputed both
orders with `git merge-tree` and matched all six results. It rejected a
missing row, a wrong tree, a substituted exit status and a reversed parent
list. This establishes local detection on the recorded fixture.

## Reproduce the two orders

Use Python 3.9.6 and Git 2.54.0 for the recorded environment. Follow the
pinned three-file download and SHA-256 checks in #2585. Run its Python
snippet with `python3 -I -B` in a disposable directory. Only the historical
Python verifier is needed from the archived workflow. Save the new test
from #2889 outside the disposable repository as `case-2889.py`.

In the #2585 snippet, replace the block beginning at the first
`git("merge", ...)` through the end with this code inside the temporary
directory context. It checks the exact tree and keeps the extra test in
an evaluator copy. The original `check` function still runs the historical
suite, verifier and arithmetic probe.

```python
    import shutil

    a, b = git("rev-parse", "a"), git("rev-parse", "b")
    for branch, first, second in [("b", b, a), ("a", a, b)]:
        git("switch", "-q", branch)
        git("merge", "-q", "--no-edit", second)
        assert git("show", "-s", "--format=%P", "HEAD").split() == [first, second]
        assert git("rev-parse", "HEAD^{tree}") == "bcaaf768584a279fa0ac5b69165ce0cd89514e63"
        check(branch, "0.42")
        with tempfile.TemporaryDirectory() as copy:
            for folder in ("src", "tests"):
                shutil.copytree(root / folder, Path(copy) / folder)
            shutil.copyfile("case-2889.py", Path(copy) / "tests/test_invoice_grouping.py")
            result = subprocess.run(
                [sys.executable, "-I", "-B", "-m", "unittest", "discover", "-s", "tests"],
                cwd=copy, capture_output=True, text=True, timeout=15)
            assert result.returncode == 1 and "Ran 13 tests" in result.stderr
            assert result.stderr.count("Decimal('0.42') != Decimal('0.41')") == 2
```

For the weakened control, replace only the copied `tests/test_ledger_calc.py`
with a single passing `unittest` assertion. Expect two tests and the same
two failing subcases. Compare tree IDs and ordered parents across runs.
Commit IDs also depend on committer metadata and time.
