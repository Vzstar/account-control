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
from dataclasses import dataclass, replace
from enum import Enum
import json
from pathlib import Path
import re
import subprocess
import sys
import time
from typing import Dict, Iterable, List, Optional, Set, Tuple

REPO_ROOT = Path(__file__).resolve().parents[4]
CORE_SOURCE = Path("crates/account-control-core/src")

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


class SubmissionDeadline(str, Enum):
    LEASE = "persisted_lease_expiry"
    RELATIVE = "relative_to_runner_start"
    UNBOUNDED = "unbounded"


@dataclass(frozen=True)
class CodeFacts:
    valid_transitions: frozenset[Tuple[str, str]]
    recover_submitting_target: str
    acquire_checks_active_account: bool
    acquire_blocks_in_flight_for_account: bool
    transition_delivery_is_atomic_cas: bool
    execute_checks_lease_fencing: bool
    submit_admission_is_atomic: bool
    submission_deadline: SubmissionDeadline
    scheduler_uses_fresh_lease_clock: bool
    scheduler_keeps_lease_workers_exclusive: bool
    submission_and_probe_share_profile_lock: bool
    runner_killed_on_cancellation: bool
    reconciliation_checks_generation_before_probe: bool
    reconciliation_checks_generation: bool
    direct_retry_from_submitting: bool
    startup_recovers_in_flight: bool
    shutdown_recovers_in_flight: bool
    shutdown_blocks_new_submit: bool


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


def rust_source(repo_root: Path, filename: str, git_commit: str | None) -> str:
    path = CORE_SOURCE / filename
    if git_commit is None:
        return (repo_root / path).read_text(encoding="utf-8")
    return subprocess.run(
        ["git", "show", f"{git_commit}:{path.as_posix()}"],
        cwd=repo_root,
        check=True,
        capture_output=True,
        encoding="utf-8",
    ).stdout


def compact_rust(source: str) -> str:
    without_comments = re.sub(r"//[^\n]*|/\*.*?\*/", "", source, flags=re.DOTALL)
    return re.sub(r"\s+", "", without_comments)


def in_source_order(source: str, *fragments: str) -> bool:
    offset = 0
    for fragment in fragments:
        position = source.find(fragment, offset)
        if position == -1:
            return False
        offset = position + len(fragment)
    return True


def uses_fresh_lease_clock(scheduler: str, acquire: str) -> bool:
    if in_source_order(
        compact_rust(scheduler),
        "self.run_canary_probe(&acct.id).await",
        "acquire_due_delivery_leases_with_clock(||self.clock.now(),",
    ):
        return in_source_order(
            compact_rust(acquire),
            "transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;",
            "letnow=now();",
        )
    acquisition = re.search(
        r"\bacquire_due_delivery_leases(?:_fenced)?\(\s*(self\.clock\.now\(\)|\w+)\s*,",
        scheduler,
    )
    if acquisition is None:
        return False
    clock = acquisition[1]
    if clock == "self.clock.now()":
        return True
    preceding_code = scheduler[:acquisition.start()]
    last_wait = preceding_code.rfind(".await")
    return re.search(
        rf"\blet\s+{re.escape(clock)}\s*=\s*self\.clock\.now\(\)\s*;",
        preceding_code[last_wait + 1:],
    ) is not None


def uses_guarded_submit_admission(store: str, transition: str, execute: str) -> bool:
    if "fn transition_delivery_to_submitting(" not in store:
        return False
    submit = compact_rust(extract_fn_body(store, r"fn transition_delivery_to_submitting\b"))
    return (
        "self.transition_delivery_guarded(&lease.delivery.id,DraftDeliveryStatus::Submitting,"
        "None,true,false,None,None,false,DeliveryTransitionGuard::Submit{"
        "lease,binding_revision,preflight_validity,},now,)" in submit
        and in_source_order(
            compact_rust(transition),
            "lettx=conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;",
            "letnow=now()?;",
            "DeliveryTransitionGuard::Submit{lease,binding_revision,preflight_validity,}=>{",
            "get_bound_account_row(&tx,&lease.delivery.account_id,binding_revision)?;",
            "ifaccount.status!=ChannelAccountStatus::Active{returnErr(CoreError::Conflict(",
            "require_ready_preflight(&account,now,preflight_validity)?;",
            "Some(lease.lease_token.as_str())",
            "ANDlease_owner=?11",
        )
        and in_source_order(
            execute,
            "ifletErr(err)=self.store.transition_delivery_to_submitting("
            "&leased,account.binding_revision,self.preflight_validity(),||{",
            "letnow=self.clock.now();",
            "ifself.shutdown.is_shutting_down()||lease_deadline().is_none(){returnErr(CoreError::Conflict(",
            "Ok(now)",
            "returnself.defer_delivery_before_submit(",
            "letrunner_res=",
        )
    )


