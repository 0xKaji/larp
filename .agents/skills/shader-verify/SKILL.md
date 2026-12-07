---
name: shader-verify
description: >-
  Verification procedure for PRs touching crates/larp-shader/, shaders/, or
  crates/larp-gpu/src/shader_cache.rs. Checks larp_shader::sources() registration,
  wave32 (NVIDIA) and wave64 (AMD) translation, DXIL validation, and before/after
  wall-time and byte-size benchmarks.
---

# Shader PR Verification Skill

Use this skill whenever a PR is labeled `cache:shader-change` or touches `crates/larp-shader/`, `shaders/`, or `crates/larp-gpu/src/shader_cache.rs`.

## Checklist

1. **Cache key & `sources()` registration**:
   - Check if any new Rust module was added under `crates/larp-shader/src/` outside `emit/by_hash/*.rs` and `emit/sites/table.rs`.
   - Confirm it is listed in `larp_shader::sources()` in `crates/larp-shader/src/lib.rs` so stale cached DXIL translations are never silently reused.
   - Verify whether the PR changes shader cache layout globally (`Cache: FULL`) or only specific shaders/replacements (`Cache: PARTIAL`).
2. **Unit tests**:
   - Run `cargo test -p larp-shader` and `cargo test --workspace`.
   - Confirm a focused regression test covers the fixed opcode, modifier, CFG/PHI case, or rule.
3. **Wave32 (NVIDIA) & Wave64 (AMD) impact**:
   - Verify both wave32 and wave64 codepaths are analyzed and tested (e.g., `LanePairs` / wave-size assumptions, ballot/shuffle widths, opt-in feature flags like `LARP_HOST_NATIVE16`).
   - Confirm default-off / opt-in PRs produce **0 B** DXIL diff when disabled.
4. **Before / After measurements**:
   - Benchmark `larp translate --jobs 8 <path>` wall time (note: `translate` requires an explicit `<path>`; there is no `LARP_GAME_DIR` fallback).
   - Report DXIL byte delta and confirm **0 new DXIL validator errors**.
5. **Cross-PR conflicts**:
   - Run `tools/pr-groups/pr_groups.py --pr <N>` to flag overlapping shader PRs (especially `emit/` rules or replacement shader tables) and pick a clean merge order.
