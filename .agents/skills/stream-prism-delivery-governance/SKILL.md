---
name: stream-prism-delivery-governance
description: "Apply StreamPrism's project-local governance overlay to materially ambiguous, cross-boundary, continuity-risking, externally side-effecting, irreversible, or recovery work. Routine implement/check handoffs and ordinary reversible commits remain on the basic Trellis path."
---

# StreamPrism Delivery Governance Adapter

This skill is a thin execution adapter. The sole normative overlay is
`.trellis/spec/guides/delivery-governance.md`.

1. Read the canonical contract completely before taking a governed action.
2. Evaluate activation through GOV-01. If inactive, return to the ordinary
   Trellis lifecycle without adding governance ceremony.
3. When active, copy
   `.trellis/spec/guides/delivery-governance-template.md` to the active task as
   `governance.md` and record instance evidence there. Do not copy policy prose.
4. Carry the active task, stable `goal_id`, bounded objective, acceptance,
   authority, and termination in every governed dispatch (GOV-05/GOV-06).
5. Use a bounded native worker or the existing Chatroom mechanism for an
   unresolved material judgment. End that decision goal at convergence
   (GOV-04/GOV-05).
6. For path review through the channel runtime, explicitly inject the canonical
   contract and current task evidence when spawning `--agent path-reviewer`.
   Resume the same worker/session and goal identity at later gates. The agent
   card does not auto-attach files (GOV-06 through GOV-08).
7. For final audit, spawn a fresh `--agent completion-auditor` with the
   canonical contract, original requirements, and current evidence matrix
   explicitly injected (GOV-13).
8. Record retries and safe replay in the task evidence under GOV-09/GOV-10.
   Supported MVP paths are coordinator-observed native-child retry while the
   parent remains active and Trellis channel worker resume/respawn while the
   coordinator remains alive. Do not claim that this adapter restarts a lost
   main host conversation.
9. Capture reusable learning only through GOV-14 and the normal Trellis
   spec-update step.

For channel agents, a spawn must include the canonical contract and the task
record, for example:

```bash
trellis channel spawn <channel> --agent path-reviewer --as path-reviewer \
  --file .trellis/spec/guides/delivery-governance.md \
  --file <task>/governance.md --cwd "$PWD"
```

Send the stable `goal_id`, bounded gate objective, acceptance, authority, and
termination in the worker message. Use the runtime's explicit goal mode when
it provides one. On retry, resume the same goal/session; never silently replace
it with a narrower task.

This adapter is the checked Codex/shared project-local MVP surface. It makes no
support claim for unimplemented platform skill roots.
