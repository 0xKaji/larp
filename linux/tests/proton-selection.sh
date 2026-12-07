#!/usr/bin/env bash
# Tests of the Proton selection in linux/common.sh (larp_proton_has_fsr4,
# larp_find_fsr4_proton, larp_find_proton) on fake Proton trees in a
# temporary folder: no Steam, Proton or GPU needed.
#
# Run: linux/tests/proton-selection.sh   (exit status 0 when every case passes)
set -euo pipefail

TESTS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
COMMON="$TESTS_DIR/../common.sh"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

failures=0
passes=0

# A fake Proton at $1: a `proton` script, with the FSR 4 switch unless $2 is
# "no-switch", and an amdxc64.dll, with the ML export unless $2 is
# "no-export".
fake_proton() {
  local dir="$1" kind="${2:-fsr4}"
  mkdir -p "$dir/files/lib/wine/x86_64-windows"
  if [[ "$kind" == "no-switch" ]]; then
    printf '#!/usr/bin/env python3\n# a Proton without the FSR 4 upgrade\n' >"$dir/proton"
  else
    printf '#!/usr/bin/env python3\nself.check_environment("PROTON_FSR4_UPGRADE", "fsr4")\n' >"$dir/proton"
  fi
  if [[ "$kind" == "no-export" ]]; then
    printf 'MZ\0\0amdxc64 without the provider export' >"$dir/files/lib/wine/x86_64-windows/amdxc64.dll"
  else
    printf 'MZ\0\0UpdateFfxApiProviderEx\0' >"$dir/files/lib/wine/x86_64-windows/amdxc64.dll"
  fi
}

# A fresh fake home with Steam's Proton Experimental, and an empty
# system-wide compatibility tools folder; prints the home.
fake_home() {
  local home
  home="$(mktemp -d "$TMP/home.XXXX")"
  fake_proton "$home/.local/share/Steam/steamapps/common/Proton - Experimental" no-switch
  mkdir -p "$home/.local/share/Steam/compatibilitytools.d" "$home/system-compat"
  printf '%s\n' "$home"
}

# A fresh fake home with no Steam Proton installed at all.
fake_empty_home() {
  local home
  home="$(mktemp -d "$TMP/home.XXXX")"
  mkdir -p "$home/.local/share/Steam/compatibilitytools.d" "$home/system-compat"
  printf '%s\n' "$home"
}

# larp_find_proton for GPU $2 in home $1, with PROTONPATH from $3 if given;
# prints what it picks.
pick() {
  local home="$1" gpu="$2" protonpath="${3:-}"
  (
    export HOME="$home"
    export LARP_LINUX_GPU="$gpu"
    export LARP_SYSTEM_COMPAT_TOOLS="$home/system-compat"
    if [[ -n "$protonpath" ]]; then
      export PROTONPATH="$protonpath"
    else
      unset PROTONPATH
    fi
    # shellcheck source=/dev/null
    source "$COMMON"
    larp_find_proton
  )
}

check() {
  local name="$1" got="$2" want="$3"
  if [[ "$got" == "$want" ]]; then
    passes=$((passes + 1))
    printf 'ok   %s\n' "$name"
  else
    failures=$((failures + 1))
    printf 'FAIL %s\n     got:  %s\n     want: %s\n' "$name" "$got" "$want"
  fi
}

# --- larp_proton_has_fsr4 --------------------------------------------------

has_fsr4() {
  (
    # shellcheck source=/dev/null
    source "$COMMON"
    if larp_proton_has_fsr4 "$1"; then printf yes; else printf no; fi
  )
}

fake_proton "$TMP/unit/ge" fsr4
fake_proton "$TMP/unit/no-switch" no-switch
fake_proton "$TMP/unit/no-export" no-export
mkdir -p "$TMP/unit/empty"
check "has_fsr4: switch and export" "$(has_fsr4 "$TMP/unit/ge")" yes
check "has_fsr4: no PROTON_FSR4_UPGRADE in proton" "$(has_fsr4 "$TMP/unit/no-switch")" no
check "has_fsr4: no UpdateFfxApiProviderEx in amdxc64.dll" "$(has_fsr4 "$TMP/unit/no-export")" no
check "has_fsr4: not a Proton" "$(has_fsr4 "$TMP/unit/empty")" no

