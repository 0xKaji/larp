# `.agents/` — AI Reviewer & Contributor Customizations for `larpcity/larp`

This directory packages the project-wide rules, verification skills, and specialized reviewer roles for AI agents working on `larpcity/larp`. Everything here operationalizes [`AGENTS.md`](../AGENTS.md) and [`CONTRIBUTING.md`](../CONTRIBUTING.md) so AI reviewers evaluate **whether a PR should land** before diving into line-by-line code review.

## Layout

- `rules/larp-invariants.md` — Always-on hard invariants (PR #376 PSO blob scoping, platform gating, cache milestones, hygiene, revert-first policy).
- `skills/pr-review/SKILL.md` — End-to-end PR review workflow: "Should This Land?" gate -> related-PR grouping (`tools/pr-groups/`) & goal board (`tools/pr-goal-board/`) -> technical & hardware verification -> explicit verdict (`APPROVE`, `REQUEST-CHANGES`, `PARK`, `DECLINE`).
- `skills/shader-verify/SKILL.md` — Verification procedure for `crates/larp-shader/` and `shaders/` PRs (`larp_shader::sources()`, wave32 NVIDIA + wave64 AMD checks, `larp translate --jobs 8 <path>`, DXIL validation).
- `skills/gdkx-abi-verify/SKILL.md` — How to verify D3D12/GDKX struct layouts and ABI claims against an **optional, strictly local and gitignored** SDK directory (`LARP_GDKX_DIR`). Never commit proprietary SDK files.
- `agents/` — Role definitions for multi-agent reviews:
  - `pr-triage.md` — "Should This Land?" gate, `goal:*` fit, net cost, overlap/conflict check, merge order.
  - `shader-reviewer.md` — DXIL/RDNA translation, wave32/wave64, shader cache impact.
  - `gpu-abi-reviewer.md` — D3D12/GDKX ABI, PSO blob scoping (PR #376), memory/heap/barrier safety.
  - `adversarial-critic.md` — Hunts edge cases, unverified perf claims, cross-system interactions, and regression risks.

## Local-Only Reference Setup (Never Committed)

If you have a local GDKX reference tree for ABI verification, keep it **outside** the git repository (or in a gitignored directory) and point `LARP_GDKX_DIR` at it. Proprietary SDKs, binaries, and dumps must never enter version control (`AGENTS.md` §1).