def submission_deadline_from_source(
    acquire: str, execute: str, orchestrator: str, submit_admission_is_atomic: bool,
) -> SubmissionDeadline:
    acquire_code = compact_rust(acquire)
    exec_code = compact_rust(execute)
    same_expiry_in_store_and_worker = in_source_order(
        acquire_code,
        "letlease_expires_at=Duration::try_seconds(lease_duration_secs)"
        ".and_then(|duration|now.checked_add_signed(duration))",
        "letlease_expires=lease_expires_at.to_rfc3339();",
        "SETstatus='leased',lease_owner=?1,lease_expires_at=?2",
        "params![lease_token,lease_expires,now_str,delivery_id]",
        "out.push(LeasedDelivery{",
        "lease_expires_at,",
    )
    submit_step = (
        "self.store.transition_delivery_to_submitting("
        if submit_admission_is_atomic
        else "DraftDeliveryStatus::Submitting"
    )
    shared_budget = in_source_order(
        exec_code,
        "letLeasedDelivery{delivery,lease_token,lease_expires_at,}=&leased;",
        "letcapped_lease_secs=self.config.lease_duration_secs"
        ".min(DELIVERY_LEASE_SAFETY_MARGIN.num_seconds()*2);",
        "letsafety_margin=Duration::seconds(capped_lease_secs)/2;",
        "lease_expires_at.checked_sub_signed(safety_margin)",
        "(lease_stop_at-self.clock.now()).to_std()",
        ".and_then(|remaining|sampled_at.checked_add(remaining))",
        ".map(|projected|initial_deadline.min(projected))",
        ".filter(|deadline|tokio::time::Instant::now()<*deadline)",
        "tokio::time::timeout_at(initial_deadline,self.ensure_preflight_ready(&account))",
        "tokio::time::timeout_at(deadline,self.browser_runner.prepare(",
        "iflease_deadline().is_none(){returndefer_expired_lease();}",
        "DraftDeliveryStatus::Uploading",
        "iflease_deadline().is_none(){returndefer_expired_lease();}",
        submit_step,
        "letrunner_res=",
        "ifletSome(deadline)=lease_deadline(){",
        "tokio::select!{biased;()=tokio::time::sleep_until(deadline)=>",
        "result=prepared.execute(req)=>result",
        "letresp=matchrunner_res{",
        "Err(err)=>{",
        "DraftDeliveryStatus::Ambiguous",
    )
    if same_expiry_in_store_and_worker and shared_budget and re.search(
        r"const DELIVERY_LEASE_SAFETY_MARGIN: Duration = Duration::seconds\([1-9]\d*\);",
        orchestrator,
    ):
        return SubmissionDeadline.LEASE
    if "tokio::time::timeout(std::time::Duration::from_secs(max_exec_secs)," in exec_code:
        return SubmissionDeadline.RELATIVE
    return SubmissionDeadline.UNBOUNDED


def keeps_scheduler_lock_in_workers(scheduler: str) -> bool:
    return in_source_order(
        compact_rust(scheduler),
        "letscheduler_tick=Arc::new(self.scheduler_lock.clone().lock_owned().await);",
        "recover_interrupted_deliveries(now,false)?",
        "letscheduler_tick=scheduler_tick.clone();",
        "tokio::spawn(asyncmove{let_scheduler_tick=scheduler_tick;"
        "this.execute_leased_delivery(leased_item).await",
    )


def shares_external_profile_admission(runners: str, execute: str, reconcile: str) -> bool:
    if "struct CoordinatedBrowserRunner" not in runners:
        return False
    prepare = compact_rust(extract_fn_body(runners, r"pub\(crate\) async fn prepare\b"))
    return (
        in_source_order(
            prepare,
            "letprofile_slot=match&profile{",
            "Some(profile)=>Some(self.profile_lock(profile).lock_owned().await)",
            "self.browser_slots.acquire().await",
            "_profile_slot:profile_slot,",
        )
        and in_source_order(compact_rust(execute), "self.browser_runner.prepare(", "prepared.execute(req)")
        and in_source_order(compact_rust(reconcile), "self.browser_runner.prepare(", "prepared.execute(req)")
    )


def reconciles_against_original_generation(store: str, transition: str, reconcile: str) -> bool:
    if "fn require_current_reconciliation(" not in store:
        return False
    require_current = compact_rust(extract_fn_body(store, r"fn require_current_reconciliation\b"))
    probe = compact_rust(reconcile)
    return (
        in_source_order(
            require_current,
            "WHEREd.id=?1ANDd.account_id=?2ANDd.status=?3",
            "ANDd.attempt_count=?4ANDd.reconcile_attempts=?5",
            "ANDd.lease_ownerISNULLANDca.binding_revision=?6",
            "params![delivery.id,account.id,delivery.status.as_str(),"
            "delivery.attempt_count,delivery.reconcile_attempts,account.binding_revision,]",
            "if!still_current{returnErr(CoreError::Conflict(",
        )
        and in_source_order(
            compact_rust(transition),
            "lettx=conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;",
            "DeliveryTransitionGuard::Reconciliation(reconciliation)=>{"
            "require_current_reconciliation(&tx,reconciliation.delivery,reconciliation.account)?;",
            "UPDATEdraft_deliveries",
            "tx.commit()?;",
        )
        and in_source_order(
            probe,
            "ReconcileStatus::Found=>",
            "transition_delivery_for_reconciliation(",
            "ReconcileStatus::Absent=>",
            "transition_delivery_for_reconciliation(",
            "ReconcileStatus::Indeterminate=>",
            "transition_delivery_for_reconciliation(",
        )
        and "self.store.transition_delivery(" not in probe
    )


