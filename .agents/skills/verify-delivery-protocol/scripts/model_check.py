#!/usr/bin/env python3
"""
Explicit-state BFS formal model checker for Account Control's DraftDelivery
idempotent delivery, crash-recovery, quarantine isolation, and reconciliation protocol.

Zero external dependencies (Python 3 stdlib only). Extracts transition guards
and atomicity properties directly from the real Rust source files so code changes
(or scratch breakages) immediately change the checked state space.
"""

from __future__ import annotations

import argparse
from collections import deque
from dataclasses import dataclass
import json
from pathlib import Path
import re
import sys
import time
from typing import Dict, Iterable, List, Optional, Set, Tuple

REPO_ROOT = Path(__file__).resolve().parents[4]

DOMAIN_RS = REPO_ROOT / "crates/account-control-core/src/domain.rs"
STORE_RS = REPO_ROOT / "crates/account-control-core/src/store.rs"
ORCHESTRATOR_RS = REPO_ROOT / "crates/account-control-core/src/orchestrator.rs"
SHUTDOWN_RS = REPO_ROOT / "crates/account-control-core/src/shutdown.rs"

STATUS_MAP = {
    "Scheduled": "scheduled",
    "Leased": "leased",
    "Uploading": "uploading",
    "Submitting": "submitting",
    "Ambiguous": "ambiguous",
    "Delivered": "delivered",
    "NeedsManualReconciliation": "needs_manual_reconciliation",
    "FailedPermanent": "failed_permanent",
}


@dataclass(frozen=True)
class CodeFacts:
    valid_transitions: frozenset[Tuple[str, str]]
    recover_submitting_target: str
    acquire_checks_active_account: bool
    acquire_blocks_in_flight_for_account: bool
    transition_delivery_is_atomic_cas: bool
    execute_checks_lease_fencing: bool
    lease_bounded_execution: bool
    direct_retry_from_submitting: bool
    shutdown_recovers_in_flight: bool


def extract_fn_body(text: str, signature_pattern: str, max_chars: int = 8000) -> str:
    match = re.search(signature_pattern, text)
    if not match:
        raise RuntimeError(f"Could not locate function matching: {signature_pattern}")
    start = match.start()
    brace_start = text.find("{", start)
    if brace_start == -1:
        raise RuntimeError(f"Missing opening brace for: {signature_pattern}")
    depth = 0
    end = min(len(text), brace_start + max_chars)
    for idx in range(brace_start, end):
        ch = text[idx]
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return text[start : idx + 1]
    return text[start:end]


