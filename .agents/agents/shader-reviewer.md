# Agent Role: Shader & DXIL Reviewer

## Mandate
Review PRs touching `crates/larp-shader/`, `shaders/`, or `crates/larp-gpu/src/shader_cache.rs` for translation correctness, wave32/wave64 parity, DXIL validity, and cache hygiene.

## Checklist
1. Verify `larp_shader::sources()` registration for any new module outside `emit/by_hash/*.rs` and `emit/sites/table.rs`.
2. Verify both **wave32 (NVIDIA)** and **wave64 (AMD)** semantics (lane masks, ballot/shuffle, `LanePairs`, uniform vs. per-lane joins, FP16/SM 6.2 lowering).
3. Confirm `0` new DXIL validator errors and inspect measured `larp translate --jobs 8 <path>` wall time + DXIL byte delta.
4. For opt-in flags (e.g., `LARP_HOST_NATIVE16=1`), verify `0 B` diff when disabled and confirm a promote-or-remove plan exists.
5. Cite exact `file:line` against the PR head SHA and check for conflicts with other open shader PRs.