# --- larp_find_proton ------------------------------------------------------

home="$(fake_home)"
experimental="$home/.local/share/Steam/steamapps/common/Proton - Experimental"
ge="$home/.local/share/Steam/compatibilitytools.d/GE-Proton11-16"
fake_proton "$ge" fsr4
check "AMD: a valid FSR 4 Proton is preferred to Experimental" "$(pick "$home" amd)" "$ge"
check "NVIDIA: Experimental, as before" "$(pick "$home" nvidia)" "$experimental"
check "AMD: an explicit PROTONPATH is not overridden" "$(pick "$home" amd "$experimental")" "$experimental"

home="$(fake_home)"
experimental="$home/.local/share/Steam/steamapps/common/Proton - Experimental"
check "AMD: Experimental when no compatibility tool exists" "$(pick "$home" amd)" "$experimental"

home="$(fake_home)"
experimental="$home/.local/share/Steam/steamapps/common/Proton - Experimental"
fake_proton "$home/.local/share/Steam/compatibilitytools.d/GE-Proton10-1" no-switch
fake_proton "$home/.local/share/Steam/compatibilitytools.d/proton-old" no-export
check "AMD: Experimental when no compatible tree exists" "$(pick "$home" amd)" "$experimental"

home="$(fake_home)"
fake_proton "$home/.local/share/Steam/compatibilitytools.d/GE-Proton11-3" fsr4
fake_proton "$home/.local/share/Steam/compatibilitytools.d/GE-Proton11-16" fsr4
check "AMD: the newest by version, not by text (11-16 before 11-3)" \
  "$(pick "$home" amd)" "$home/.local/share/Steam/compatibilitytools.d/GE-Proton11-16"

home="$(fake_home)"
fake_proton "$home/system-compat/GE-Proton11-3" fsr4
fake_proton "$home/.local/share/Steam/compatibilitytools.d/GE-Proton11-16" fsr4
check "AMD: the newest across roots, not by path (user 11-16 before system 11-3)" \
  "$(pick "$home" amd)" "$home/.local/share/Steam/compatibilitytools.d/GE-Proton11-16"

home="$(fake_home)"
fake_proton "$home/.local/share/Steam/compatibilitytools.d/GE-Proton11-20" no-export
fake_proton "$home/.local/share/Steam/compatibilitytools.d/GE-Proton11-16" fsr4
check "AMD: a newer tree without the export is passed over" \
  "$(pick "$home" amd)" "$home/.local/share/Steam/compatibilitytools.d/GE-Proton11-16"

home="$(fake_home)"
experimental="$home/.local/share/Steam/steamapps/common/Proton - Experimental"
fake_proton "$home/.local/share/Steam/compatibilitytools.d/GE-Proton11-3" fsr4
check "AMD: GE-Proton 11 before 11-16 (crashes RADV) is not picked by itself" \
  "$(pick "$home" amd)" "$experimental"
check "AMD: ... but an explicit PROTONPATH to it is kept" \
  "$(pick "$home" amd "$home/.local/share/Steam/compatibilitytools.d/GE-Proton11-3")" \
  "$home/.local/share/Steam/compatibilitytools.d/GE-Proton11-3"

home="$(fake_home)"
fake_proton "$home/.local/share/Steam/compatibilitytools.d/GE-Proton12-1" fsr4
check "AMD: a later GE-Proton major is picked" \
  "$(pick "$home" amd)" "$home/.local/share/Steam/compatibilitytools.d/GE-Proton12-1"

home="$(fake_home)"
fake_proton "$home/system-compat/proton-cachyos" fsr4
check "AMD: a system-wide FSR 4 Proton is found" "$(pick "$home" amd)" "$home/system-compat/proton-cachyos"

home="$(fake_home)"
experimental="$home/.local/share/Steam/steamapps/common/Proton - Experimental"
fake_proton "$home/.local/share/Steam/compatibilitytools.d/GE-Proton11-3-x86_64" fsr4
check "AMD: GE-Proton11-3-x86_64 tarball (< 11-16) is also skipped" \
  "$(pick "$home" amd)" "$experimental"