def extract_code_facts(repo_root: Path = REPO_ROOT) -> CodeFacts:
    domain_src = (repo_root / "crates/account-control-core/src/domain.rs").read_text(encoding="utf-8")
    store_src = (repo_root / "crates/account-control-core/src/store.rs").read_text(encoding="utf-8")
    orch_src = (repo_root / "crates/account-control-core/src/orchestrator.rs").read_text(encoding="utf-8")
    shutdown_src = (repo_root / "crates/account-control-core/src/shutdown.rs").read_text(encoding="utf-8")

    # 1. DraftDeliveryStatus::transition_to allowed edges
    delivery_impl_match = re.search(r"impl\s+DraftDeliveryStatus\s*\{", domain_src)
    if not delivery_impl_match:
        raise RuntimeError("Could not find impl DraftDeliveryStatus in domain.rs")
    delivery_impl = domain_src[delivery_impl_match.start() : delivery_impl_match.start() + 3500]
    transition_body = extract_fn_body(delivery_impl, r"pub fn transition_to")
    edges: Set[Tuple[str, str]] = set()
    for src_name, dst_name in re.findall(r"\(\s*Self::([A-Za-z]+)\s*,\s*Self::([A-Za-z]+)\s*\)", transition_body):
        if src_name in STATUS_MAP and dst_name in STATUS_MAP:
            edges.add((STATUS_MAP[src_name], STATUS_MAP[dst_name]))
    if not edges:
        raise RuntimeError("Failed to parse DraftDeliveryStatus::transition_to edges from domain.rs")

    # 2. store.rs recover_interrupted_deliveries mapping for Submitting
    recover_body = extract_fn_body(store_src, r"pub fn recover_interrupted_deliveries")
    sub_match = re.search(
        r"DraftDeliveryStatus::Submitting\s*=>\s*DraftDeliveryStatus::([A-Za-z]+)",
        recover_body,
    )
    if not sub_match or sub_match.group(1) not in STATUS_MAP:
        raise RuntimeError("Failed to parse Submitting recovery target in store.rs")
    recover_submitting_target = STATUS_MAP[sub_match.group(1)]

    # 3. store.rs acquire_due_delivery_leases active account & in-flight isolation
    acquire_fn = (
        r"pub fn acquire_due_delivery_leases_fenced"
        if "pub fn acquire_due_delivery_leases_fenced" in store_src
        else r"pub fn acquire_due_delivery_leases"
    )
    acquire_body = extract_fn_body(store_src, acquire_fn)
    acquire_checks_active_account = "ca.status = 'active'" in acquire_body
    acquire_blocks_in_flight_for_account = (
        "('leased', 'uploading', 'submitting', 'ambiguous')" in acquire_body
        and "in_flight_for_account > 0" in acquire_body
    )
    acquire_generates_unique_token = "Uuid::new_v4()" in acquire_body

    # 4. store.rs transition_delivery atomicity (single Immediate tx + WHERE id = ? AND status = ?)
    td_fn = (
        r"pub fn transition_delivery_fenced"
        if "pub fn transition_delivery_fenced" in store_src
        else r"pub fn transition_delivery"
    )
    td_body = extract_fn_body(store_src, td_fn, max_chars=12000)
    td_uses_immediate_tx = "TransactionBehavior::Immediate" in td_body
    td_checks_expected_status = bool(re.search(r"WHERE\s+id\s*=\s*\?\d+\s+AND\s+status\s*=", td_body, re.IGNORECASE))
    transition_delivery_is_atomic_cas = td_uses_immediate_tx and td_checks_expected_status

    # 5. Lease fencing check across acquire / execute_leased_delivery / transition_delivery_fenced
    exec_body = extract_fn_body(orch_src, r"async fn execute_leased_delivery", max_chars=16000)
    runners_src = (repo_root / "crates/account-control-core/src/runners.rs").read_text(encoding="utf-8")
    execute_checks_lease_fencing = (
        acquire_generates_unique_token
        and bool(re.search(r"AND\s+lease_owner\s*=\s*\?\d+", td_body, re.IGNORECASE))
        and "transition_delivery_fenced" in exec_body
        and "lease_token" in exec_body
    )

    # 5b. Lease-bounded execution: runner future is bounded below lease_duration_secs and subprocess uses kill_on_drop(true)
    lease_bounded_execution = (
        "tokio::time::timeout" in exec_body
        and "lease_duration_secs" in exec_body
        and ".kill_on_drop(true)" in runners_src
    )

    # 6. Direct Submitting -> Scheduled transition on runner errors without reconciliation
    post_submit_idx = exec_body.find("self.browser_runner.execute(req)")
    post_submit_code = exec_body[post_submit_idx:] if post_submit_idx != -1 else exec_body
    direct_retry_from_submitting = (
        "DraftDeliveryStatus::Scheduled" in post_submit_code
        and ("submitting", "scheduled") in edges
    )

    # 7. ShutdownCoordinator invokes recover_interrupted_deliveries(now, true)
    shutdown_body = extract_fn_body(shutdown_src, r"pub async fn begin_shutdown")
    shutdown_recovers_in_flight = "recover_interrupted_deliveries(now, true)" in shutdown_body

    return CodeFacts(
        valid_transitions=frozenset(edges),
        recover_submitting_target=recover_submitting_target,
        acquire_checks_active_account=acquire_checks_active_account,
        acquire_blocks_in_flight_for_account=acquire_blocks_in_flight_for_account,
        transition_delivery_is_atomic_cas=transition_delivery_is_atomic_cas,
        execute_checks_lease_fencing=execute_checks_lease_fencing,
        lease_bounded_execution=lease_bounded_execution,
        direct_retry_from_submitting=direct_retry_from_submitting,
        shutdown_recovers_in_flight=shutdown_recovers_in_flight,
    )


# Bounded explicit state tuple:
# (
#   db_status: str,
#   db_has_lease: bool,
#   account_status: str,         # "active" | "quarantined"
#   w1: str,                     # "idle" | "leased" | "submitting" | "remote_created"
#   w2: str,                     # "idle" | "leased" | "submitting" | "remote_created"
#   rec: str,                    # "idle" | "probing" | "stashed_write:<target>"
#   remote_drafts: int,          # 0..=2
#   attempts: int,               # 0..=2
#   delivered_ever: bool,
#   quarantined_lease_bug: bool,
#   crash_direct_retry_bug: bool,
#   unreconciled_retry_bug: bool,
# )
State = Tuple[str, bool, str, str, str, str, int, int, bool, bool, bool, bool]

