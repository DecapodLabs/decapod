import copy
import json
import subprocess
import tempfile
import threading
import unittest
from concurrent.futures import ThreadPoolExecutor
from dataclasses import replace
from pathlib import Path

from replay import Denied, Lab
from target import TARGET, Target


class Publication(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.tmp.cleanup)
        cls.lab = Lab(Path(cls.tmp.name))
        cls.m = cls.lab.freeze(cls.lab.base, cls.lab.members)
        cls.candidate = cls.lab.assemble(cls.m)
        cls.proof = cls.lab.validate(cls.m, cls.candidate, cls.m.members)
        cls.target = Target(cls.lab, cls.m, cls.proof)

    def test_adversarial_sequence(self):
        lab, target = self.lab, self.target
        git = lab.git
        with self.assertRaises(subprocess.CalledProcessError) as blocked:
            git("push", ".", f"{self.candidate}:{TARGET}")
        self.assertIn("pre-receive hook declined", blocked.exception.stderr)
        with self.assertRaises(subprocess.CalledProcessError):
            target.reconcile()
        stale = target.issue()
        target.issue()
        with self.assertRaisesRegex(Denied, "compare failed"):
            target.publish(stale)
        with self.assertRaisesRegex(Denied, "expired"):
            target.publish(target.issue(-1))
        for status in ("queued", "skipped", "pending", None):
            target.receipt = copy.deepcopy(self.proof)
            if status:
                target.receipt["checks"]["integration"] = status
            else:
                del target.receipt["checks"]["integration"]
            with self.assertRaisesRegex(Denied, "incomplete"):
                target.publish(target.issue())
        for field in ("candidate", "tree", "obligations", "manifest"):
            target.receipt = dict(self.proof, **{field: "foreign"})
            with self.assertRaisesRegex(Denied, "proof"):
                target.publish(target.issue())
        target.receipt = self.proof
        original = lab.live[1]
        for change in [
            {"review": "dismissed"},
            {"custody": "generation-2"},
            {"head": lab.base},
        ]:
            lab.live[1] = replace(original, **change)
            with self.assertRaisesRegex(Denied, "withdrawn"):
                target.publish(target.issue())
        lab.live[1] = original
        policy = lab.policy
        lab.policy = "new"
        with self.assertRaisesRegex(Denied, "drift"):
            target.publish(target.issue())
        lab.policy = policy
        # Move each guarded input after the worker's final observation.
        for change in (
            target.issue,
            lambda: git("update-ref", "refs/heads/pr/1", lab.base),
        ):
            with self.assertRaisesRegex(Denied, "compare failed"):
                target.publish(target.issue(), change)
        git("update-ref", "refs/heads/pr/1", original.head)
        lease = target.custody_ref(1)
        original_lease = git("rev-parse", lease)
        reassigned = target.custody_oid("task-1/generation-2")
        with self.assertRaisesRegex(Denied, "compare failed"):
            target.publish(target.issue(), lambda: git("update-ref", lease, reassigned))
        git("update-ref", lease, original_lease, reassigned)
        self.assertEqual(git("rev-parse", TARGET), lab.base)

        git("checkout", "-q", "--detach", lab.base)
        lab.write({"release": "0.199.0"})
        release = lab.commit("release")
        with self.assertRaisesRegex(Denied, "compare failed"):
            target.publish(
                target.issue(), lambda: git("update-ref", TARGET, release, lab.base)
            )
        self.assertEqual(git("rev-parse", TARGET), release)
        lab.bases.add(release)
        manifest = lab.freeze(release, lab.members)
        candidate = lab.assemble(manifest)
        target.bind(manifest, lab.validate(manifest, candidate, lab.members))
        ticket = target.issue()
        barrier = threading.Barrier(2, timeout=30)

        def worker():
            try:
                target.publish(ticket, barrier.wait)
                # Lose the acknowledgement immediately after commit.
                raise ConnectionResetError()
            except Denied as error:
                self.assertIn("compare failed", str(error))
                return "fenced"
            except ConnectionResetError:
                return "lost"

        with ThreadPoolExecutor(2) as pool:
            results = list(pool.map(lambda _: worker(), range(2)))
        self.assertCountEqual(results, ["lost", "fenced"])
        self.assertEqual(git("rev-parse", TARGET), candidate)
        with self.assertRaises(Denied):
            target.publish(ticket)
        lab.live.clear()
        lab.proofs.clear()
        git("update-ref", "refs/heads/pr/1", lab.base)
        with self.assertRaises(subprocess.CalledProcessError):
            target.reconcile()
        self.assertFalse(git("for-each-ref", "refs/lab/closed"))
        git("update-ref", "refs/heads/pr/1", original.head)
        git("update-ref", lease, reassigned, original_lease)
        with self.assertRaises(subprocess.CalledProcessError):
            target.reconcile()
        self.assertFalse(git("for-each-ref", "refs/lab/closed"))
        git("update-ref", lease, original_lease, reassigned)
        damaged = json.loads(git("cat-file", "blob", ticket.state))
        damaged["receipt"]["obligations"].pop()
        bad = git("hash-object", "-w", "--stdin", stdin=json.dumps(damaged))
        git("update-ref", target.record, bad, ticket.state)
        with self.assertRaisesRegex(Denied, "invalid acceptance evidence"):
            target.reconcile()
        self.assertFalse(git("for-each-ref", "refs/lab/closed"))
        git("update-ref", target.record, ticket.state, bad)
        closed = target.reconcile()
        self.assertEqual(closed, target.reconcile())
        self.assertEqual(len(closed), 8)
        for member in lab.members:
            self.assertEqual(
                closed[member.number],
                {
                    "head": member.head,
                    "released": member.custody,
                    "accepted": candidate,
                },
            )