def extract_code_facts(repo_root: Path = REPO_ROOT, git_commit: str | None = None) -> CodeFacts:
    domain_src = rust_source(repo_root, "domain.rs", git_commit)
    store_src = rust_source(repo_root, "store.rs", git_commit)
    orch_src = rust_source(repo_root, "orchestrator.rs", git_commit)
    shutdown_src = rust_source(repo_root, "shutdown.rs", git_commit)
    runners_src = rust_source(repo_root, "runners.rs", git_commit)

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
    acquire_fn = r"fn acquire_due_delivery_leases_with_clock\b"
    if not re.search(acquire_fn, store_src):
        acquire_fn = r"fn acquire_due_delivery_leases_fenced\b"
    if not re.search(acquire_fn, store_src):
        acquire_fn = r"fn acquire_due_delivery_leases\b"
    acquire_body = extract_fn_body(store_src, acquire_fn, max_chars=16000)
    acquire_checks_active_account = "ca.status = 'active'" in acquire_body
    acquire_blocks_in_flight_for_account = (
        "('leased', 'uploading', 'submitting', 'ambiguous')" in acquire_body
        and "in_flight_for_account > 0" in acquire_body
    )
    acquire_generates_unique_token = "Uuid::new_v4()" in acquire_body

    # 4. store.rs transition_delivery atomicity (single Immediate tx + WHERE id = ? AND status = ?)
    td_fn = r"fn transition_delivery_guarded\b"
    if not re.search(td_fn, store_src):
        td_fn = r"fn transition_delivery_fenced\b"
    if not re.search(td_fn, store_src):
        td_fn = r"fn transition_delivery\b"
    td_body = extract_fn_body(store_src, td_fn, max_chars=12000)
    td_uses_immediate_tx = "TransactionBehavior::Immediate" in td_body
    td_checks_expected_status = bool(re.search(r"WHERE\s+id\s*=\s*\?\d+\s+AND\s+status\s*=", td_body, re.IGNORECASE))
    transition_delivery_is_atomic_cas = td_uses_immediate_tx and td_checks_expected_status

    # 5. Lease fencing check across acquire / execute_leased_delivery / transition_delivery_fenced
    exec_body = extract_fn_body(orch_src, r"async fn execute_leased_delivery", max_chars=16000)
    exec_code = compact_rust(exec_body)
    submit_admission_is_atomic = uses_guarded_submit_admission(store_src, td_body, exec_code)
    submit_step = (
        "self.store.transition_delivery_to_submitting(&leased,account.binding_revision,"
        if submit_admission_is_atomic
        else "transition_delivery_fenced(&delivery.id,DraftDeliveryStatus::Submitting,"
        "None,true,false,None,None,false,lease_owner,self.clock.now(),)"
    )
    execute_checks_lease_fencing = (
        acquire_generates_unique_token
        and bool(re.search(r"AND\s+lease_owner\s*=\s*\?\d+", td_body, re.IGNORECASE))
        and in_source_order(
            exec_code,
            "letlease_owner=Some(lease_token.as_str());",
            "transition_delivery_fenced(&delivery.id,DraftDeliveryStatus::Uploading,"
            "None,false,false,None,None,false,lease_owner,self.clock.now(),)",
            submit_step,
        )
    )

    scheduler_body = extract_fn_body(orch_src, r"pub async fn scheduler_tick")
    runner_body = extract_fn_body(runners_src, r"async fn run_json_subprocess")
    reconcile_body = extract_fn_body(orch_src, r"async fn reconcile_delivery_via_probe", max_chars=14000)

    # 6. Direct Submitting -> Scheduled transition on runner errors without reconciliation
    post_submit_code = compact_rust(exec_body).partition("letrunner_res=")[2]
    direct_retry_from_submitting = (
        "DraftDeliveryStatus::Scheduled" in post_submit_code
        and ("submitting", "scheduled") in edges
    )

    startup_body = extract_fn_body(orch_src, r"pub fn startup_recover")
    shutdown_body = extract_fn_body(shutdown_src, r"pub async fn begin_shutdown")

    return CodeFacts(
        valid_transitions=frozenset(edges),
        recover_submitting_target=recover_submitting_target,
        acquire_checks_active_account=acquire_checks_active_account,
        acquire_blocks_in_flight_for_account=acquire_blocks_in_flight_for_account,
        transition_delivery_is_atomic_cas=transition_delivery_is_atomic_cas,
        execute_checks_lease_fencing=execute_checks_lease_fencing,
        submit_admission_is_atomic=submit_admission_is_atomic,
        submission_deadline=submission_deadline_from_source(acquire_body, exec_body, orch_src, submit_admission_is_atomic),
        scheduler_uses_fresh_lease_clock=uses_fresh_lease_clock(scheduler_body, acquire_body),
        scheduler_keeps_lease_workers_exclusive=keeps_scheduler_lock_in_workers(scheduler_body),
        submission_and_probe_share_profile_lock=shares_external_profile_admission(runners_src, exec_body, reconcile_body),
        runner_killed_on_cancellation=".kill_on_drop(true)" in runner_body,
        reconciliation_checks_generation_before_probe=in_source_order(
            compact_rust(reconcile_body),
            "self.browser_runner.prepare(",
            "self.store.ensure_delivery_reconciliation_current(delivery,&account)?;",
            "prepared.execute(req)",
        ),
        reconciliation_checks_generation=reconciles_against_original_generation(store_src, td_body, reconcile_body),
        direct_retry_from_submitting=direct_retry_from_submitting,
        startup_recovers_in_flight="recover_interrupted_deliveries(now, true)" in startup_body,
        shutdown_recovers_in_flight="recover_interrupted_deliveries(now, true)" in shutdown_body,
        shutdown_blocks_new_submit="letrunner_res=ifself.shutdown.is_shutting_down(){Err(" in compact_rust(exec_body),
    )


