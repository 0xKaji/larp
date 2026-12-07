# PR Improvement Goal Board

Groups reviewable open PRs under the 8 `goal:*` tracks from `AGENTS.md` §3 with
extracted **Pros / Problem Solved**, **Cons / Net Cost**, new `LARP_*` env vars,
overlaps, and `"Should This Land?"` gate flags.

Uses Python 3.9+ standard library and the GitHub REST API directly (no `gh` CLI
required; optionally reads `GITHUB_TOKEN` or `GH_TOKEN` for higher rate limits).

```sh
python tools/pr-goal-board/goal_board.py                         # Markdown board to stdout
python tools/pr-goal-board/goal_board.py --goal visual-accuracy  # Single goal track
python tools/pr-goal-board/goal_board.py --save-json prs.json    # Cache snapshot for offline runs
python tools/pr-goal-board/goal_board.py --from-json prs.json    # Render from cached snapshot
python -m unittest discover -s tools/pr-goal-board               # Run unit tests
```

Draft PRs are excluded by default so the board focuses on reviewable PRs; pass
`--include-drafts` to include them. Within each goal, `cache:none` PRs sort
ahead of `cache:shader-change` PRs for easier milestone batching.
