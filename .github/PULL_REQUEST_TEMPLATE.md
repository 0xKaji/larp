## Summary
<!-- Briefly explain what this PR fixes or improves and link any related issue(s), e.g. Fixes #123 -->

## Root Cause / Motivation
<!-- For bug fixes: what exact code path, D3D12/Vulkan spec rule, or driver behavior caused the bug? -->

## Shader / Pipeline Cache Impact
<!-- Check ONE — derive from the translation key, not just the folder (see docs/qa-and-regression-guide.md §3.2) -->
- [ ] **NONE** — does not modify `crates/larp-shader/` (including test files), `shaders/`, `crates/larp-gpu/src/shader_cache.rs`, `larp-gpu`'s package version, or blob keys (eligible for the active `Cache: NONE` milestone)
- [ ] **PARTIAL** — changes specific shaders or replacement shaders only
- [ ] **FULL** — changes shader translation, `shader_cache.rs`, or cache layout globally (batched into the active `Cache: FULL` milestone)

## Before / After Evidence (Required for `perf`, `shader`, `gpu`, or default-changing PRs)
<!-- See docs/qa-and-regression-guide.md for PresentMon / matched-draws / picture-check methodology -->
- **Defaults:** [ ] unchanged  [ ] changed *(list each one, with the `ours put in:` log line before and after)*
- **Picture:** [ ] cannot change it *(why: …)*  [ ] stills attached *(named indoor/outdoor spots, last tag vs this PR, default upscaler)*
- **How it was measured:** *(PresentMon median / p95 / frames >100 ms, warm start, matched draws, N starts a side; every `LARP_` diagnostic switch unset — note `=0` can turn presence-checked switches on in v1.2.0)*
- **Shader / GPU spec check:** *(for `larp-shader/` or `larp-gpu/`: confirm wave32 NVIDIA + wave64 AMD impact, `larp translate --jobs 8 <paths>` wall time & DXIL delta, D3D12 Debug Layer / Vulkan validation / DRED / Aftermath / AMD RGD status)*
- **Adapter:** *(tests ran on … as printed by the test; early returns/skips: …)*
- **Premise:** *(what would show this change is wrong, and whether it was tried)*

## Target Track & Risk Scope
- [ ] Safe for **Windows NVIDIA [Stable]** (`main`)
- [ ] AMD-specific (vendor-gated or targets `amd-test`)
- [ ] Linux / Proton-specific (gated behind `on_wine()` or `linux/` scripts)

## Testing & Verification
<!-- Be honest about what you actually ran — do not check boxes you deferred to CI -->
- [ ] New regression / unit test added covering the fixed edge case or invariant
- [ ] `cargo test --workspace` passes (`0` failed)
- [ ] `cargo check --workspace --features diagnostics` passes
- [ ] `cargo build --release -p larp` succeeds
- [ ] Tested in-game on hardware: *(list GPU, driver, OS, profile — or explicitly state "unit-tested only")*

## PR Quality & Hygiene Checklist
- [ ] Focused on **one** clear fix or feature (no unrelated refactors, mega-PR bundles, or unreviewed AI dumps)
- [ ] Every changed line reviewed by the author; no duplicate dependencies or broken `locales/*.json`
- [ ] No binary files (`.exe`, `.dll`, `.pdb`), copyrighted game assets, dumps, or third-party repack links
- [ ] Any `linux/*.sh` / `linux/*.env` edits use pure **LF** line endings
- [ ] Preserves native Windows PSO blob scoping in `crates/larp-gpu/src/pipeline/blobs.rs` (PR #376)
