#!/usr/bin/env python3
"""Generate a per-goal Pros/Cons PR review board for larpcity/larp.

Uses the GitHub REST API directly (stdlib only, no `gh` CLI required) or a
saved JSON snapshot (`--from-json`) to group reviewable open PRs under the 8
`goal:*` tracks defined in AGENTS.md §3.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from typing import Any

GOALS: list[tuple[str, str]] = [
    (
        "goal:shader-compile-speed",
        "Faster cold shader translation & pipeline compilation (bit-exact DXIL, zero visual regression)",
    ),
    (
        "goal:pipeline-caching",
        "Reliable pipeline/blob caching & fewer rebuilds (preserving PR #376)",
    ),
    (
        "goal:stability-crashes",
        "Fixing crashes, hangs, watchdogs, DXGI device removals, and VRAM/RAM leaks",
    ),
    (
        "goal:frame-pacing-perf",
        "Measurable CPU/GPU frame-time p99 & hitch reductions (backed by before/after A/B numbers)",
    ),
    (
        "goal:visual-accuracy",
        "Fixing confirmed shadow/lighting/reflection/upscaler bugs (with before/after screenshots)",
    ),
    (
        "goal:amd-linux-parity",
        "Bringing Windows AMD Radeon and Linux/Proton/SteamOS to parity cleanly behind runtime gates",
    ),
    (
        "goal:input-audio-ux",
        "Fixing controller/KBM input bugs, audio stutter/crackle, and clean F10/launcher UX",
    ),
    (
        "goal:security-ci",
        "Supply-chain hardening, CI speed/reliability, and anti-malware defenses",
    ),
]

GOAL_SLUGS = {name: name.split(":", 1)[1] for name, _ in GOALS}
VALID_GOALS = {name for name, _ in GOALS}

_BULLET_FIELD_RE = re.compile(
    r"^\s*[-*]\s*\*\*(?P<key>.+?)\*\*:?\s*(?P<val>.*)$",
    re.MULTILINE,
)
_LARP_ENV_RE = re.compile(r"\bLARP_[A-Z0-9_]+\b")
_PR_REF_RE = re.compile(r"#(\d+)")
_HTML_COMMENT_RE = re.compile(r"<!--.*?-->", re.DOTALL)


@dataclass
class PrEntry:
    number: int
    title: str
    url: str
    author: str
    base_ref: str
    draft: bool
    labels: list[str]
    goal: str
    goal_source: str  # "label" | "body" | "unassigned"
    cache_impact: str
    pros: str
    net_cost: str
    env_vars: list[str] = field(default_factory=list)
    overlaps: list[int] = field(default_factory=list)
    flags: list[str] = field(default_factory=list)


def _strip_comments(text: str) -> str:
    return _HTML_COMMENT_RE.sub("", text or "")


def _clean_cell(text: str, max_len: int = 140) -> str:
    cleaned = re.sub(r"\s+", " ", (text or "").strip())
    cleaned = cleaned.replace("|", "\\|")
    if len(cleaned) > max_len:
        cleaned = cleaned[: max_len - 1].rstrip() + "…"
    return cleaned


def _extract_template_fields(body: str) -> dict[str, str]:
    fields: dict[str, str] = {}
    for m in _BULLET_FIELD_RE.finditer(_strip_comments(body)):
        key = m.group("key").strip().lower().rstrip(":")
        val = m.group("val").strip()
        if val.startswith("*(") and val.endswith(")*"):
            continue
        fields[key] = val
    return fields


def _extract_summary(body: str, fallback_title: str) -> str:
    clean = _strip_comments(body)
    m = re.search(r"##\s+Summary\s*\n+(.*?)(?:\n##\s+|\Z)", clean, re.DOTALL | re.IGNORECASE)
    if m:
        lines = [ln.strip(" -*\t") for ln in m.group(1).splitlines() if ln.strip()]
        if lines:
            return _clean_cell(lines[0], max_len=140)
    return _clean_cell(fallback_title, max_len=140)


def _detect_goal(labels: list[str], fields: dict[str, str]) -> tuple[str, str]:
    for lbl in labels:
        if lbl in VALID_GOALS:
            return lbl, "label"
    for k, val in fields.items():
        if "project goal" in k or k == "goal":
            lower = val.lower()
            for goal_name, slug in GOAL_SLUGS.items():
                if goal_name in lower or slug in lower:
                    return goal_name, "body"
    return "unassigned", "unassigned"


def _detect_cache(labels: list[str], body: str) -> str:
    if "cache:shader-change" in labels:
        return "cache:shader-change"
    if "cache:none" in labels:
        return "cache:none"
    clean = _strip_comments(body)
    if re.search(r"\[[xX]\]\s*\*\*FULL\*\*", clean):
        return "FULL (body)"
    if re.search(r"\[[xX]\]\s*\*\*PARTIAL\*\*", clean):
        return "PARTIAL (body)"
    if re.search(r"\[[xX]\]\s*\*\*NONE\*\*", clean):
        return "NONE (body)"
    return "unknown"


def analyze_pr(raw: dict[str, Any]) -> PrEntry:
    number = int(raw["number"])
    title = str(raw.get("title") or "").strip()
    url = str(raw.get("html_url") or f"https://github.com/larpcity/larp/pull/{number}")
    author = str((raw.get("user") or {}).get("login") or "unknown")
    base_ref = str((raw.get("base") or {}).get("ref") or "main")
    draft = bool(raw.get("draft", False))
    labels = [
        lbl["name"] if isinstance(lbl, dict) else str(lbl)
        for lbl in (raw.get("labels") or [])
    ]
    body = str(raw.get("body") or "")
    fields = _extract_template_fields(body)

    goal, goal_source = _detect_goal(labels, fields)
    cache_impact = _detect_cache(labels, body)
    pros = _extract_summary(body, title)

    net_cost = ""
    env_field = ""
    overlap_field = ""
    for k, v in fields.items():
        if "net cost" in k:
            net_cost = _clean_cell(v, max_len=100)
        elif "env var" in k or "larp_*" in k:
            env_field = v
        elif "overlapping" in k:
            overlap_field = v

    if not net_cost:
        adds = raw.get("additions")
        dels = raw.get("deletions")
        if adds is not None and dels is not None:
            net_cost = f"+{adds}/-{dels}"

    env_vars = sorted(set(_LARP_ENV_RE.findall(env_field)))
    overlaps = sorted({int(n) for n in _PR_REF_RE.findall(overlap_field) if int(n) != number})

    flags: list[str] = []
    if goal == "unassigned":
        flags.append("missing-goal")
    elif goal_source == "body":
        flags.append("needs-goal-label")
    if not net_cost:
        flags.append("missing-net-cost")
    if env_vars and not re.search(r"default|remov|promot|deprecat", env_field, re.IGNORECASE):
        flags.append("env-var-no-plan")
    if "size:XL" in labels:
        flags.append("size:XL")
    if "parked" in labels:
        flags.append("parked")

    return PrEntry(
        number=number,
        title=title,
        url=url,
        author=author,
        base_ref=base_ref,
        draft=draft,
        labels=labels,
        goal=goal,
        goal_source=goal_source,
        cache_impact=cache_impact,
        pros=pros,
        net_cost=net_cost or "*(missing)*",
        env_vars=env_vars,
        overlaps=overlaps,
        flags=flags,
    )


def fetch_open_prs(repo: str, token: str | None = None, max_pages: int = 10) -> list[dict[str, Any]]:
    headers = {
        "Accept": "application/vnd.github+json",
        "User-Agent": "larp-pr-goal-board",
        "X-GitHub-Api-Version": "2022-11-28",
    }
    if token:
        headers["Authorization"] = f"Bearer {token}"

    prs: list[dict[str, Any]] = []
    for page in range(1, max_pages + 1):
        url = (
            f"https://api.github.com/repos/{repo}/pulls"
            f"?state=open&per_page=100&page={page}&sort=updated&direction=desc"
        )
        req = urllib.request.Request(url, headers=headers)
        with urllib.request.urlopen(req, timeout=30) as resp:
            batch = json.loads(resp.read().decode("utf-8"))
        if not batch:
            break
        prs.extend(batch)
        if len(batch) < 100:
            break
    return prs


def render_markdown(
    entries: list[PrEntry],
    repo: str,
    goal_filter: str | None = None,
) -> str:
    buckets: dict[str, list[PrEntry]] = {name: [] for name, _ in GOALS}
    buckets["unassigned"] = []
    for e in entries:
        buckets.setdefault(e.goal, []).append(e)

    for b in buckets.values():
        b.sort(key=lambda x: (x.cache_impact != "cache:none", x.number))

    lines: list[str] = [
        f"# PR Improvement Goal Board — `{repo}`",
        "",
        "Grouped by the 8 `goal:*` tracks in `AGENTS.md` §3 so maintainers and AI reviewers",
        "can evaluate **“Should This Land?”**, compare Pros/Cons, and pick a clean one-by-one",
        "merge order (preserving `git bisect`).",
        "",
        f"- **Total reviewable PRs listed:** {len(entries)}",
        f"- **Assigned to a `goal:*` track:** {len(entries) - len(buckets['unassigned'])}",
        f"- **Unassigned (needs `goal:*` label):** {len(buckets['unassigned'])}",
        "",
        "## Overview by Goal",
        "",
        "| Goal | Open PRs | `cache:none` | `cache:shader-change` | Gate Flags |",
        "| :--- | ---: | ---: | ---: | ---: |",
    ]

    all_sections = list(GOALS) + [("unassigned", "PRs missing a `goal:*` label or template goal")]
    for goal_name, _ in all_sections:
        if goal_filter and goal_name != goal_filter and GOAL_SLUGS.get(goal_name) != goal_filter:
            continue
        items = buckets.get(goal_name, [])
        c_none = sum(1 for x in items if x.cache_impact == "cache:none")
        c_shader = sum(1 for x in items if x.cache_impact == "cache:shader-change")
        flagged = sum(1 for x in items if x.flags)
        lines.append(f"| `{goal_name}` | {len(items)} | {c_none} | {c_shader} | {flagged} |")

    for goal_name, desc in all_sections:
        if goal_filter and goal_name != goal_filter and GOAL_SLUGS.get(goal_name) != goal_filter:
            continue
        items = buckets.get(goal_name, [])
        lines.extend(["", f"## `{goal_name}`", "", f"> {desc}", ""])
        if not items:
            lines.append("_No reviewable open PRs in this track._")
            continue
        lines.append("| PR | Cache | Pros / Problem Solved | Cons / Net Cost | Overlaps & Gate Flags |")
        lines.append("| :--- | :--- | :--- | :--- | :--- |")
        for e in items:
            pr_link = f"[#{e.number}]({e.url}) (`@{e.author}`)"
            cons_parts = [e.net_cost]
            if e.env_vars:
                cons_parts.append("env: " + ", ".join(f"`{v}`" for v in e.env_vars))
            cons = "; ".join(cons_parts)

            meta_parts: list[str] = []
            if e.overlaps:
                meta_parts.append("overlaps: " + ", ".join(f"#{n}" for n in e.overlaps))
            if e.flags:
                meta_parts.append("flags: " + ", ".join(f"`{f}`" for f in e.flags))
            meta = "; ".join(meta_parts) if meta_parts else "clean"

            lines.append(f"| {pr_link} | `{e.cache_impact}` | {e.pros} | {cons} | {meta} |")

    lines.append("")
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Generate per-goal Pros/Cons PR board.")
    parser.add_argument("--repo", default="larpcity/larp", help="GitHub owner/repo")
    parser.add_argument("--from-json", help="Read PR list JSON from disk instead of GitHub API")
    parser.add_argument("--save-json", help="Save raw fetched PR list JSON to disk")
    parser.add_argument("--goal", help="Filter to one goal (e.g. goal:pipeline-caching or pipeline-caching)")
    parser.add_argument("--include-drafts", action="store_true", help="Include draft PRs")
    parser.add_argument("--json", action="store_true", dest="as_json", help="Output analyzed entries as JSON")
    parser.add_argument("--out", help="Write output to a file instead of stdout")
    args = parser.parse_args(argv)

    if args.from_json:
        with open(args.from_json, "r", encoding="utf-8") as fh:
            raw_prs = json.load(fh)
    else:
        token = os.environ.get("GITHUB_TOKEN") or os.environ.get("GH_TOKEN")
        try:
            raw_prs = fetch_open_prs(args.repo, token=token)
        except urllib.error.URLError as exc:
            print(f"error: failed to fetch open PRs from GitHub API: {exc}", file=sys.stderr)
            return 1

    if args.save_json:
        with open(args.save_json, "w", encoding="utf-8") as fh:
            json.dump(raw_prs, fh, indent=2)

    entries = [analyze_pr(p) for p in raw_prs]
    if not args.include_drafts:
        entries = [e for e in entries if not e.draft]

    if args.as_json:
        output = json.dumps([e.__dict__ for e in entries], indent=2) + "\n"
    else:
        output = render_markdown(entries, repo=args.repo, goal_filter=args.goal)

    if args.out:
        with open(args.out, "w", encoding="utf-8", newline="\n") as fh:
            fh.write(output)
    else:
        sys.stdout.write(output)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
