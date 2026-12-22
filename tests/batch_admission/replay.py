"""Offline release-bound Git replay. Only temporary repositories are writable."""

import hashlib
import json
import os
import re
import subprocess
import tempfile
import time
from dataclasses import asdict, dataclass
from pathlib import Path

BOUNDARY = "0373797c028350bafe7a51ff98a2c50c22f14db7"
ROOT = Path(__file__).resolve().parents[2]
ENTRY = ("AGENTS.md", "CLAUDE.md", "CODEX.md", "GEMINI.md")
DOCKER = ".decapod/managed/Dockerfile.decapod"
PINS = (*ENTRY, DOCKER)
REQUIRED = ("signed-history", "material", "projections", "integration")


class Denied(Exception):
    pass


def require(condition, reason):
    if not condition:
        raise Denied(reason)


def digest(value):
    return hashlib.sha256(value.encode()).hexdigest()


def render(source, version):
    """Match entrypoint_integrity::fingerprint_input on pinned canonical bodies."""
    result = {}
    for name in ENTRY:
        body = source[name].split("\n", 2)[2]
        header = f"<!-- decapod-release: {version} -->\n"
        template = header + "<!-- decapod-fingerprint: <fingerprint> -->\n" + body
        result[name] = template.replace(
            "<fingerprint>", digest(f"decapod-entrypoint:{name}\n{template}"), 1
        )
    docker = source[DOCKER]
    versions = re.findall(
        r"^ARG DECAPOD_VERSION=(\d+\.\d+\.\d+)$", docker, re.MULTILINE
    )
    require(len(versions) == 1, "unknown Dockerfile version")
    old = versions[0]
    image = f"ARG DECAPOD_IMAGE=ghcr.io/decapodlabs/decapod:v{old}-debian"
    require(docker.splitlines().count(image) == 1, "unknown Dockerfile image")
    result[DOCKER] = docker.replace(image, image.replace(old, version)).replace(
        f"ARG DECAPOD_VERSION={old}\n", f"ARG DECAPOD_VERSION={version}\n"
    )
    return result


@dataclass(frozen=True)
class Member:
    number: int
    head: str
    custody: str
    review: str
    dependencies: tuple = ()


@dataclass(frozen=True)
class Manifest:
    base: str
    members: tuple
    policy: str
    generator: str

    def encode(self):
        return json.dumps(asdict(self), sort_keys=True)


