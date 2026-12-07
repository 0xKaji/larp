---
name: gdkx-abi-verify
description: >-
  Verify Xbox Scarlett / GDKX ABI, D3D12X struct layouts, calling conventions,
  and XStore / XGameRuntime signatures against a strictly local, gitignored GDKX
  reference directory pointed to by LARP_GDKX_DIR.
---

# Local GDKX ABI Verification Skill

Use this skill when reviewing PRs that touch Xbox/GDKX ABI structs, D3D12X extensions, `ResourceDesc1`, `allocation_info2`, `XStore`, or runtime thunks.

## Safety Rule (Hard Invariant)

- **Never** copy, quote large blocks of, or commit proprietary SDK headers, binaries, or dumps into `larpcity/larp`.
- Reference the local SDK strictly read-only via `$env:LARP_GDKX_DIR` (Windows) or `$LARP_GDKX_DIR` (Unix), located outside git tracking.

## Verification Steps

1. Confirm `$LARP_GDKX_DIR` is set and contains unpacked headers (`Include/`, `d3d12_x.h`, `d3d12_xs.h`, `XStore.h`, etc.). If unavailable, state clearly that ABI verification was done from Rust source/tests only.
2. Locate the exact struct or function definition in `$LARP_GDKX_DIR` and verify:
   - Total struct byte size (`sizeof`) and field alignment/padding on `x86_64-pc-windows-msvc`.
   - Exact field order, enum discriminant values, and stride calculations (e.g., array element strides in `GetResourceAllocationInfo2`).
   - Calling convention (`extern "system"` / `stdcall` / `win64`) and pointer/COM vtable slot indices.
3. Cross-check against the PR's Rust `#[repr(C)]` definitions and `size_of` / `offset_of` unit tests.
4. In the review comment, cite only the verified ABI facts (struct size, field offset, stride rule) and Rust `file:line` — never paste proprietary header excerpts.
