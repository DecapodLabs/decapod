import tempfile
import unittest
from dataclasses import replace
from pathlib import Path

from replay import Denied, Lab


class Shadow(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.tmp.cleanup)
        cls.lab = Lab(Path(cls.tmp.name))

    def test_constraints(self):
        lab = self.lab
        one, two = lab.members[:2]
        dep = lab.contribute(9, dependencies=(1,))
        for group in [
            (),
            (one, one),
            (*lab.members, dep),
            (dep, one),
            (replace(one, custody=""),),
            (replace(two, review="withdrawn"),),
        ]:
            with self.assertRaises(Denied):
                lab.assemble(lab.freeze(lab.base, group))
        valid = lab.freeze(lab.base, (one, dep))
        for name in ("policy", "generator"):
            with self.assertRaises(Denied):
                lab.assemble(replace(valid, **{name: "changed"}))
        with self.assertRaisesRegex(Denied, "dependency cut"):
            lab.diagnose(valid, 3)
        lab.validate(valid, lab.assemble(valid), valid.members)

    def test_unexplained_changes(self):
        lab = self.lab
        for path in ["policy", "release", "AGENTS.md", "specs/10.md", "specs/1.md"]:
            head = lab.contribute(10, {path: "unexpected"})
            with self.assertRaises(Denied):
                lab.assemble(lab.freeze(lab.base, (head,)))
        head = lab.members[0]
        candidate = lab.assemble(lab.freeze(lab.base, (head,)))
        lab.validate(lab.freeze(lab.base, (head,)), candidate, (head,))
        lab.bases.add(candidate)
        with self.assertRaisesRegex(Denied, "semantic conflict"):
            lab.assemble(lab.freeze(candidate, (head,)))

    def test_interaction(self):
        lab = self.lab
        pair = lab.freeze(lab.base, (lab.members[0], lab.contribute(11, port=1)))
        with self.assertRaisesRegex(Denied, "interaction"):
            lab.validate(pair, lab.assemble(pair), pair.members)
        with self.assertRaisesRegex(Denied, "budget"):
            lab.diagnose(pair, 2)
        lab.reset()
        self.assertEqual(lab.diagnose(pair, 3), {"interacting": [1, 11]})
        self.assertEqual(lab.metrics["validations"], 3)

    def test_ordered_replay(self):
        lab = self.lab
        frozen = lab.freeze(lab.base, lab.members)
        first = lab.assemble(frozen)
        self.assertEqual(
            lab.git("rev-parse", first + "^{tree}"),
            lab.git("rev-parse", lab.assemble(frozen) + "^{tree}"),
        )
