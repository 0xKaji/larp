# Project Improvement Goals & PR Review Board

Every open PR in `larpcity/larp` maps to one of the 8 active `goal:*` tracks
defined in [`AGENTS.md`](../../AGENTS.md#3-opening-pull-requests-should-this-land-gate).
This keeps AI and human reviewers focused on **"should this land?"** and
**"how does this fit related open PRs?"** before doing line-by-line code review.

## Active Goal Tracks

| Label | Objective | Primary Evidence Required |
| :--- | :--- | :--- |
| `goal:shader-compile-speed` | Faster cold shader translation & pipeline compilation (bit-exact DXIL, zero visual regression) | `larp translate --jobs 8 <path>` wall time, DXIL byte delta, wave32 + wave64 check |
| `goal:pipeline-caching` | Reliable pipeline/blob caching & fewer rebuilds (preserving PR #376) | PR #376 unit test pass, upgrade/stale-blob verification |
| `goal:stability-crashes` | Fixing crashes, hangs, watchdogs, DXGI device removals, and VRAM/RAM leaks | Root-cause trace / DRED or log evidence + regression test |
| `goal:frame-pacing-perf` | Measurable CPU/GPU frame-time p99 & hitch reductions | Before/after A/B FPS / frame-time p99 / VRAM numbers |
| `goal:visual-accuracy` | Fixing confirmed shadow/lighting/reflection/upscaler bugs | Before/after screenshots + wave32/wave64 or spec check |
| `goal:amd-linux-parity` | Bringing Windows AMD Radeon and Linux/Proton/SteamOS to parity behind runtime gates | `is_amd()` / `on_wine()` gating, zero Windows NVIDIA `main` regression |
| `goal:input-audio-ux` | Fixing controller/KBM input bugs, audio stutter/crackle, and clean F10/launcher UX | Unit/audio test + hardware repro verification |
| `goal:security-ci` | Supply-chain hardening, CI speed/reliability, and anti-malware defenses | CI run verification + fork-safety audit |

## Explicit Non-Goals (Decline or Park Early)

- **Env-var sprawl**: New `LARP_*` flags or `options.ini` switches without a concrete plan to either promote to default or remove.
- **Unmeasured micro-optimizations**: Perf changes adding locks, `unsafe`, or hot-path complexity without real A/B numbers.
- **Mega-PR bundles & speculative refactors**: Review related PRs **together** (via `tools/pr-groups/` and `tools/pr-goal-board/`), but merge them **one by one** so `git bisect` stays intact.
- **Game mods / DMCA risk**: Copyrighted assets, game dumps, proprietary SDKs, or third-party repacks.

## Generating the Live Pros/Cons Board

```sh
python tools/pr-goal-board/goal_board.py --out goal-board.md
```

Combine this with [`tools/pr-groups/pr_groups.py`](../../tools/pr-groups/README.md)
to review overlapping PRs in a goal track together, pick merge order, and `PARK`
or `DECLINE` duplicates cleanly.
