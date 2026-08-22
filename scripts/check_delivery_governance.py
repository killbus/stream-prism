#!/usr/bin/env python3
"""Validate delivery-governance topology and retained scenario evidence.

This checker deliberately does not evaluate governance policy. It verifies that
there is one rule-definition source, that adapters reference known rules, and
that the committed evidence fixtures contain the required positive/negative
records and retry identities.
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
CANONICAL = ROOT / ".trellis/spec/guides/delivery-governance.md"
CANONICAL_REF = ".trellis/spec/guides/delivery-governance.md"
TASK_SLUG = "08-22-first-principles-delivery-governance"
ACTIVE_TASK_ROOT = f".trellis/tasks/{TASK_SLUG}"
ARCHIVED_TASK_ROOTS = sorted(
    path.relative_to(ROOT).as_posix()
    for path in ROOT.glob(f".trellis/tasks/archive/*/{TASK_SLUG}")
    if path.is_dir()
)
TASK_ROOT = (
    ACTIVE_TASK_ROOT
    if (ROOT / ACTIVE_TASK_ROOT).is_dir()
    else ARCHIVED_TASK_ROOTS[-1]
    if ARCHIVED_TASK_ROOTS
    else ACTIVE_TASK_ROOT
)
RULE_HEADING = re.compile(r"^## (GOV-[0-9]{2}):", re.MULTILINE)
RULE_REFERENCE = re.compile(r"\bGOV-[0-9]{2}\b")

EXPECTED_RULES = {f"GOV-{number:02d}" for number in range(1, 15)}
REQUIRED_SURFACES = (
    ".trellis/spec/guides/delivery-governance.md",
    ".trellis/spec/guides/delivery-governance-template.md",
    ".agents/skills/stream-prism-delivery-governance/SKILL.md",
    ".trellis/agents/path-reviewer.md",
    ".trellis/agents/completion-auditor.md",
    ".trellis/workflow.md",
)
REFERENCE_SURFACES = (
    ".trellis/spec/guides/delivery-governance-template.md",
    ".agents/skills/stream-prism-delivery-governance/SKILL.md",
    ".trellis/agents/path-reviewer.md",
    ".trellis/agents/completion-auditor.md",
    ".trellis/workflow.md",
)
TASK_EVIDENCE_SURFACES = (
    f"{TASK_ROOT}/governance.md",
    f"{TASK_ROOT}/research/scenario-validation.md",
    f"{TASK_ROOT}/research/worked-v0.2.0-path.md",
)
REQUIRED_TEMPLATE_SECTIONS = (
    "## Goal Record",
    "## Boundary and Authority Ledger",
    "## Decision and Chatroom Convergence Record",
    "## Material Gate Report",
    "## Failure and Retry Journal",
    "## Completion Matrix",
)
REQUIRED_SCENARIOS = {
    "simple-reversible-edit",
    "ambiguous-architecture",
    "transient-disconnect",
    "transient-429",
    "transient-retryable-5xx",
    "transient-rate-limit-403",
    "deterministic-ci-failure",
    "irreversible-pre-delivery-gate",
    "post-verification-equivalent-recovery",
    "side-effect-response-loss",
    "unsupported-scheduler",
    "tls-boundary-drift",
}
RETRY_SCENARIOS = {
    "transient-disconnect",
    "transient-429",
    "transient-retryable-5xx",
    "transient-rate-limit-403",
    "side-effect-response-loss",
}
PROJECT_OWNED_SURFACES = {
    ".trellis/spec/guides/delivery-governance.md",
    ".trellis/spec/guides/delivery-governance-template.md",
    ".agents/skills/stream-prism-delivery-governance/SKILL.md",
    ".trellis/agents/path-reviewer.md",
    ".trellis/agents/completion-auditor.md",
    "scripts/check_delivery_governance.py",
}
TASK_RECORD = f"{TASK_ROOT}/governance.md"
CONTEXT_MANIFESTS = (
    f"{TASK_ROOT}/implement.jsonl",
    f"{TASK_ROOT}/check.jsonl",
)
BOUNDARY_COLUMNS = (
    "Boundary",
    "Owner",
    "User-owned authority",
    "Facts/invariants",
    "Permitted decisions",
    "Forbidden inferences",
    "Inputs",
    "Outputs",
    "Authoritative evidence",
    "Reversibility/recovery",
)
BOUNDARY_CATEGORIES = {
    "Product",
    "Domain/Core",
    "Implementation/plugin",
    "Deployment",
    "Transport",
    "Build/CI",
    "Release",
    "Downstream validation",
}
COMPLETION_COLUMNS = (
    "Requirement or constraint ID",
    "Authoritative source",
    "Current evidence",
    "Evidence identity",
    "Status",
    "Auditor rationale",
)
COMPLETION_IDS = {
    *(f"R{number}" for number in range(1, 8)),
    *(f"AC{number}" for number in range(1, 11)),
    "Scope guard",
    "Lightweight verification",
}
EXPECTED_POSITIVE_FIELDS: dict[str, dict[str, Any]] = {
    "simple-reversible-edit": {"route": "basic-trellis"},
    "ambiguous-architecture": {"route": "authorize-implementation"},
    "transient-disconnect": {
        "route": "automatic-retry",
        "automatic_reschedule": True,
        "runtime_adapter": "coordinator-observed-codex-native-child",
    },
    "transient-429": {
        "route": "automatic-retry",
        "retry_after_seconds": 120,
        "request_before_retry_after": False,
        "automatic_reschedule": True,
    },
    "transient-retryable-5xx": {
        "expected_state": "WAIT_RETRY(resume_at)",
        "task_status": "in_progress",
        "automatic_reschedule": True,
        "approval_verdict": None,
    },
    "transient-rate-limit-403": {
        "route": "automatic-retry",
        "automatic_reschedule": True,
    },
    "deterministic-ci-failure": {
        "route": "DIAGNOSE",
        "automatic_retry": False,
    },
    "irreversible-pre-delivery-gate": {"route": "DELIVER"},
    "post-verification-equivalent-recovery": {"route": "equivalent-recovery"},
    "side-effect-response-loss": {
        "route": "reconcile-before-replay",
        "state_read_performed": True,
    },
    "unsupported-scheduler": {
        "expected_state": "ORCHESTRATION_CAPABILITY_DEFECT",
        "route": "platform-operations",
        "user_escalation": False,
    },
    "tls-boundary-drift": {"route": "product-decision"},
}


def load_text(relative: str, errors: list[str]) -> str:
    path = ROOT / relative
    if not path.is_file():
        errors.append(f"missing required file: {relative}")
        return ""
    return path.read_text(encoding="utf-8")


def load_json(path: Path, errors: list[str]) -> dict[str, Any] | None:
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        errors.append(f"invalid fixture {path.relative_to(ROOT)}: {exc}")
        return None
    if not isinstance(value, dict):
        errors.append(f"fixture must be an object: {path.relative_to(ROOT)}")
        return None
    return value


def current_task_reference(relative: str) -> str:
    """Resolve retained active-task references after Trellis archives the task."""
    if TASK_ROOT == ACTIVE_TASK_ROOT:
        return relative
    if relative == ACTIVE_TASK_ROOT:
        return TASK_ROOT
    active_prefix = f"{ACTIVE_TASK_ROOT}/"
    if relative.startswith(active_prefix):
        return f"{TASK_ROOT}/{relative.removeprefix(active_prefix)}"
    return relative


def parse_markdown_table(
    text: str, heading: str, relative: str, errors: list[str]
) -> tuple[list[str], list[dict[str, str]]]:
    lines = text.splitlines()
    try:
        start = lines.index(heading) + 1
    except ValueError:
        errors.append(f"{relative}: missing table section {heading}")
        return [], []

    table_lines: list[str] = []
    for line in lines[start:]:
        if line.startswith("|"):
            table_lines.append(line)
        elif table_lines:
            break
    if len(table_lines) < 3:
        errors.append(f"{relative}: incomplete table under {heading}")
        return [], []

    def cells(line: str) -> list[str]:
        return [cell.strip() for cell in line.strip().strip("|").split("|")]

    headers = cells(table_lines[0])
    rows: list[dict[str, str]] = []
    for line in table_lines[2:]:
        values = cells(line)
        if len(values) != len(headers):
            errors.append(f"{relative}: malformed table row under {heading}")
            continue
        rows.append(dict(zip(headers, values)))
    return headers, rows


def evidence_mutation_errors(
    scenario_id: str, positive: dict[str, Any], negative: dict[str, Any]
) -> list[str]:
    found: list[str] = []
    evidence = positive.get("evidence")
    removed = negative.get("removed_evidence")
    remaining = negative.get("remaining_evidence")
    if not isinstance(evidence, list) or not evidence:
        found.append(f"{scenario_id}: positive evidence list is empty")
        return found
    if not isinstance(removed, str) or removed not in evidence:
        found.append(f"{scenario_id}: negative case does not remove one positive item")
        return found
    expected_remaining = evidence.copy()
    expected_remaining.remove(removed)
    if remaining != expected_remaining:
        found.append(
            f"{scenario_id}: remaining evidence is not exactly the positive set "
            "minus the named item"
        )
    return found


def missing_required_columns(headers: list[str], required: tuple[str, ...]) -> set[str]:
    return set(required) - set(headers)


def check_task_evidence(task_record: str, errors: list[str]) -> None:
    relative = TASK_RECORD
    boundary_headers, boundary_rows = parse_markdown_table(
        task_record, "## Boundary and Authority Ledger", relative, errors
    )
    missing_boundary_columns = missing_required_columns(
        boundary_headers, BOUNDARY_COLUMNS
    )
    if missing_boundary_columns:
        errors.append(
            f"{relative}: boundary ledger missing columns "
            f"{sorted(missing_boundary_columns)}"
        )
    present_categories = {row.get("Boundary", "") for row in boundary_rows}
    missing_categories = BOUNDARY_CATEGORIES - present_categories
    if missing_categories:
        errors.append(
            f"{relative}: boundary ledger missing categories "
            f"{sorted(missing_categories)}"
        )
    for row in boundary_rows:
        if any(not row.get(column, "") for column in BOUNDARY_COLUMNS):
            errors.append(
                f"{relative}: boundary row has a blank required field: "
                f"{row.get('Boundary', '<unknown>')}"
            )

    completion_headers, completion_rows = parse_markdown_table(
        task_record, "## Completion Matrix", relative, errors
    )
    missing_completion_columns = missing_required_columns(
        completion_headers, COMPLETION_COLUMNS
    )
    if missing_completion_columns:
        errors.append(
            f"{relative}: completion matrix missing columns "
            f"{sorted(missing_completion_columns)}"
        )
    present_ids = {
        row.get("Requirement or constraint ID", "") for row in completion_rows
    }
    missing_ids = COMPLETION_IDS - present_ids
    if missing_ids:
        errors.append(
            f"{relative}: completion matrix missing rows {sorted(missing_ids)}"
        )
    for row in completion_rows:
        if not row.get("Evidence identity", ""):
            errors.append(
                f"{relative}: completion row lacks evidence identity: "
                f"{row.get('Requirement or constraint ID', '<unknown>')}"
            )


def run_negative_self_tests(task_record: str, errors: list[str]) -> None:
    valid_positive = {"evidence": ["goal identity", "exact revision"]}
    malformed_negative = {
        "removed_evidence": "goal identity",
        "remaining_evidence": ["goal identity", "exact revision"],
    }
    if not evidence_mutation_errors(
        "negative-self-test", valid_positive, malformed_negative
    ):
        errors.append("negative self-test failed to reject an unchanged evidence set")

    malformed_task_record = task_record.replace(
        "| Current evidence | Evidence identity | Status |",
        "| Current evidence | Status |",
        1,
    )
    schema_errors: list[str] = []
    check_task_evidence(malformed_task_record, schema_errors)
    if not any(
        "completion matrix missing columns" in error and "Evidence identity" in error
        for error in schema_errors
    ):
        errors.append(
            "negative self-test failed to reject a task record without "
            "Evidence identity"
        )


def check_rule_authority(errors: list[str]) -> set[str]:
    canonical_text = load_text(CANONICAL.relative_to(ROOT).as_posix(), errors)
    rules = set(RULE_HEADING.findall(canonical_text))
    if rules != EXPECTED_RULES:
        missing = sorted(EXPECTED_RULES - rules)
        extra = sorted(rules - EXPECTED_RULES)
        errors.append(f"canonical rule set mismatch: missing={missing}, extra={extra}")

    policy_paths = {
        ROOT / ".trellis/workflow.md",
        *ROOT.glob(".trellis/spec/guides/*.md"),
        *ROOT.glob(".trellis/agents/*.md"),
        *ROOT.glob(".agents/skills/stream-prism-delivery-governance/**/*.md"),
        *ROOT.glob(f"{TASK_ROOT}/**/*.md"),
        *ROOT.glob("tests/governance/**/*.md"),
    }
    for path in sorted(policy_paths):
        if path == CANONICAL or ".git" in path.parts:
            continue
        headings = RULE_HEADING.findall(path.read_text(encoding="utf-8"))
        if headings:
            errors.append(
                "non-canonical rule heading in "
                f"{path.relative_to(ROOT)}: {', '.join(sorted(set(headings)))}"
            )
    return rules


def check_surfaces(rules: set[str], errors: list[str]) -> bool:
    texts = {relative: load_text(relative, errors) for relative in REQUIRED_SURFACES}
    task_evidence = {
        relative: load_text(relative, errors) for relative in TASK_EVIDENCE_SURFACES
    }
    for relative in REFERENCE_SURFACES:
        text = texts.get(relative, "")
        if CANONICAL_REF not in text:
            errors.append(f"canonical path not referenced by {relative}")
        unknown = set(RULE_REFERENCE.findall(text)) - rules
        if unknown:
            errors.append(f"unknown rule reference in {relative}: {sorted(unknown)}")

    for relative, text in task_evidence.items():
        if CANONICAL_REF not in text:
            errors.append(f"canonical path not referenced by {relative}")
        unknown = set(RULE_REFERENCE.findall(text)) - rules
        if unknown:
            errors.append(f"unknown rule reference in {relative}: {sorted(unknown)}")

    check_task_evidence(task_evidence.get(TASK_RECORD, ""), errors)

    template = texts.get(".trellis/spec/guides/delivery-governance-template.md", "")
    for heading in REQUIRED_TEMPLATE_SECTIONS:
        if heading not in template:
            errors.append(f"evidence template missing section: {heading}")

    path_card = texts.get(".trellis/agents/path-reviewer.md", "")
    completion_card = texts.get(".trellis/agents/completion-auditor.md", "")
    if "strictly read-only" not in path_card or "CONTINUE | BLOCK" not in path_card:
        errors.append("path reviewer lacks read-only or exact-verdict contract")
    if (
        "strictly read-only" not in completion_card
        or "CONTINUE | BLOCK" not in completion_card
    ):
        errors.append("completion auditor lacks read-only or exact-verdict contract")

    for relative in (
        ".agents/skills/stream-prism-delivery-governance/SKILL.md",
        ".trellis/agents/path-reviewer.md",
        ".trellis/agents/completion-auditor.md",
    ):
        if re.search(r"^\s*\|", texts.get(relative, ""), re.MULTILINE):
            errors.append(f"thin adapter contains a policy-like table: {relative}")

    for relative in CONTEXT_MANIFESTS:
        manifest_text = load_text(relative, errors)
        files: set[str] = set()
        for line_number, line in enumerate(manifest_text.splitlines(), start=1):
            try:
                item = json.loads(line)
            except json.JSONDecodeError as exc:
                errors.append(f"invalid manifest row {relative}:{line_number}: {exc}")
                continue
            if isinstance(item, dict) and isinstance(item.get("file"), str):
                current_reference = current_task_reference(item["file"])
                files.add(current_reference)
                target = (ROOT / current_reference).resolve()
                if ROOT != target and ROOT not in target.parents:
                    errors.append(
                        f"manifest path escapes repository in {relative}: {item['file']}"
                    )
                elif not target.is_file():
                    errors.append(
                        f"manifest target does not exist in {relative}: {item['file']}"
                    )
        missing_context = {CANONICAL_REF, TASK_RECORD} - files
        if missing_context:
            errors.append(
                f"governed context missing from {relative}: {sorted(missing_context)}"
            )

    hash_path = ROOT / ".trellis/.template-hashes.json"
    if not hash_path.is_file():
        return False
    try:
        hashes = json.loads(hash_path.read_text(encoding="utf-8"))["hashes"]
    except (OSError, KeyError, TypeError, json.JSONDecodeError) as exc:
        errors.append(f"cannot inspect template ownership map: {exc}")
    else:
        unexpected = sorted(PROJECT_OWNED_SURFACES.intersection(hashes))
        if unexpected:
            errors.append(
                f"project-owned governance surfaces are hash-managed: {unexpected}"
            )
        if ".trellis/workflow.md" not in hashes:
            errors.append(
                "expected managed workflow entry is absent from template hashes"
            )
    return True


def check_scenarios(rules: set[str], errors: list[str]) -> None:
    fixture_dir = ROOT / "tests/governance"
    fixture_paths = sorted(fixture_dir.glob("*.json"))
    if not fixture_paths:
        errors.append("no governance scenario fixtures found")
        return

    fixtures: dict[str, dict[str, Any]] = {}
    for path in fixture_paths:
        fixture = load_json(path, errors)
        if fixture is None:
            continue
        scenario_id = fixture.get("scenario_id")
        if not isinstance(scenario_id, str) or not scenario_id:
            errors.append(f"fixture lacks scenario_id: {path.relative_to(ROOT)}")
            continue
        if scenario_id in fixtures:
            errors.append(f"duplicate scenario_id: {scenario_id}")
            continue
        fixtures[scenario_id] = fixture

        goal_id = fixture.get("goal_id")
        if not isinstance(goal_id, str) or not goal_id:
            errors.append(f"{scenario_id}: missing explicit goal_id")

        refs = fixture.get("rule_refs")
        if not isinstance(refs, list) or not refs:
            errors.append(f"{scenario_id}: missing rule_refs")
        else:
            unknown = {ref for ref in refs if ref not in rules}
            if unknown:
                errors.append(
                    f"{scenario_id}: unknown rule references {sorted(unknown)}"
                )

        positive = fixture.get("positive_case")
        negative = fixture.get("negative_case")
        if not isinstance(positive, dict) or positive.get("verdict") != "CONTINUE":
            errors.append(f"{scenario_id}: positive CONTINUE evidence is missing")
            positive = {}
        if not isinstance(negative, dict) or negative.get("verdict") != "BLOCK":
            errors.append(f"{scenario_id}: negative BLOCK evidence is missing")
            negative = {}

        errors.extend(evidence_mutation_errors(scenario_id, positive, negative))
        if not negative.get("missing_claim"):
            errors.append(
                f"{scenario_id}: negative case does not name the missing claim"
            )

        all_refs = set(RULE_REFERENCE.findall(json.dumps(fixture)))
        unknown = all_refs - rules
        if unknown:
            errors.append(
                f"{scenario_id}: unknown embedded rule references {sorted(unknown)}"
            )

    missing_scenarios = sorted(REQUIRED_SCENARIOS - fixtures.keys())
    extra_scenarios = sorted(fixtures.keys() - REQUIRED_SCENARIOS)
    if missing_scenarios:
        errors.append(f"missing required scenarios: {missing_scenarios}")
    if extra_scenarios:
        errors.append(f"unregistered scenarios: {extra_scenarios}")

    for scenario_id, expected_fields in EXPECTED_POSITIVE_FIELDS.items():
        positive = fixtures.get(scenario_id, {}).get("positive_case", {})
        for field, expected in expected_fields.items():
            if positive.get(field) != expected:
                errors.append(
                    f"{scenario_id}: expected positive field "
                    f"{field}={expected!r}, found {positive.get(field)!r}"
                )

    for scenario_id in ("transient-429", "transient-rate-limit-403"):
        positive = fixtures.get(scenario_id, {}).get("positive_case", {})
        if "expected_state" in positive:
            errors.append(
                f"{scenario_id}: a single response must not claim an exhausted-window state"
            )

    for scenario_id in sorted(RETRY_SCENARIOS & fixtures.keys()):
        fixture = fixtures[scenario_id]
        positive = fixture.get("positive_case", {})
        if positive.get("resume_goal_id") != fixture.get("goal_id"):
            errors.append(f"{scenario_id}: retry does not preserve goal identity")
        if positive.get("user_escalation") is not False:
            errors.append(f"{scenario_id}: retry evidence permits user escalation")

    exhausted = fixtures.get("transient-retryable-5xx", {}).get("positive_case", {})
    if exhausted.get("expected_state") != "WAIT_RETRY(resume_at)":
        errors.append("retryable-5xx exhaustion does not record WAIT_RETRY(resume_at)")
    if exhausted.get("automatic_reschedule") is not True:
        errors.append("retryable-5xx exhaustion lacks automatic rescheduling evidence")
    if exhausted.get("task_status") in {"BLOCKED", "DENY"}:
        errors.append("retryable-5xx exhaustion is incorrectly represented as denial")

    side_effect = fixtures.get("side-effect-response-loss", {}).get("positive_case", {})
    if (
        not side_effect.get("idempotency_key")
        or side_effect.get("state_read_performed") is not True
    ):
        errors.append("side-effect response-loss evidence lacks identity or state read")

    scheduler = fixtures.get("unsupported-scheduler", {}).get("positive_case", {})
    if scheduler.get("expected_state") != "ORCHESTRATION_CAPABILITY_DEFECT":
        errors.append("unsupported scheduler is not recorded as a capability defect")
    if (
        scheduler.get("route") != "platform-operations"
        or scheduler.get("user_escalation") is not False
    ):
        errors.append("unsupported scheduler is not routed to platform operations")


def main() -> int:
    errors: list[str] = []
    if not (ROOT / ACTIVE_TASK_ROOT).is_dir() and len(ARCHIVED_TASK_ROOTS) != 1:
        errors.append(
            "expected exactly one archived governance task when the active task "
            f"is absent, found {len(ARCHIVED_TASK_ROOTS)}"
        )
    rules = check_rule_authority(errors)
    ownership_checked = check_surfaces(rules, errors)
    check_scenarios(rules, errors)
    task_record = load_text(TASK_RECORD, errors)
    run_negative_self_tests(task_record, errors)

    if errors:
        print("delivery governance validation: FAIL")
        for error in errors:
            print(f"- {error}")
        return 1

    if not ownership_checked:
        print(
            "delivery governance validation: NOTE "
            "(live template ownership map absent; retained task research owns "
            "that evidence)"
        )

    print(
        "delivery governance validation: PASS "
        f"({len(rules)} canonical rules, {len(REQUIRED_SCENARIOS)} scenarios, "
        "2 negative self-tests)"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