MAX_ATTEMPTS = 2
MAX_REMOTE_DRAFTS = 2


def initial_state() -> State:
    return (
        "scheduled",  # db_status
        False,        # db_has_lease
        "active",     # account_status
        "idle",       # w1
        "idle",       # w2
        "idle",       # rec
        0,            # remote_drafts
        0,            # attempts
        False,        # delivered_ever
        False,        # quarantined_lease_bug
        False,        # crash_direct_retry_bug
        False,        # unreconciled_retry_bug
    )


def can_transition(facts: CodeFacts, src: str, dst: str) -> bool:
    return (src, dst) in facts.valid_transitions


def next_states(state: State, facts: CodeFacts) -> Iterable[Tuple[str, State]]:
    (
        db_status,
        db_has_lease,
        account_status,
        w1,
        w2,
        rec,
        remote_drafts,
        attempts,
        delivered_ever,
        q_lease_bug,
        crash_retry_bug,
        unrec_retry_bug,
    ) = state

    def with_db(
        new_status: str,
        *,
        has_lease: bool = db_has_lease,
        acct: str = account_status,
        nw1: str = w1,
        nw2: str = w2,
        nrec: str = rec,
        nremote: int = remote_drafts,
        natt: int = attempts,
        nq: bool = q_lease_bug,
        ncrash: bool = crash_retry_bug,
        nunrec: bool = unrec_retry_bug,
    ) -> State:
        return (
            new_status,
            has_lease,
            acct,
            nw1,
            nw2,
            nrec,
            min(nremote, MAX_REMOTE_DRAFTS),
            natt,
            delivered_ever or (new_status == "delivered"),
            nq,
            ncrash,
            nunrec,
        )

    # 1. Account quarantine / operator resolve_quarantine
    if account_status == "active":
        yield (
            "quarantine_account (external canary/risk event)",
            with_db(db_status, acct="quarantined"),
        )
    else:
        yield (
            "resolve_quarantine (operator restores account to active)",
            with_db(db_status, acct="active"),
        )

    # 2. acquire_due_delivery_leases (store.rs:2550)
    account_ok = (account_status == "active") if facts.acquire_checks_active_account else True
    in_flight_ok = (
        db_status not in ("leased", "uploading", "submitting", "ambiguous")
        if facts.acquire_blocks_in_flight_for_account
        else True
    )
    if db_status == "scheduled" and account_ok and in_flight_ok and attempts < MAX_ATTEMPTS:
        if w1 == "idle":
            yield (
                "scheduler_tick -> acquire_due_delivery_leases -> Worker1 leased",
                with_db(
                    "leased",
                    has_lease=True,
                    nw1="leased",
                    nq=q_lease_bug or (account_status == "quarantined"),
                ),
            )
        elif w2 == "idle":
            yield (
                "scheduler_tick -> acquire_due_delivery_leases -> Worker2 leased",
                with_db(
                    "leased",
                    has_lease=True,
                    nw2="leased",
                    nq=q_lease_bug or (account_status == "quarantined"),
                ),
            )

    # 3. Worker steps (w1 and w2 symmetrically)
    for w_idx, w_state in ((1, w1), (2, w2)):
        def set_w(new_w: str) -> Tuple[str, str]:
            return (new_w, w2) if w_idx == 1 else (w1, new_w)

        w_label = f"Worker{w_idx}"

        if w_state == "leased":
            # execute_leased_delivery: transition Leased -> Uploading -> Submitting + invoke browser_runner
            if (
                db_status == "leased"
                and can_transition(facts, "leased", "uploading")
                and can_transition(facts, "uploading", "submitting")
                and attempts < MAX_ATTEMPTS
            ):
                nw1, nw2 = set_w("submitting")
                yield (
                    f"{w_label} execute_leased_delivery: Leased -> Uploading -> Submitting + start UploadAndSaveDraft",
                    with_db("submitting", has_lease=True, nw1=nw1, nw2=nw2, natt=attempts + 1),
                )

        elif w_state == "submitting":
            # 3a. Remote Xiaohongshu sidecar persists draft on platform (external effect)
            if remote_drafts < MAX_REMOTE_DRAFTS:
                nw1, nw2 = set_w("remote_created")
                yield (
                    f"{w_label} sidecar UploadAndSaveDraft creates remote draft #{remote_drafts + 1} on Xiaohongshu",
                    with_db(db_status, nw1=nw1, nw2=nw2, nremote=remote_drafts + 1),
                )

            # 3b. Runner returns SubmitAmbiguous / process error BEFORE remote draft created
            if can_transition(facts, db_status, "ambiguous") and (
                db_has_lease or not facts.execute_checks_lease_fencing
            ):
                nw1, nw2 = set_w("idle")
                yield (
                    f"{w_label} browser_runner returns SubmitAmbiguous -> transition_delivery(Ambiguous)",
                    with_db("ambiguous", has_lease=False, nw1=nw1, nw2=nw2),
                )

            # 3c. Runner returns TransientNetwork / AuthExpired BEFORE remote draft created
            if facts.direct_retry_from_submitting and can_transition(facts, db_status, "scheduled"):
                nw1, nw2 = set_w("idle")
                yield (
                    f"{w_label} browser_runner returns TransientNetwork -> direct transition_delivery(Scheduled)",
                    with_db("scheduled", has_lease=False, nw1=nw1, nw2=nw2),
                )

        elif w_state == "remote_created":
            # 3d. Normal success reply reaches orchestrator -> transition_delivery(Delivered)
            if can_transition(facts, db_status, "delivered") and (
                db_has_lease or not facts.execute_checks_lease_fencing
            ):
                nw1, nw2 = set_w("idle")
                yield (
                    f"{w_label} receives ok=true remote_draft_id -> transition_delivery(Delivered)",
                    with_db("delivered", has_lease=False, nw1=nw1, nw2=nw2),
                )

            # 3e. Network drops AFTER remote draft created -> SubmitAmbiguous
            if can_transition(facts, db_status, "ambiguous") and (
                db_has_lease or not facts.execute_checks_lease_fencing
            ):
                nw1, nw2 = set_w("idle")
                yield (
                    f"{w_label} response lost after remote save -> transition_delivery(Ambiguous)",
                    with_db("ambiguous", has_lease=False, nw1=nw1, nw2=nw2),
                )

            # 3f. Network/auth error classified as TransientNetwork/AuthExpired AFTER remote draft already saved!
            if facts.direct_retry_from_submitting and can_transition(facts, db_status, "scheduled"):
                nw1, nw2 = set_w("idle")
                yield (
                    f"{w_label} classifies post-save drop as TransientNetwork/AuthExpired -> direct transition_delivery(Scheduled) without reconcile",
                    with_db(
                        "scheduled",
                        has_lease=False,
                        nw1=nw1,
                        nw2=nw2,
                        nunrec=True,
                    ),
                )

    # 4. Lease expiry recovery in scheduler_tick (recover_interrupted_deliveries(now, false))
    # When lease_bounded_execution is true, execute_leased_delivery aborts and kills its
    # child subprocess via kill_on_drop(true) strictly before lease_expires_at, so no
    # lingering in-flight worker survives past lease expiry.
    if db_status == "submitting" and db_has_lease:
        target = facts.recover_submitting_target
        if can_transition(facts, "submitting", target):
            if facts.lease_bounded_execution:
                yield (
                    f"scheduler_tick lease expiry (worker already terminated before deadline) -> recover_interrupted_deliveries(Submitting -> {target})",
                    with_db(
                        target,
                        has_lease=False,
                        nw1="idle",
                        nw2="idle",
                        ncrash=crash_retry_bug or (target != "ambiguous"),
                    ),
                )
            else:
                yield (
                    f"scheduler_tick lease expiry -> recover_interrupted_deliveries(Submitting -> {target}) while in-flight worker may still run",
                    with_db(
                        target,
                        has_lease=False,
                        ncrash=crash_retry_bug or (target != "ambiguous"),
                    ),
                )

    # 5. Process crash (kill -9) or ShutdownCoordinator::begin_shutdown -> startup_recover
    # Kills all local worker/reconciler tasks, preserves DB and remote_drafts.
    if db_status == "submitting":
        if facts.shutdown_recovers_in_flight:
            target = facts.recover_submitting_target
            if can_transition(facts, "submitting", target):
                yield (
                    f"process crash / begin_shutdown -> recover_interrupted_deliveries(Submitting -> {target})",
                    with_db(
                        target,
                        has_lease=False,
                        nw1="idle",
                        nw2="idle",
                        nrec="idle",
                        ncrash=crash_retry_bug or (target != "ambiguous"),
                    ),
                )
        else:
            # Shutdown skipped recovery; row stuck until lease expires
            yield (
                "process crash without shutdown recovery",
                with_db(db_status, nw1="idle", nw2="idle", nrec="idle"),
            )

    # 6. Reconciliation (reconcile_delivery_via_probe & manual_reconcile_delivery)
    if rec == "idle" and db_status == "ambiguous" and account_status == "active":
        yield (
            "scheduler_tick/manual -> reconcile_delivery_via_probe starts remote draft probe",
            with_db(db_status, nrec="probing"),
        )

    elif rec == "probing":
        # Remote probe accurately observes current remote_drafts count
        if remote_drafts > 0:
            # ReconcileStatus::Found -> transition_delivery(Delivered)
            if can_transition(facts, db_status, "delivered"):
                if facts.transition_delivery_is_atomic_cas:
                    yield (
                        "reconcile probe Found -> atomic transition_delivery(Delivered)",
                        with_db("delivered", has_lease=False, nrec="idle"),
                    )
                else:
                    yield (
                        "reconcile probe Found -> transition_delivery reads db_status before releasing mutex (target=delivered)",
                        with_db(db_status, nrec="stashed_write:delivered"),
                    )
        else:
            # ReconcileStatus::Absent -> transition_delivery(Scheduled)
            if can_transition(facts, db_status, "scheduled"):
                if facts.transition_delivery_is_atomic_cas:
                    yield (
                        "reconcile probe Absent -> atomic transition_delivery(Scheduled)",
                        with_db("scheduled", has_lease=False, nrec="idle"),
                    )
                else:
                    yield (
                        "reconcile probe Absent -> transition_delivery reads db_status before releasing mutex (target=scheduled)",
                        with_db(db_status, nrec="stashed_write:scheduled"),
                    )

        # ReconcileStatus::Indeterminate -> NeedsManualReconciliation
        if can_transition(facts, db_status, "needs_manual_reconciliation"):
            if facts.transition_delivery_is_atomic_cas:
                yield (
                    "reconcile probe Indeterminate -> atomic transition_delivery(NeedsManualReconciliation)",
                    with_db("needs_manual_reconciliation", has_lease=False, nrec="idle"),
                )
            else:
                yield (
                    "reconcile probe Indeterminate -> transition_delivery reads db_status before releasing mutex (target=needs_manual_reconciliation)",
                    with_db(db_status, nrec="stashed_write:needs_manual_reconciliation"),
                )

    elif rec.startswith("stashed_write:"):
        # Second half of non-atomic store.rs:transition_delivery:
        # UPDATE draft_deliveries SET status = ?1 ... WHERE id = ?9 (no AND status = ?check!)
        target = rec.split(":", 1)[1]
        yield (
            f"reconcile transition_delivery commits stale UPDATE status='{target}' WHERE id=? (no CAS guard)",
            with_db(target, has_lease=False, nrec="idle"),
        )


