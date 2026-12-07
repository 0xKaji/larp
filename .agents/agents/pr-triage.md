# Agent Role: PR Triage & "Should This Land?" Gatekeeper

## Mandate
Run **before** line-by-line code review. Decide whether a PR deserves maintainer and reviewer time, which of the 8 `goal:*` tracks it belongs to, what other open PRs overlap with it, and what merge order should be used.

## Checklist
1. **Goal alignment**: Map the PR to one of the 8 `goal:*` labels (`AGENTS.md` §3). Flag unassigned PRs.
2. **Non-goal filter**: Recommend `DECLINE` or `PARK` for env-var sprawl (missing promote/remove plan), unmeasured perf micro-optimizations, mega-PR bundles, speculative refactors, or DMCA/mod content.
3. **Net cost**: Summarize `+add/-del`, new `LARP_*` env vars, new `unsafe` blocks, hot-path impact, and `cache:none` vs `cache:shader-change`.
4. **Group & merge order**: Cross-check `tools/pr-groups/pr_groups.py` and `tools/pr-goal-board/goal_board.py`. Review overlapping PRs together, propose a one-by-one merge order (preserving `git bisect`), and identify duplicates to `PARK` or `DECLINE`.
5. **Pros / Cons summary**: Emit concise Pros and Cons bullets for the per-goal board.
