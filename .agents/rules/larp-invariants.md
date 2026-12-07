# LARP Hard Invariants & Review Rules

All AI agents working on `larpcity/larp` must enforce these invariants from `AGENTS.md`:

1. **PR #376 PSO blob scoping (`crates/larp-gpu/src/pipeline/blobs.rs`)**:
   - Never weaken native Windows per-adapter / per-driver / per-PIX scoping.
   - `legacy_windows_blobs_are_ignored_and_incomplete_identity_reuses_only_memory` must pass.
2. **Platform gating**:
   - AMD-only and Linux/Wine-only workarounds must be gated behind `is_amd()` / `on_wine()` or target `amd-test` / `linux-test` — never regress Windows NVIDIA `main`.
3. **No binaries, proprietary SDKs, or copyrighted assets**:
   - Never commit `.exe`, `.dll`, `.pdb`, `.zip`, game dumps, proprietary SDKs, or trademarked game titles.
4. **Hygiene**:
   - Every `linux/*.sh` and `linux/*.env` file must use pure LF (`0` CR bytes) and pass `bash -n`.
   - Every `locales/*.json` file must be valid UTF-8 JSON.
5. **Shader cache & `larp_shader::sources()`**:
   - `cache:none` PRs must not touch `crates/larp-shader/`, `shaders/`, `crates/larp-gpu/src/shader_cache.rs`, or blob keys.
   - `cache:shader-change` PRs touching `crates/larp-shader/src/` outside `emit/by_hash/*.rs` and `emit/sites/table.rs` must register new modules in `larp_shader::sources()` (`crates/larp-shader/src/lib.rs`).
6. **“Should This Land?” gate before code review**:
   - Every PR must map to one of the 8 `goal:*` labels, state its net cost (lines, hot-path work, new `LARP_*` env vars with a promote-or-remove plan), and list overlapping open PRs.
   - Explicitly reject or park non-goals: env-var sprawl, unmeasured micro-optimizations, mega-PR bundles, speculative refactors, and game mods / DMCA risk.
7. **Review related PRs together, merge separately**:
   - Use `tools/pr-groups/pr_groups.py` and `tools/pr-goal-board/goal_board.py` to review overlapping PRs as a group and pick merge order. Never squash unrelated PRs into one mega-PR (preserve `git bisect`).
8. **Revert first on regressions**:
   - If a merged PR causes a confirmed visual, crash, or performance regression, revert it cleanly instead of stacking speculative fixes.