INVARIANTS = {
    "QuarantinedAccountNeverLeased": {
        "promise": "A quarantined account is never leased a new draft delivery by acquire_due_delivery_leases.",
        "harm": "Automating a risk-flagged or captcha-blocked account triggers platform suspension.",
        "check": lambda s: not s[9],
    },
    "CrashDuringSubmittingRecoversToAmbiguous": {
        "promise": "Any crash or graceful shutdown during Submitting recovers the delivery to Ambiguous, never directly to Scheduled.",
        "harm": "Blindly rescheduling an interrupted submit without remote reconciliation duplicates remote drafts.",
        "check": lambda s: not s[10],
    },
    "DeliveredIsTerminal": {
        "promise": "Once a delivery reaches Delivered, no concurrent transition_delivery call can overwrite it back to a non-terminal state.",
        "harm": "An already-saved remote draft is overwritten back to Scheduled or NeedsManualReconciliation and can be re-submitted.",
        "check": lambda s: (not s[8]) or (s[0] == "delivered"),
    },
    "NoUnreconciledRetryAfterSubmitting": {
        "promise": "After a submit has created a remote draft, error handling never transitions directly back to Scheduled without reconciliation.",
        "harm": "Transient network or auth errors occurring after remote save reschedule the job and create duplicate drafts.",
        "check": lambda s: not s[11],
    },
    "AtMostOnceRemoteDraft": {
        "promise": "Under any interleaving of scheduler ticks, lease expiry, crashes, shutdown, and reconciliation, at most one remote draft is ever created per DraftDelivery.",
        "harm": "Duplicate Xiaohongshu drafts are created for the same approved rendition.",
        "check": lambda s: s[6] <= 1,
    },
}