MAX_ATTEMPTS = 3
MAX_REMOTE_DRAFTS = 2
MAX_RECONCILIATION_ATTEMPTS = 2
LEASE_TICKS = 3
LEASE_SAFETY_TICKS = 1
RETRY_BACKOFF_TICKS = 1
MAX_BROWSER_OPERATIONS = 2
IN_FLIGHT_STATUSES = ("leased", "uploading", "submitting")


class WorkerPhase(str, Enum):
    IDLE = "idle"
    PREFLIGHT = "preflight"
    WAITING_FOR_BROWSER = "waiting_for_browser"
    UPLOADING = "uploading"
    STARTING_RUNNER = "starting_runner"
    RUNNING = "running"
    REMOTE_CREATED = "remote_created"
    ORPHANED_RUNNER = "orphaned_runner"


BROWSER_HELD_BY_WORKER = (
    WorkerPhase.UPLOADING,
    WorkerPhase.STARTING_RUNNER,
    WorkerPhase.RUNNING,
    WorkerPhase.REMOTE_CREATED,
)
RUNNER_STARTED = (WorkerPhase.RUNNING, WorkerPhase.REMOTE_CREATED)
NO_WORKER_TASK = (WorkerPhase.IDLE, WorkerPhase.ORPHANED_RUNNER)


@dataclass(frozen=True)
class Worker:
    phase: WorkerPhase = WorkerPhase.IDLE
    lease_ticks: int = 0
    runner_ticks: int | None = None


@dataclass(frozen=True)
class Lease:
    owner: int
    ticks: int


class ProbePhase(str, Enum):
    IDLE = "idle"
    WAITING_FOR_BROWSER = "waiting_for_browser"
    OBSERVING = "observing"
    RECORDING = "recording"
    STALE_WRITE = "stale_write"


@dataclass(frozen=True)
class Reconciler:
    phase: ProbePhase = ProbePhase.IDLE
    target: str | None = None
    expected_attempt: int = 0
    expected_reconciliations: int = 0


@dataclass(frozen=True)
class State:
    db_status: str = "scheduled"
    lease: Lease | None = None
    quarantined: bool = False
    external_profile: bool = False
    workers: tuple[Worker, Worker] = (Worker(), Worker())
    reconcilers: tuple[Reconciler, Reconciler] = (Reconciler(), Reconciler())
    remote_drafts: int = 0
    attempts: int = 0
    reconciliation_attempts: int = 0
    retry_ticks: int = 0
    shutting_down: bool = False
    delivered_ever: bool = False
    quarantined_lease: bool = False
    crash_retried_without_probe: bool = False
    failure_retried_without_probe: bool = False
    submit_started_after_expiry: bool = False


def can_transition(facts: CodeFacts, src: str, dst: str) -> bool:
    return (src, dst) in facts.valid_transitions


def with_status(state: State, status: str, *, keep_lease: bool = False, **changes) -> State:
    return replace(
        state,
        db_status=status,
        lease=state.lease if keep_lease else None,
        delivered_ever=state.delivered_ever or status == "delivered",
        **changes,
    )


def with_worker(state: State, worker_id: int, worker: Worker) -> State:
    workers = (worker, state.workers[1]) if worker_id == 0 else (state.workers[0], worker)
    return replace(state, workers=workers)


def with_reconciler(state: State, probe_id: int, probe: Reconciler) -> State:
    probes = (probe, state.reconcilers[1]) if probe_id == 0 else (state.reconcilers[0], probe)
    return replace(state, reconcilers=probes)


