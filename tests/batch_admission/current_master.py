"""Read-only GitHub observation and isolated signed trial on the exact master.

Run with python3 -B tests/batch_admission/current_master.py after fetching
origin/master. Only synthetic PRs are written, all inside a temporary repository.
"""

import json
import subprocess
import tempfile
import threading
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from replay import ROOT, Denied, Lab, require
from target import TARGET, Target


def observe():
    branch = json.loads(
        subprocess.check_output(
            ["gh", "api", "repos/DecapodLabs/decapod/branches/master"],
            cwd=ROOT,
            timeout=30,
        )
    )
    commit = branch["commit"]
    require(
        branch["protected"] and commit["commit"]["verification"]["verified"],
        "unverified master",
    )
    base = commit["sha"]
    local = subprocess.check_output(
        ["git", "rev-parse", "refs/remotes/origin/master"],
        cwd=ROOT,
        text=True,
        timeout=10,
    ).strip()
    require(base == local, "fetch current master first")
    return base, commit["commit"]["tree"]["sha"]


def trial(directory):
    base, tree = observe()
    lab = Lab(directory, protected_base=base)
    require(lab.git("rev-parse", base + "^{tree}") == tree, "base tree")
    manifest = lab.freeze(base, lab.members)
    candidate = lab.assemble(manifest)
    receipt = lab.validate(manifest, candidate, lab.members)
    target = Target(lab, manifest, receipt)
    ticket = target.issue()
    barrier = threading.Barrier(2, timeout=30)

    def worker():
        try:
            target.publish(ticket, barrier.wait)
        except Denied as error:
            if not str(error).startswith("compare failed:"):
                raise
            return False
        return True

    with ThreadPoolExecutor(max_workers=2) as pool:
        attempts = [pool.submit(worker) for _ in range(2)]
        require(sum(job.result() for job in attempts) == 1, "publication race")
    # Simulate acknowledgement loss. Reconcile from the accepted record.

    lab.live.clear()
    lab.proofs.clear()
    closed = target.reconcile()
    require(len(closed) == 8 and closed == target.reconcile(), "incomplete recovery")
    require(lab.git("rev-parse", TARGET) == candidate, "accepted tip")
    require(observe() == (base, tree), "master moved during trial")
    return {
        "scope": "disposable Git target with synthetic members",
        "base_tree": tree,
        "receipt": receipt,
        "closed": list(closed),
        "metrics": lab.metrics,
        "workers": len(attempts),
        "transitions": 1,
        "publication_ready": False,
    }


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        print(json.dumps(trial(Path(tmp)), indent=2))
