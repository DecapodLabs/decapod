"""Disposable provider model. Has no remote, production flag or forge credentials."""

import json
import subprocess
import time
from dataclasses import asdict, dataclass

from replay import REQUIRED, Denied, digest, require

TARGET = "refs/heads/accepted"
STATE = "refs/lab/state"


@dataclass(frozen=True)
class Ticket:
    state: str
    expires: float


class Target:
    def __init__(self, lab, manifest, receipt):
        self.lab = lab
        self.git = lab.git
        require(not self.git("remote"), "disposable only")
        # Reject receive-pack updates. Only the local provider owns update-ref.
        hook = lab.path / ".git/hooks/pre-receive"
        hook.write_text("#!/bin/sh\nexit 1\n")
        hook.chmod(0o700)
        self.git("update-ref", TARGET, manifest.base, "")
        self.epoch = 0
        self.bind(manifest, receipt)

    def bind(self, manifest, receipt):
        self.manifest = manifest
        self.candidate = receipt["candidate"]
        self.record = f"refs/lab/accepted/{self.candidate}"
        self.receipt = receipt

    def issue(self, lifetime=60):
        self.epoch += 1
        expires = time.monotonic() + lifetime
        data = {
            "epoch": self.epoch,
            "expires": expires,
            "receipt": self.receipt,
            "policy": self.lab.policy,
            "generator": self.lab.generator,
            "live": [asdict(self.lab.live[m.number]) for m in self.manifest.members],
        }
        state = self.git(
            "hash-object", "-w", "--stdin", stdin=json.dumps(data, sort_keys=True)
        )
        self.git("update-ref", STATE, state)
        return Ticket(state, expires)

    def publish(self, ticket, rendezvous=None):
        # Re-derive all comparisons from the frozen observation and trusted validator.
        m = self.manifest
        snapshot = json.loads(self.git("cat-file", "blob", ticket.state))
        r = snapshot["receipt"]
        require(
            snapshot["expires"] == ticket.expires
            and snapshot["policy"] == m.policy
            and snapshot["generator"] == m.generator,
            "drift",
        )
        require(snapshot["live"] == json.loads(m.encode())["members"], "withdrawn")
        require(r["checks"] == dict.fromkeys(REQUIRED, "success"), "incomplete verdict")
        require(
            self.lab.proofs.get(self.candidate) == digest(json.dumps(r, sort_keys=True))
            and r["manifest"] == json.loads(m.encode())
            and r["candidate"] == self.candidate
            and r["tree"] == self.git("rev-parse", self.candidate + "^{tree}"),
            "proof",
        )
        self.lab.preflight(m)
        self.git("verify-commit", self.candidate)
        commands = [
            "start",
            f"verify {STATE} {ticket.state}",
            *(f"verify refs/heads/pr/{p.number} {p.head}" for p in m.members),
            f"update {TARGET} {self.candidate} {m.base}",
            f"create {self.record} {ticket.state}",
            "prepare",
        ]
        if rendezvous:
            rendezvous()
        # Hold every ref lock during the expiry check. A failed prepare or
        # disconnected client aborts without falling back to an unguarded write.
        with subprocess.Popen(
            ["git", "update-ref", "--stdin"],
            cwd=self.lab.path,
            env=self.lab.env,
            text=True,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        ) as tx:
            tx.stdin.write("\n".join(commands) + "\n")
            tx.stdin.flush()
            prepared = (
                tx.stdout.readline() == "start: ok\n"
                and tx.stdout.readline() == "prepare: ok\n"
            )
            if not prepared:
                _, error = tx.communicate(timeout=10)
                raise Denied("compare failed: " + error)
            action = "commit" if time.monotonic() < ticket.expires else "abort"
            out, error = tx.communicate(action + "\n", timeout=10)
            require(
                action == "commit" and not tx.returncode and out == "commit: ok\n",
                error or "expired",
            )

    def reconcile(self):
        # Re-open durable evidence after acknowledgement loss. No live queue lookup.
        state = self.git("rev-parse", self.record)
        data = json.loads(self.git("cat-file", "blob", state))
        r = data["receipt"]
        candidate = r["candidate"]
        require(
            candidate == self.candidate
            and r["tree"] == self.git("rev-parse", candidate + "^{tree}"),
            "tree",
        )
        self.git("merge-base", "--is-ancestor", candidate, TARGET)
        self.git("verify-commit", candidate)
        require(
            json.loads(self.git("show", "-s", "--format=%B", candidate))
            == r["manifest"]
            and data["live"] == r["manifest"]["members"],
            "identity",
        )
        closed = {}
        for member in data["live"]:
            head = member["head"]
            self.git("verify-commit", head)
            self.git("merge-base", "--is-ancestor", head, candidate)
            require(member["review"] == "approved/" + head, "review")
            closed[member["number"]] = {
                "head": head,
                "released": member["custody"],
                "accepted": candidate,
            }
        # Persist idempotent dispositions scoped to the exact custody generation.
        # A fresh PR tip must never be closed by an old acknowledgement.
        updates = [f"verify {self.record} {state}"]
        for number, disposition in closed.items():
            updates.append(f"verify refs/heads/pr/{number} {disposition['head']}")
            ref = f"refs/lab/closed/{candidate}/{number}"
            blob = self.git(
                "hash-object",
                "-w",
                "--stdin",
                stdin=json.dumps(disposition, sort_keys=True),
            )
            existing = self.git("for-each-ref", "--format=%(objectname)", ref)
            require(existing in ("", blob), "conflicting disposition")
            updates.append(
                f"verify {ref} {blob}" if existing else f"create {ref} {blob}"
            )
        self.git("update-ref", "--stdin", stdin="\n".join(updates) + "\n")
        return closed