def owns_lease(state: State, worker_id: int, facts: CodeFacts) -> bool:
    return not facts.execute_checks_lease_fencing or (
        state.lease is not None and state.lease.owner == worker_id
    )


def browser_slot_available(state: State, facts: CodeFacts) -> bool:
    occupied = sum(worker.phase in BROWSER_HELD_BY_WORKER for worker in state.workers)
    occupied += sum(probe.phase == ProbePhase.OBSERVING for probe in state.reconcilers)
    has_profile_lock = state.external_profile and facts.submission_and_probe_share_profile_lock
    capacity = 1 if has_profile_lock else MAX_BROWSER_OPERATIONS
    return occupied < capacity


def advance_clock(state: State) -> State:
    def tick(remaining: int) -> int:
        return max(remaining - 1, 0)

    def tick_worker(worker: Worker) -> Worker:
        return replace(
            worker,
            lease_ticks=tick(worker.lease_ticks),
            runner_ticks=None if worker.runner_ticks is None else tick(worker.runner_ticks),
        )

    return replace(
        state,
        workers=(tick_worker(state.workers[0]), tick_worker(state.workers[1])),
        lease=None if state.lease is None else replace(state.lease, ticks=tick(state.lease.ticks)),
        retry_ticks=tick(state.retry_ticks),
    )


def recover(state: State, facts: CodeFacts) -> State:
    if state.db_status not in IN_FLIGHT_STATUSES:
        return state
    interrupted_submit = state.db_status == "submitting"
    target = facts.recover_submitting_target if interrupted_submit else "scheduled"
    if not can_transition(facts, state.db_status, target):
        return state
    return with_status(
        state,
        target,
        crash_retried_without_probe=(
            state.crash_retried_without_probe or (interrupted_submit and target != "ambiguous")
        ),
    )


def worker_finishes(
    state: State,
    worker_id: int,
    facts: CodeFacts,
    target: str,
    next_worker: Worker = Worker(),
    **changes,
) -> State:
    finished = with_worker(state, worker_id, next_worker)
    if owns_lease(state, worker_id, facts) and can_transition(facts, state.db_status, target):
        return with_status(finished, target, **changes)
    return finished