class Lab:
    def __init__(self, directory, protected_base=None):
        self.path = directory / "repo"
        self.path.mkdir()
        self.env = {
            "PATH": os.environ["PATH"],
            "HOME": str(directory),
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_AUTHOR_DATE": "2026-12-21T14:00:00Z",
            "GIT_COMMITTER_DATE": "2026-12-21T14:00:00Z",
        }
        key = directory / "key"
        subprocess.run(
            ["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", key], check=True
        )
        allowed = directory / "signers"
        allowed.write_text("lab@example.invalid " + key.with_suffix(".pub").read_text())
        self.git("init", "-q", "-b", "fixture")
        for k, v in {
            "user.name": "Lab",
            "user.email": "lab@example.invalid",
            "gpg.format": "ssh",
            "user.signingkey": key,
            "gpg.ssh.allowedSignersFile": allowed,
            "commit.gpgsign": "true",
        }.items():
            self.git("config", k, str(v))
        self.protected_base = protected_base
        self.version = "0.198.0"
        if protected_base:
            # Borrow immutable Git objects only. No remote, ref or index is shared.
            require(re.fullmatch("[a-f0-9]{40}", protected_base), "invalid base")
            objects = subprocess.check_output(
                ["git", "rev-parse", "--path-format=absolute", "--git-path", "objects"],
                cwd=ROOT,
                text=True,
                env=self.env,
            ).strip()
            self.env["GIT_ALTERNATE_OBJECT_DIRECTORIES"] = objects
            self.git("checkout", "-q", "--detach", protected_base)
            cargo = (self.path / "Cargo.toml").read_text()
            version = re.search(
                r'^version = "(\d+\.\d+\.\d+)"$',
                cargo.split("[package]", 1)[1].split("[", 1)[0],
                re.MULTILINE,
            )
            require(version, "unsupported release")
            self.version = version[1]
        self.source = {
            p: subprocess.check_output(
                ["git", "show", f"{protected_base or BOUNDARY}:{p}"],
                cwd=ROOT,
                text=True,
                env=dict(self.env, GIT_NO_LAZY_FETCH="1"),
            )
            for p in PINS
        }
        for name in ENTRY:
            header = re.match(
                r"<!-- decapod-release: (\d+\.\d+\.\d+) -->\n", self.source[name]
            )
            require(
                header and render(self.source, header[1])[name] == self.source[name],
                "canonical payload",
            )
        self.policy = digest(json.dumps(REQUIRED))
        self.generator = digest(Path(__file__).read_text())
        if protected_base:
            self.base = protected_base
            self.policy = digest(
                self.policy + self.git("show", self.base + ":.decapod/config.toml")
            )
        else:
            self.write({**self.source, "release": self.version, "policy": self.policy})
            self.base = self.commit("release " + BOUNDARY)
            self.git("verify-commit", self.base)
        self.live = {}
        self.proofs = {}
        self.bases = {self.base}
        self.members = tuple(
            self.contribute(
                i, render(self.source, self.version) if i in (2, 4) else None
            )
            for i in range(1, 9)
        )
        self.reset()

    def git(self, *args, stdin=None):
        return subprocess.run(
            ["git", *args],
            cwd=self.path,
            env=self.env,
            check=True,
            input=stdin,
            text=True,
            capture_output=True,
            timeout=15,
        ).stdout.rstrip("\n")

    def write(self, files):
        for name, content in files.items():
            path = self.path / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content)
        self.git("add", "--", *files)

    def commit(self, message):
        self.git("commit", "-qm", message)
        return self.git("rev-parse", "HEAD")

    def contribute(self, i, extra=None, dependencies=(), port=None):
        port = port or i
        self.git("checkout", "-q", "--detach", self.base)
        self.write(
            {
                f"src/{i}": str(port),
                f"specs/{i}.md": f"Export service {i} at port {port}.",
                **(extra or {}),
            }
        )
        head = self.commit(f"contribution #{i}")
        self.git("update-ref", f"refs/heads/pr/{i}", head)
        member = Member(
            i, head, f"task-{i}/generation-1", f"approved/{head}", dependencies
        )
        self.live[i] = member
        return member

    def reset(self):
        self.metrics = {
            "reconciliations": 0,
            "writes": 0,
            "validations": 0,
            "retries": 0,
            "obligations": 0,
            "validation_seconds": 0,
            "ci_minutes": None,
        }

    def freeze(self, base, members):
        return Manifest(base, tuple(members), self.policy, self.generator)

    def check_member(self, member):
        i, head = member.number, member.head
        require(
            self.live.get(i) == member
            and member.review == "approved/" + head
            and member.custody
            and self.git("rev-parse", f"pr/{i}") == head,
            "authority",
        )
        self.git("verify-commit", head)
        require(self.git("show", "-s", "--format=%P", head) == self.base, "fork")
        changed = set(self.git("diff", "--name-only", self.base, head).splitlines())
        material = {f"src/{i}", f"specs/{i}.md"}
        require(changed - set(PINS) == material, "unexplained change")
        canonical = render(self.source, self.version)
        for name in changed:
            row = self.git("ls-tree", head, "--", name)
            require(row.startswith("100644 blob "), "mode")
            if name in PINS:
                require(
                    row.split()[2]
                    == self.git("hash-object", "--stdin", stdin=canonical[name]),
                    "generated edit",
                )
        port = self.git("show", f"{head}:src/{i}")
        spec = self.git("show", f"{head}:specs/{i}.md")
        require(
            port.isdecimal() and spec == f"Export service {i} at port {port}.",
            "material spec",
        )
        self.metrics["obligations"] += 1
        return material

    def preflight(self, manifest):
        require(manifest.base in self.bases, "unknown base")
        require(1 <= len(manifest.members) <= 8, "batch size")
        require(
            manifest.generator == digest(Path(__file__).read_text()) == self.generator
            and manifest.policy == self.policy
            and (
                self.protected_base == manifest.base
                if self.protected_base
                else self.policy == self.git("show", manifest.base + ":policy")
            ),
            "identity drift",
        )
        seen = set()
        paths = []
        for member in manifest.members:
            require(
                member.number not in seen and set(member.dependencies) <= seen,
                "dependency",
            )
            seen.add(member.number)
            material = self.check_member(member)
            for name in sorted(material):
                require(
                    not self.git("ls-tree", manifest.base, "--", name),
                    "semantic conflict",
                )
                paths.append((member.head, name))
        return paths

    def release_pins(self):
        version = (
            self.version if self.protected_base else (self.path / "release").read_text()
        )
        return render(self.source, version)

    def assemble(self, manifest):
        paths = self.preflight(manifest)
        self.git("checkout", "-q", "--detach", manifest.base)
        # Import only verified material. No contributor projection reaches the index.
        for head, name in paths:
            self.git("restore", "--source", head, "--worktree", "--staged", "--", name)
        pins = self.release_pins()
        changes = {p: s for p, s in pins.items() if (self.path / p).read_text() != s}
        self.metrics["reconciliations"] += 1
        self.metrics["writes"] += len(changes)
        if changes:
            self.write(changes)
        parents = [manifest.base] + [m.head for m in manifest.members]
        args = [arg for parent in parents for arg in ("-p", parent)]
        candidate = self.git(
            "commit-tree", "-S", self.git("write-tree"), *args, "-m", manifest.encode()
        )
        self.git("checkout", "-q", "--detach", candidate)
        return candidate

    def validate(self, manifest, candidate, accepted):
        start = time.monotonic()
        self.metrics["validations"] += 1
        require(
            self.git("show", "-s", "--format=%B", candidate) == manifest.encode(),
            "identity",
        )
        expected = [manifest.base] + [m.head for m in manifest.members]
        require(
            self.git("show", "-s", "--format=%P", candidate).split() == expected,
            "parents",
        )
        # The protected base is authenticated by GitHub before and after the trial.
        self.git(
            "verify-commit",
            candidate,
            *(expected[1:] if self.protected_base else expected),
        )
        changed = set(
            self.git("diff", "--name-only", manifest.base, candidate).splitlines()
        )
        material = {
            p
            for m in manifest.members
            for p in (f"src/{m.number}", f"specs/{m.number}.md")
        }
        require(changed - set(PINS) == material, "unexpected aggregate diff")
        require(
            self.git("rev-parse", "HEAD") == candidate
            and not self.git("status", "--porcelain"),
            "checkout",
        )
        require(
            tuple(accepted)[-len(manifest.members) :] == manifest.members,
            "missing member",
        )
        for m in accepted:
            self.git("merge-base", "--is-ancestor", m.head, candidate)
            for path in [f"src/{m.number}", f"specs/{m.number}.md"]:
                require(
                    self.git("rev-parse", f"{candidate}:{path}")
                    == self.git("rev-parse", f"{m.head}:{path}"),
                    "lost material",
                )
        pins = self.release_pins()
        require(
            all((self.path / p).read_text() == v for p, v in pins.items()),
            "idempotence",
        )
        ports = [(self.path / f"src/{m.number}").read_text() for m in accepted]
        require(len(set(ports)) == len(ports), "interaction")
        tree = self.git("rev-parse", candidate + "^{tree}")
        self.metrics["validation_seconds"] += time.monotonic() - start
        receipt = {
            "candidate": candidate,
            "tree": tree,
            "manifest": asdict(manifest),
            "checks": dict.fromkeys(REQUIRED, "success"),
            "obligations": [
                {
                    "number": m.number,
                    "reviewed": m.head,
                    "custody": m.custody,
                    "material": self.git("rev-parse", f"{m.head}:specs/{m.number}.md"),
                }
                for m in manifest.members
            ],
            "diff": self.git("diff", "--raw", "--no-abbrev", manifest.base, candidate),
        }

        self.proofs[candidate] = digest(json.dumps(receipt, sort_keys=True))
        return receipt

    def diagnose(self, manifest, budget):
        """Try two independent halves then the exact union. Never admit a subset."""
        middle = len(manifest.members) // 2
        halves = manifest.members[:middle], manifest.members[middle:]
        require(middle and budget >= 3, "retry budget")
        for group in halves:
            seen = set()
            for m in group:
                require(set(m.dependencies) <= seen, "dependency cut")
                seen.add(m.number)
        for group in (*halves, manifest.members):
            self.metrics["retries"] += 1
            attempt = Manifest(
                manifest.base, group, manifest.policy, manifest.generator
            )
            candidate = self.assemble(attempt)
            try:
                result = self.validate(attempt, candidate, group)
            except Denied as error:
                if str(error) == "interaction" and group == manifest.members:
                    return {"interacting": [m.number for m in group]}
                raise
        return result

    def measure(self, size, race=False):
        self.reset()
        start = time.monotonic()
        base, accepted, receipts, latency = self.base, (), [], []
        for offset in range(0, 8, size):
            group = self.members[offset : offset + size]
            while True:
                manifest = self.freeze(base, group)
                candidate = self.assemble(manifest)
                receipt = self.validate(manifest, candidate, accepted + group)
                if race and not offset and not self.metrics["retries"]:
                    self.git("checkout", "-q", "--detach", base)
                    self.write({"release": "0.199.0"})
                    base = self.commit("simulated release")
                    self.bases.add(base)
                if manifest.base == base:
                    break
                self.metrics["retries"] += 1
            receipts.append(receipt)
            accepted += group
            base = candidate
            self.bases.add(base)
            latency.extend([time.monotonic() - start] * len(group))
        heads = [self.git("rev-parse", f"pr/{m.number}") for m in accepted]
        require(heads == [m.head for m in accepted], "repush")
        return dict(
            **self.metrics,
            repushes=0,
            elapsed=time.monotonic() - start,
            mean_ready_seconds=sum(latency) / len(latency),
            receipts=receipts,
        )


def replay(lab):
    results = {}
    for race in (False, True):
        serial, batch = (lab.measure(n, race) for n in (1, 8))
        require(
            serial["receipts"][-1]["tree"] == batch["receipts"][-1]["tree"],
            "inequivalent",
        )
        require(
            batch["validations"] == 1 + race and batch["obligations"] == 8 * (1 + race),
            "cost",
        )
        results["release" if race else "clean"] = {"serial": serial, "batch": batch}
    return results


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        print(json.dumps(replay(Lab(Path(tmp))), indent=2))
