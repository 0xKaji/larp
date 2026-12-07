---
name: pr-review
description: >-
  Structured PR review and verification workflow for larpcity/larp. Enforces the
  "Should This Land?" gate (goal fit, net cost, env-var plan, overlap check) before
  line-by-line code review, checks related PR groups and the per-goal pros/cons board,
  and produces one of the 4 explicit verdicts (APPROVE, REQUEST-CHANGES, PARK, DECLINE).
---

# LARP PR Review & Verification Skill

Follow these four steps in order. Do **not** skip Step 1 to jump straight into code nitpicks.

## Step 1 — "Should This Land?" Gate (BEFORE Code Review)

Evaluate the PR against `AGENTS.md` §3–§4:

1. **Goal fit**: Does it map cleanly to one of the 8 active `goal:*` labels (`shader-compile-speed`, `pipeline-caching`, `stability-crashes`, `frame-pacing-perf`, `visual-accuracy`, `amd-linux-parity`, `input-audio-ux`, `security-ci`)?
2. **Non-goal check**: Reject or park if it is:
   - Env-var / `options.ini` sprawl without a concrete promote-to-default or removal plan.
   - An unmeasured micro-optimization adding locks, `unsafe`, or hot-path complexity without before/after numbers.
   - A mega-PR bundle or speculative refactor that hurts `git bisect`.
   - Game content mods, copyrighted assets, or third-party repack links.
3. **Net cost vs. benefit**: Weigh lines changed, new hot-path work, new `unsafe`, and shader cache invalidation (`cache:none` vs `cache:shader-change`) against the concrete problem solved.
4. **Overlap & cross-system check**:
   - Check the PR's `<!-- larp-related-prs -->` comment or run `tools/pr-groups/pr_groups.py --pr <N>`.
   - Check the per-goal board (`tools/pr-goal-board/goal_board.py --goal <goal>`) for competing or stacked PRs.
   - If related PRs exist, review the group together, propose an explicit merge order, and recommend `PARK` / `DECLINE` for duplicates.

If the PR fails Step 1, stop early and issue **`DECLINE`** (non-goal / duplicate / negative net value) or **`PARK`** (potentially useful, missing proof or superseded/blocked).

## Step 2 — Read Context & Verify Against Exact Head SHA

- Read **all** existing review comments and author replies so you never repeat already-resolved points.
- Verify every file and line citation against the PR's exact `head_sha` (never guess line numbers or spec rules).
- Check fork CI safety: inspect every changed line if a first-time fork PR touches `.github/workflows/`, `**/.cargo/`, `**/build.rs`, `**/Cargo.toml`, or shell scripts.

## Step 3 — Technical & Empirical Verification

- **Invariants**: Check PR #376 blob scoping (`crates/larp-gpu/src/pipeline/blobs.rs`), `is_amd()`/`on_wine()` gating, LF endings on `linux/*`, valid `locales/*.json`, and `larp_shader::sources()` registration if `crates/larp-shader/src/` changed.
- **Tests**: Run `cargo test --workspace` and confirm the PR adds a regression/unit test for bugfixes or invariants.
- **Shader / GPU / Perf PRs**: Require measured before/after numbers (`larp translate --jobs 8 <path>`, DXIL byte delta, FPS / frame-time p99, VRAM/RAM delta). For `larp-shader/`, confirm both **wave32 (NVIDIA)** and **wave64 (AMD)** impact. Use the `shader-verify` and `gdkx-abi-verify` skills when applicable.
- **Cross-system interaction check**: Ask whether this PR interacts with adjacent systems (e.g., sampler ordering, PSO blob keys, descriptor heaps, shader cache invalidation) in a way unit tests alone won't catch.

## Step 4 — Explicit Verdict

Return one of the 4 official verdicts with concrete `file:line` citations and honest verification status:

- **`APPROVE`** — Passes "Should This Land?" + correctness/safety + required evidence. (Use `COMMENT` instead if hardware A/B testing is still pending.)
- **`REQUEST-CHANGES`** — Wanted change; list exact blockers or missing before/after measurements.
- **`PARK`** (`parked` label) — Potentially useful, but blocked, superseded by an active stack, or missing required proof.
- **`DECLINE`** (`declined` label) — Fails the "Should This Land?" gate.

Include a short **Pros / Cons** summary block (2–4 bullets) suitable for the per-goal board.