def worker_steps(state: State, worker_id: int, facts: CodeFacts) -> Iterable[Tuple[str, State]]:
    worker = state.workers[worker_id]
    phase = worker.phase
    label = f"Worker{worker_id + 1}"

    if phase == WorkerPhase.IDLE:
        return

    if phase == WorkerPhase.ORPHANED_RUNNER:
        if state.remote_drafts < MAX_REMOTE_DRAFTS:
            yield (
                f"{label} uncancelled sidecar saves remote draft #{state.remote_drafts + 1}",
                with_worker(replace(state, remote_drafts=state.remote_drafts + 1), worker_id, Worker()),
            )
        return

    if phase not in RUNNER_STARTED:
        if state.shutting_down and facts.shutdown_blocks_new_submit:
            target = "ambiguous" if phase == WorkerPhase.STARTING_RUNNER else "scheduled"
            yield (
                f"{label} sees shutdown before invoking the runner and records {target}",
                worker_finishes(state, worker_id, facts, target),
            )
            return
        expired_budget = (
            facts.submission_deadline == SubmissionDeadline.LEASE
            and worker.lease_ticks <= LEASE_SAFETY_TICKS
        )
        if expired_budget:
            target = "ambiguous" if phase == WorkerPhase.STARTING_RUNNER else "scheduled"
            yield (
                f"{label} observes exhausted lease budget in {phase.value}, returns {target}",
                worker_finishes(
                    state, worker_id, facts, target,
                    retry_ticks=RETRY_BACKOFF_TICKS if target == "scheduled" else 0,
                ),
            )
            return

        if phase == WorkerPhase.PREFLIGHT:
            if state.quarantined:
                yield (
                    f"{label} returns a lease when account is quarantined before preflight",
                    worker_finishes(state, worker_id, facts, "scheduled"),
                )
            else:
                yield (
                    f"{label} preflight completes and waits for browser admission",
                    with_worker(state, worker_id, replace(worker, phase=WorkerPhase.WAITING_FOR_BROWSER)),
                )
            return

        if phase != WorkerPhase.STARTING_RUNNER and not owns_lease(state, worker_id, facts):
            yield (f"{label} loses its lease before submit", with_worker(state, worker_id, Worker()))
            return

        if phase == WorkerPhase.WAITING_FOR_BROWSER:
            if browser_slot_available(state, facts) and can_transition(facts, state.db_status, "uploading"):
                admitted = with_worker(state, worker_id, replace(worker, phase=WorkerPhase.UPLOADING))
                yield (
                    f"{label} obtains browser admission and persists Uploading",
                    with_status(admitted, "uploading", keep_lease=True),
                )
            return

        if phase == WorkerPhase.UPLOADING:
            if state.quarantined and facts.submit_admission_is_atomic:
                yield (
                    f"{label} defers submission after the store sees the quarantined account",
                    worker_finishes(state, worker_id, facts, "scheduled", retry_ticks=RETRY_BACKOFF_TICKS),
                )
                return
            if state.attempts < MAX_ATTEMPTS and can_transition(facts, state.db_status, "submitting"):
                submitting = with_worker(state, worker_id, replace(worker, phase=WorkerPhase.STARTING_RUNNER))
                yield (
                    f"{label} persists Submitting before starting the browser runner",
                    with_status(submitting, "submitting", keep_lease=True, attempts=state.attempts + 1),
                )
            return

        if facts.submission_deadline == SubmissionDeadline.LEASE:
            runner_ticks = worker.lease_ticks - LEASE_SAFETY_TICKS
        elif facts.submission_deadline == SubmissionDeadline.RELATIVE:
            runner_ticks = LEASE_TICKS - LEASE_SAFETY_TICKS
        else:
            runner_ticks = None
        starting = with_worker(
            state, worker_id, replace(worker, phase=WorkerPhase.RUNNING, runner_ticks=runner_ticks),
        )
        yield (
            f"{label} starts UploadAndSaveDraft with {worker.lease_ticks} lease tick(s) remaining",
            replace(starting, submit_started_after_expiry=(
                state.submit_started_after_expiry or worker.lease_ticks == 0
            )),
        )
        return

    if phase == WorkerPhase.RUNNING and state.remote_drafts < MAX_REMOTE_DRAFTS:
        saved = with_worker(state, worker_id, replace(worker, phase=WorkerPhase.REMOTE_CREATED))
        yield (
            f"{label} UploadAndSaveDraft saves remote draft #{state.remote_drafts + 1}",
            replace(saved, remote_drafts=state.remote_drafts + 1),
        )

    if worker.runner_ticks == 0:
        orphan = Worker()
        if not facts.runner_killed_on_cancellation and phase == WorkerPhase.RUNNING:
            orphan = replace(worker, phase=WorkerPhase.ORPHANED_RUNNER)
        yield (
            f"{label} polls elapsed runner deadline, cancels submit, and records Ambiguous with its lease token",
            worker_finishes(state, worker_id, facts, "ambiguous", orphan),
        )

    yield (
        f"{label} submit returns an uncertain result and records Ambiguous with its lease token",
        worker_finishes(state, worker_id, facts, "ambiguous"),
    )

    if phase == WorkerPhase.REMOTE_CREATED:
        yield (
            f"{label} submit returns a remote draft ID and records Delivered with its lease token",
            worker_finishes(state, worker_id, facts, "delivered"),
        )

    if facts.direct_retry_from_submitting:
        yield (
            f"{label} submit failure schedules a retry without reconciliation",
            worker_finishes(
                state,
                worker_id,
                facts,
                "scheduled",
                failure_retried_without_probe=(
                    state.failure_retried_without_probe or phase == WorkerPhase.REMOTE_CREATED
                ),
            ),
        )


def probe_revision_is_current(state: State, probe: Reconciler) -> bool:
    return (
        state.db_status == "ambiguous"
        and state.lease is None
        and state.attempts == probe.expected_attempt
        and state.reconciliation_attempts == probe.expected_reconciliations
    )


def reconcile_steps(state: State, probe_id: int, facts: CodeFacts) -> Iterable[Tuple[str, State]]:
    probe = state.reconcilers[probe_id]
    label = f"Probe{probe_id + 1}"
    if probe.phase == ProbePhase.IDLE:
        symmetric_idle = probe_id == 1 and state.reconcilers[0].phase == ProbePhase.IDLE
        if not symmetric_idle and not state.shutting_down and state.db_status == "ambiguous" and not state.quarantined:
            yield (
                f"scheduler or operator starts {label} for Ambiguous attempt {state.attempts}",
                with_reconciler(
                    state, probe_id,
                    Reconciler(
                        ProbePhase.WAITING_FOR_BROWSER,
                        expected_attempt=state.attempts,
                        expected_reconciliations=state.reconciliation_attempts,
                    ),
                ),
            )

    elif probe.phase == ProbePhase.WAITING_FOR_BROWSER:
        if browser_slot_available(state, facts):
            if facts.reconciliation_checks_generation_before_probe and not probe_revision_is_current(state, probe):
                yield (
                    f"{label} discards stale delivery revision before reading the remote drafts",
                    with_reconciler(state, probe_id, Reconciler()),
                )
            else:
                yield (
                    f"{label} obtains browser admission and starts reading the remote drafts",
                    with_reconciler(state, probe_id, replace(probe, phase=ProbePhase.OBSERVING)),
                )

    elif probe.phase == ProbePhase.OBSERVING:
        observed_target = "delivered" if state.remote_drafts else "scheduled"
        indeterminate_target = (
            "needs_manual_reconciliation"
            if probe.expected_reconciliations + 1 >= MAX_RECONCILIATION_ATTEMPTS
            else "ambiguous"
        )
        outcomes = (
            ("Found" if state.remote_drafts else "Absent", observed_target),
            ("Indeterminate", indeterminate_target),
        )
        for result, target in outcomes:
            yield (
                f"{label} observes {result} for attempt {probe.expected_attempt}",
                with_reconciler(state, probe_id, replace(probe, phase=ProbePhase.RECORDING, target=target)),
            )

    elif probe.target is not None:
        target = probe.target
        ready = with_reconciler(state, probe_id, Reconciler())
        if probe.phase == ProbePhase.STALE_WRITE:
            yield (f"{label} overwrites current status with stale {target} without CAS", with_status(ready, target))
        elif (
            (facts.reconciliation_checks_generation and not probe_revision_is_current(state, probe))
            or not can_transition(facts, state.db_status, target)
        ):
            yield (f"{label} discards {target} recorded for an older delivery revision", ready)
        elif facts.transition_delivery_is_atomic_cas:
            scheduled = target == "scheduled"
            yield (
                f"{label} records {target} for attempt {state.attempts}" + (" with retry backoff" if scheduled else ""),
                with_status(
                    ready, target,
                    retry_ticks=RETRY_BACKOFF_TICKS if scheduled else 0,
                    reconciliation_attempts=min(state.reconciliation_attempts + 1, MAX_RECONCILIATION_ATTEMPTS),
                ),
            )
        else:
            yield (
                f"{label} validates {target} against {state.db_status} before a separate write",
                with_reconciler(state, probe_id, replace(probe, phase=ProbePhase.STALE_WRITE)),
            )