def run_bfs(facts: CodeFacts, selected_invariants: List[str]) -> Dict[str, object]:
    started = time.perf_counter()
    start = initial_state()
    queue: deque[State] = deque([start])
    parent: Dict[State, Optional[Tuple[State, str]]] = {start: None}

    violations: Dict[str, List[str]] = {}
    edges_explored = 0

    def reconstruct(state: State) -> List[str]:
        trace: List[str] = []
        cur: Optional[State] = state
        while cur is not None:
            info = parent[cur]
            if info is None:
                break
            prev, action = info
            trace.append(
                f"{action}  => [db={cur[0]}, acct={cur[2]}, w1={cur[3]}, w2={cur[4]}, rec={cur[5]}, remote_drafts={cur[6]}]"
            )
            cur = prev
        trace.reverse()
        return trace

    while queue:
        cur = queue.popleft()
        for inv_name in selected_invariants:
            if inv_name not in violations and not INVARIANTS[inv_name]["check"](cur):
                violations[inv_name] = reconstruct(cur)

        for action, nxt in next_states(cur, facts):
            edges_explored += 1
            if nxt not in parent:
                parent[nxt] = (cur, action)
                queue.append(nxt)

    elapsed_ms = round((time.perf_counter() - started) * 1000, 1)
    results = {}
    for inv_name in selected_invariants:
        meta = INVARIANTS[inv_name]
        if inv_name in violations:
            results[inv_name] = {
                "status": "FAIL",
                "promise": meta["promise"],
                "harm": meta["harm"],
                "counterexample_steps": violations[inv_name],
            }
        else:
            results[inv_name] = {
                "status": "PASS",
                "promise": meta["promise"],
                "harm": meta["harm"],
            }

    return {
        "bounds": {
            "accounts": 1,
            "deliveries": 1,
            "concurrent_workers": 2,
            "concurrent_reconcilers": 1,
            "max_submit_attempts": MAX_ATTEMPTS,
        },
        "states_explored": len(parent),
        "transitions_explored": edges_explored,
        "elapsed_ms": elapsed_ms,
        "code_facts": {
            "valid_delivery_transitions_count": len(facts.valid_transitions),
            "recover_submitting_target": facts.recover_submitting_target,
            "acquire_checks_active_account": facts.acquire_checks_active_account,
            "acquire_blocks_in_flight_for_account": facts.acquire_blocks_in_flight_for_account,
            "transition_delivery_is_atomic_cas": facts.transition_delivery_is_atomic_cas,
            "execute_checks_lease_fencing": facts.execute_checks_lease_fencing,
            "lease_bounded_execution": facts.lease_bounded_execution,
            "direct_retry_from_submitting": facts.direct_retry_from_submitting,
            "shutdown_recovers_in_flight": facts.shutdown_recovers_in_flight,
        },
        "invariants": results,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Formal BFS model checker for DraftDelivery protocol")
    parser.add_argument(
        "--check",
        action="append",
        choices=list(INVARIANTS.keys()),
        help="Check only specific invariant(s). Defaults to all invariants.",
    )
    parser.add_argument("--json", action="store_true", help="Emit JSON output")
    args = parser.parse_args()

    selected = args.check if args.check else list(INVARIANTS.keys())
    facts = extract_code_facts(REPO_ROOT)
    report = run_bfs(facts, selected)

    if args.json:
        print(json.dumps(report, indent=2, ensure_ascii=False))
    else:
        print(
            f"Model Check Summary: {report['states_explored']} reachable states, "
            f"{report['transitions_explored']} transitions explored in {report['elapsed_ms']} ms"
        )
        print("Extracted Rust Code Facts:")
        for k, v in report["code_facts"].items():
            print(f"  - {k}: {v}")
        print("\nInvariants:")
        for name, res in report["invariants"].items():
            print(f"  [{res['status']}] {name}")
            print(f"    Promise: {res['promise']}")
            if res["status"] == "FAIL":
                print(f"    Harm:    {res['harm']}")
                print("    Shortest counterexample:")
                for idx, step in enumerate(res["counterexample_steps"], start=1):
                    print(f"      {idx}. {step}")

    any_failed = any(r["status"] == "FAIL" for r in report["invariants"].values())
    return 1 if any_failed else 0


if __name__ == "__main__":
    sys.exit(main())