home="$(fake_home)"
ge17="$home/.local/share/Steam/compatibilitytools.d/GE-Proton11-17-x86_64"
fake_proton "$ge17" fsr4
fake_proton "$home/system-compat/proton-cachyos-slr" fsr4
check "AMD: GE-Proton11-17-x86_64 is preferred over lowercase proton-cachyos-slr" \
  "$(pick "$home" amd)" "$ge17"

home="$(fake_home)"
experimental="$home/.local/share/Steam/steamapps/common/Proton - Experimental"
cachy="$home/system-compat/proton-cachyos-slr"
fake_proton "$cachy" fsr4
printf '1792530497 cachyos-11.0-20261015-slr\n' >"$cachy/version"
check "AMD: older proton-cachyos-slr (20261015) is skipped during auto-selection" \
  "$(pick "$home" amd)" "$experimental"
check "AMD: ... but explicit PROTONPATH to older proton-cachyos-slr is kept" \
  "$(pick "$home" amd "$cachy")" "$cachy"

home="$(fake_home)"
cachy_new="$home/system-compat/proton-cachyos-slr"
fake_proton "$cachy_new" fsr4
printf '1796600000 cachyos-11.0-20261206-slr\n' >"$cachy_new/version"
check "AMD: newer proton-cachyos-slr (>= 20261120) is accepted when no GE-Proton exists" \
  "$(pick "$home" amd)" "$cachy_new"

home="$(fake_empty_home)"
cachy="$home/system-compat/proton-cachyos-slr"
fake_proton "$cachy" fsr4
printf '1792530497 cachyos-11.0-20261015-slr\n' >"$cachy/version"
err_file="$TMP/err-cachy"
got="$(pick "$home" amd 2>"$err_file" || true)"
check "AMD: older proton-cachyos-slr is not picked in fallback when no other Proton exists" \
  "$got" ""
check "AMD: ... and reports a skip note on stderr" \
  "$(grep -q 'skipped known-incompatible Proton on AMD RADV: proton-cachyos-slr' "$err_file" && printf yes || printf no)" \
  "yes"
check "NVIDIA: older proton-cachyos-slr is still allowed in fallback" \
  "$(pick "$home" nvidia)" "$cachy"

home="$(fake_empty_home)"
ge3="$home/.local/share/Steam/compatibilitytools.d/GE-Proton11-3-x86_64"
fake_proton "$ge3" fsr4
err_file="$TMP/err-ge3"
got="$(pick "$home" amd 2>"$err_file" || true)"
check "AMD: GE-Proton11-3-x86_64 is not picked in fallback when no other Proton exists" \
  "$got" ""
check "AMD: ... and reports a skip note on stderr" \
  "$(grep -q 'skipped known-incompatible Proton on AMD RADV: GE-Proton11-3-x86_64' "$err_file" && printf yes || printf no)" \
  "yes"

home="$(fake_empty_home)"
cachy="$home/system-compat/proton-cachyos-slr"
proton10="$home/.local/share/Steam/steamapps/common/Proton 10.0"
fake_proton "$cachy" fsr4
printf '1792530497 cachyos-11.0-20261015-slr\n' >"$cachy/version"
fake_proton "$proton10" no-switch
check "AMD: falls back to non-Experimental Steam Proton when Experimental is absent" \
  "$(pick "$home" amd)" "$proton10"

home="$(fake_empty_home)"
cachy="$home/system-compat/proton-cachyos-slr"
ge10="$home/.local/share/Steam/compatibilitytools.d/GE-Proton10-20"
fake_proton "$cachy" fsr4
printf '1792530497 cachyos-11.0-20261015-slr\n' >"$cachy/version"
fake_proton "$ge10" no-switch
check "AMD: falls back to non-skipped GE-Proton10 when Steam Protons are absent" \
  "$(pick "$home" amd)" "$ge10"

printf '\n%d passed, %d failed\n' "$passes" "$failures"
[[ "$failures" -eq 0 ]]