def next_states(state: State, facts: CodeFacts) -> Iterable[Tuple[str, State]]:
    yield (
        "quarantine account" if not state.quarantined else "operator restores quarantined account",
        replace(state, quarantined=not state.quarantined),
    )

    elapsed = advance_clock(state)
    if elapsed != state:
        yield ("clock advances without requiring workers to be polled", elapsed)

    workers_active = any(worker.phase not in NO_WORKER_TASK for worker in state.workers)
    scheduler_ready = not state.shutting_down and (
        not facts.scheduler_keeps_lease_workers_exclusive or not workers_active
    )
    if scheduler_ready and state.lease is not None and state.lease.ticks == 0:
        recovered = recover(state, facts)
        if recovered != state:
            yield (f"scheduler recovers expired {state.db_status} to {recovered.db_status}", recovered)

    account_ok = not state.quarantined or not facts.acquire_checks_active_account
    if scheduler_ready and state.db_status == "scheduled" and account_ok and not state.retry_ticks:
        worker_id = next((idx for idx, worker in enumerate(state.workers) if worker.phase == WorkerPhase.IDLE), None)
        if worker_id is not None and state.attempts < MAX_ATTEMPTS:
            min_ticks = LEASE_TICKS if facts.scheduler_uses_fresh_lease_clock else 0
            for remaining in range(LEASE_TICKS, min_ticks - 1, -1):
                leased = with_worker(state, worker_id, Worker(WorkerPhase.PREFLIGHT, remaining))
                yield (
                    f"scheduler leases Worker{worker_id + 1} with {remaining} tick(s) left "
                    "after reconciliation and canary waits",
                    replace(
                        leased,
                        db_status="leased",
                        lease=Lease(worker_id, remaining),
                        quarantined_lease=state.quarantined_lease or state.quarantined,
                    ),
                )

    for worker_id in range(len(state.workers)):
        yield from worker_steps(state, worker_id, facts)

    if not state.shutting_down and (workers_active or state.lease is not None):
        yield ("begin_shutdown stops new scheduler and probe work", replace(state, shutting_down=True))
    if state.shutting_down and facts.shutdown_recovers_in_flight:
        recovered = recover(state, facts)
        if recovered != state:
            yield (f"shutdown force-recovers {state.db_status} to {recovered.db_status}", recovered)

    if workers_active or state.lease is not None or state.shutting_down:
        restarted = replace(
            state, workers=(Worker(), Worker()), reconcilers=(Reconciler(), Reconciler()), shutting_down=False,
        )
        if facts.startup_recovers_in_flight:
            restarted = recover(restarted, facts)
        yield (f"process stops and startup recovery leaves {restarted.db_status}", restarted)

    for probe_id in range(len(state.reconcilers)):
        yield from reconcile_steps(state, probe_id, facts)

    if state.remote_drafts and can_transition(facts, state.db_status, "delivered"):
        if state.db_status in ("ambiguous", "needs_manual_reconciliation"):
            yield ("operator verifies the draft and marks Delivered", with_status(state, "delivered"))


