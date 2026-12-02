"""Exercise the exact prospective Constitution Sync step with isolated Git repos."""

from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

import ci_context_action_fixtures as context_fixtures


ROOT = context_fixtures.ROOT
ACCEPTED = context_fixtures.ACCEPTED
WORKFLOW = Path(".github/workflows/constitution-sync.yml")
PATCH = ROOT / "tests/fixtures/constitution_release_replacement.patch"
STEP = "      - name: Verify immutable release replacement context\n"
TOOLS = (
    "assets/tools/ci_event_context.rs",
    "assets/tools/release_metadata.rs",
    "src/decapod/core/release_metadata.rs",
)


def replacement_body():
    current = (ROOT / WORKFLOW).read_text()
    if STEP not in current:
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / WORKFLOW
            output.parent.mkdir(parents=True)
            output.write_text(current)
            subprocess.run(["git", "apply", str(PATCH)], cwd=directory, check=True)
            current = output.read_text()
    block = current.split(STEP, 1)[1].split("        run: |\n", 1)[1]
    return "\n".join(line[10:] for line in block.split("\n      - name:", 1)[0].splitlines())


class ReleaseReplacementFixtures(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        context_fixtures.ActionFixtures.setUpClass()
        cls.step = replacement_body()

    def setUp(self):
        self.fixture = context_fixtures.ActionFixtures()
        self.fixture.setUp()
        self.addCleanup(self.fixture.doCleanups)
        f = self.fixture
        for name in TOOLS:
            output = f.repo / name
            output.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / name, output)
        self.write_version("0.171.2")
        first_parent = f.commit("earlier accepted source")
        self.write_version("0.171.3")
        self.before = f.commit("original release head")
        f.git("checkout", "-q", "-B", "release-plz-fixture", first_parent)
        f.write("source.rs", "pub fn accepted_update() {}\n")
        self.accepted = f.commit("later accepted source")
        f.git("update-ref", ACCEPTED, self.accepted)
        self.write_version("0.171.3")
        self.head = f.commit("replacement release head")

    def write_version(self, version):
        self.fixture.write("Cargo.toml", f'[package]\nname = "decapod"\nversion = "{version}"\n')
        self.fixture.write("Cargo.lock", f'[[package]]\nname = "decapod"\nversion = "{version}"\n')

    def replacement(self, expected_success, repo=None, **overrides):
        f = self.fixture
        repo = repo or f.repo
        f.output.write_text("")
        f.environment.write_text("")
        env = dict(f.env, GITHUB_ACTIONS="true", RUNNER_ENVIRONMENT="github-hosted",
                   GITHUB_REPOSITORY="DecapodLabs/decapod", GITHUB_EVENT_NAME="push",
                   GITHUB_ACTOR_ID="261518511", GITHUB_REF="refs/heads/release-plz-fixture",
                   GITHUB_WORKSPACE=str(repo), GITHUB_SHA=self.head,
                   RELEASE_HEAD=self.head, RELEASE_BEFORE=self.before)
        env.update(overrides)
        result = subprocess.run(["bash", "-c", self.step], env=env, capture_output=True, text=True)
        if expected_success:
            self.assertEqual(result.returncode, 0, result.stderr)
            records = dict(line.split("=", 1) for line in f.output.read_text().splitlines())
            self.assertEqual(records["release_predecessor"], self.before)
            self.assertEqual(records["base"], self.accepted)
            self.assertEqual(records["head"], self.head)
            self.assertEqual(records["validation_tree"], records["checkout_tree"])
            self.assertEqual(records["no_change"], "false")
        else:
            self.assertNotEqual(result.returncode, 0, result.stderr)
            self.assertEqual(f.output.read_bytes(), b"")
            self.assertEqual(f.environment.read_bytes(), b"")
        self.assertFalse(list(f.runner.iterdir()))

    def test_fetches_only_the_exact_predecessor_and_preserves_checkout(self):
        f = self.fixture
        clone = f.root / "replacement-checkout"
        subprocess.run(["git", "clone", "-q", "--no-local", "--single-branch",
                        "-b", "release-plz-fixture", str(f.repo), str(clone)], check=True)
        subprocess.run(["git", "-C", str(clone), "update-ref", ACCEPTED, self.accepted], check=True)
        check = ["git", "-C", str(clone)]
        before = subprocess.run([*check, "cat-file", "-e", self.before], capture_output=True)
        self.assertNotEqual(before.returncode, 0)
        shim = f.root / "bin" / "timeout"
        shim.write_text('''#!/bin/sh
set -eu
test "$1" = 30s && test "$2" = git || exit 97
while [ "$#" -gt 2 ]; do shift; done
test "$1" = https://github.com/DecapodLabs/decapod.git || exit 98
test "$2" = "$FIXTURE_BEFORE" || exit 99
GIT_ALLOW_PROTOCOL=file git -C "$GITHUB_WORKSPACE" fetch --no-tags --no-write-fetch-head "$FIXTURE_SOURCE" "$2"
''')
        shim.chmod(0o755)
        refs = subprocess.check_output([*check, "show-ref"])
        self.replacement(False, repo=clone, FIXTURE_BEFORE=self.head, FIXTURE_SOURCE=str(f.repo))
        self.replacement(True, repo=clone, FIXTURE_BEFORE=self.before, FIXTURE_SOURCE=str(f.repo))
        self.assertEqual(subprocess.check_output([*check, "show-ref"]), refs)
        self.assertEqual(subprocess.check_output([*check, "rev-parse", "HEAD"], text=True).strip(),
                         self.head)
        self.assertEqual(subprocess.check_output([*check, "status", "--porcelain"]), b"")
        self.assertFalse((clone / ".git/FETCH_HEAD").exists())

    def test_rejects_the_wrong_actor_master_and_mixed_candidate(self):
        f = self.fixture
        self.replacement(False, GITHUB_ACTOR_ID="1")
        self.replacement(False, GITHUB_SHA=self.before)
        f.git("update-ref", ACCEPTED, self.before)
        self.replacement(False)
        f.git("update-ref", ACCEPTED, self.accepted)
        f.git("checkout", "-q", "--detach", self.before + "^")
        self.write_version("0.171.3")
        f.write("source.rs", "pub fn unaccepted_predecessor_change() {}\n")
        mixed_before = f.commit("predecessor metadata mixed with source")
        f.git("checkout", "-q", "--detach", self.head)
        self.replacement(False, RELEASE_BEFORE=mixed_before)
        f.git("checkout", "-q", "--detach", self.accepted)
        self.write_version("0.171.3")
        f.write("source.rs", "pub fn unaccepted_change() {}\n")
        self.head = f.commit("release metadata mixed with source")
        self.replacement(False)

    def test_ordinary_fast_forward_still_verifies_exact_push_range(self):
        context = self.fixture.run_action(
            ref="refs/heads/release-plz-fixture", base=self.accepted, head=self.head,
        )
        self.assertEqual((context["base"], context["head"]), (self.accepted, self.head))


if __name__ == "__main__":
    unittest.main()