INVARIANTS = {
    "QuarantinedAccountNeverLeased": {
        "promise": "A quarantined account is never leased a new draft delivery by acquire_due_delivery_leases.",
        "harm": "Automating a risk-flagged or captcha-blocked account triggers platform suspension.",
        "check": lambda state: not state.quarantined_lease,
    },
    "CrashDuringSubmittingRecoversToAmbiguous": {
        "promise": "Recovery changes an interrupted Submitting delivery only to Ambiguous.",
        "harm": "Blindly rescheduling an interrupted submit without remote reconciliation duplicates remote drafts.",
        "check": lambda state: not state.crash_retried_without_probe,
    },
    "DeliveredIsTerminal": {
        "promise": "Once a delivery reaches Delivered, no concurrent transition_delivery call can overwrite it back to a non-terminal state.",
        "harm": "An already-saved remote draft is overwritten back to Scheduled or NeedsManualReconciliation and can be re-submitted.",
        "check": lambda state: not state.delivered_ever or state.db_status == "delivered",
    },
    "NoUnreconciledRetryAfterSubmitting": {
        "promise": "After a submit has created a remote draft, error handling never transitions directly back to Scheduled without reconciliation.",
        "harm": "Transient network or auth errors occurring after remote save reschedule the job and create duplicate drafts.",
        "check": lambda state: not state.failure_retried_without_probe,
    },
    "AtMostOnceRemoteDraft": {
        "promise": "At most one remote draft is saved per delivery in the modeled interleavings.",
        "harm": "Duplicate Xiaohongshu drafts are created for the same approved rendition.",
        "check": lambda state: state.remote_drafts <= 1,
    },
    "SubmitStartsBeforeLeaseExpiry": {
        "promise": "UploadAndSaveDraft starts while its original lease still has time remaining.",
        "harm": "A worker that uses an expired lease can run while the scheduler recovers or reassigns the delivery.",
        "check": lambda state: not state.submit_started_after_expiry,
    },
}


def run_bfs(facts: CodeFacts, selected_invariants: List[str]) -> Dict[str, object]:
    started = time.perf_counter()
    built_in = State()
    starts = [built_in]
    if facts.submission_and_probe_share_profile_lock:
        starts.append(replace(built_in, external_profile=True))
    queue: deque[State] = deque(starts)
    parent: Dict[State, Optional[Tuple[State, str]]] = dict.fromkeys(starts)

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
            workers = ", ".join(
                f"w{idx + 1}={worker.phase.value}({worker.lease_ticks}, {worker.runner_ticks})"
                for idx, worker in enumerate(cur.workers)
            )
            probes = ", ".join(
                f"probe{idx + 1}={probe.phase.value}({probe.expected_attempt})"
                for idx, probe in enumerate(cur.reconcilers)
            )
            lease = "-" if cur.lease is None else f"w{cur.lease.owner + 1}/{cur.lease.ticks}"
            trace.append(
                f"{action}  => [db={cur.db_status}, lease={lease}, {workers}, "
                f"{probes}, remote_drafts={cur.remote_drafts}]"
            )
            cur = prev
        trace.reverse()
        return trace

    while queue:
        cur = queue.popleft()
        for inv_name in selected_invariants:
            if inv_name not in violations and not INVARIANTS[inv_name]["check"](cur):
                violations[inv_name] = reconstruct(cur)
        if len(violations) == len(selected_invariants):
            break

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
            "concurrent_workers": len(built_in.workers),
            "concurrent_reconcilers": len(built_in.reconcilers),
            "max_submit_attempts": MAX_ATTEMPTS,
            "reconciliation_attempt_limit": MAX_RECONCILIATION_ATTEMPTS,
            "lease_ticks": LEASE_TICKS,
            "lease_safety_ticks": LEASE_SAFETY_TICKS,
            "retry_backoff_ticks": RETRY_BACKOFF_TICKS,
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
            "submit_admission_is_atomic": facts.submit_admission_is_atomic,
            "submission_deadline": facts.submission_deadline.value,
            "scheduler_uses_fresh_lease_clock": facts.scheduler_uses_fresh_lease_clock,
            "scheduler_keeps_lease_workers_exclusive": facts.scheduler_keeps_lease_workers_exclusive,
            "submission_and_probe_share_profile_lock": facts.submission_and_probe_share_profile_lock,
            "runner_killed_on_cancellation": facts.runner_killed_on_cancellation,
            "reconciliation_checks_generation_before_probe": facts.reconciliation_checks_generation_before_probe,
            "reconciliation_checks_generation": facts.reconciliation_checks_generation,
            "direct_retry_from_submitting": facts.direct_retry_from_submitting,
            "startup_recovers_in_flight": facts.startup_recovers_in_flight,
            "shutdown_recovers_in_flight": facts.shutdown_recovers_in_flight,
            "shutdown_blocks_new_submit": facts.shutdown_blocks_new_submit,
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
    parser.add_argument("--git-ref", help="Extract Rust facts from a Git commit instead of the working tree")
    args = parser.parse_args()

    selected = args.check if args.check else list(INVARIANTS.keys())
    git_commit = None
    if args.git_ref:
        git_commit = subprocess.run(
            ["git", "rev-parse", "--verify", "--end-of-options", f"{args.git_ref}^{{commit}}"],
            cwd=REPO_ROOT,
            check=True,
            capture_output=True,
            encoding="utf-8",
        ).stdout.strip()
    facts = extract_code_facts(git_commit=git_commit)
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
