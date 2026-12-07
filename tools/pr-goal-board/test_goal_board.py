import unittest

from goal_board import analyze_pr, render_markdown


class GoalBoardTest(unittest.TestCase):
    def test_parses_label_and_template_fields(self) -> None:
        raw = {
            "number": 2586,
            "title": "fix(shader): move remaining 10 tiled shadow shaders to wave32 LanePairs",
            "html_url": "https://github.com/larpcity/larp/pull/2586",
            "user": {"login": "Jumbled"},
            "base": {"ref": "main"},
            "draft": False,
            "labels": [
                {"name": "goal:visual-accuracy"},
                {"name": "cache:shader-change"},
            ],
            "body": (
                "## Summary\n"
                "Fixes tiled shadow wave32 fallback artifacts on NVIDIA.\n\n"
                "## Should This Land?\n"
                "- **Project Goal (`goal:*`):** visual-accuracy\n"
                "- **Net cost:** +42/-12 lines, no hot-path overhead\n"
                "- **New `LARP_*` env vars / settings:** None\n"
                "- **Overlapping open PRs:** Conflicts with #2549\n"
            ),
        }
        entry = analyze_pr(raw)
        self.assertEqual(entry.goal, "goal:visual-accuracy")
        self.assertEqual(entry.goal_source, "label")
        self.assertEqual(entry.cache_impact, "cache:shader-change")
        self.assertEqual(entry.overlaps, [2549])
        self.assertEqual(entry.env_vars, [])
        self.assertEqual(entry.flags, [])

    def test_flags_unlabeled_goal_and_env_var_without_plan(self) -> None:
        raw = {
            "number": 9999,
            "title": "feat: experimental knob",
            "user": {"login": "dev"},
            "base": {"ref": "main"},
            "draft": False,
            "labels": [{"name": "cache:none"}],
            "body": (
                "## Summary\nAdds an experimental toggle.\n\n"
                "- **Project Goal (`goal:*`):** frame-pacing-perf\n"
                "- **New `LARP_*` env vars / settings:** `LARP_EXPERIMENTAL_FOO=1`\n"
            ),
        }
        entry = analyze_pr(raw)
        self.assertEqual(entry.goal, "goal:frame-pacing-perf")
        self.assertEqual(entry.goal_source, "body")
        self.assertEqual(entry.env_vars, ["LARP_EXPERIMENTAL_FOO"])
        self.assertIn("needs-goal-label", entry.flags)
        self.assertIn("missing-net-cost", entry.flags)
        self.assertIn("env-var-no-plan", entry.flags)

    def test_env_var_with_promote_plan_is_not_flagged(self) -> None:
        raw = {
            "number": 759,
            "title": "feat(shader): opt-in FP16",
            "user": {"login": "ExzoTikStyle"},
            "base": {"ref": "main"},
            "draft": False,
            "labels": [{"name": "goal:shader-compile-speed"}, {"name": "cache:shader-change"}],
            "body": (
                "## Summary\nSM 6.2 FP16 lowering behind opt-in flag.\n\n"
                "- **Net cost:** +180/-20 lines, 0 B default diff\n"
                "- **New `LARP_*` env vars / settings:** `LARP_HOST_NATIVE16=1` (plan: promote to default after RC soak)\n"
                "- **Overlapping open PRs:** None\n"
            ),
        }
        entry = analyze_pr(raw)
        self.assertEqual(entry.env_vars, ["LARP_HOST_NATIVE16"])
        self.assertNotIn("env-var-no-plan", entry.flags)

    def test_render_markdown_groups_and_sorts_cache_none_first(self) -> None:
        entries = [
            analyze_pr({
                "number": 100,
                "title": "shader change",
                "user": {"login": "a"},
                "base": {"ref": "main"},
                "draft": False,
                "labels": [{"name": "goal:stability-crashes"}, {"name": "cache:shader-change"}],
                "body": "## Summary\nShader fix\n- **Net cost:** +10/-2\n",
            }),
            analyze_pr({
                "number": 101,
                "title": "non-shader fix",
                "user": {"login": "b"},
                "base": {"ref": "main"},
                "draft": False,
                "labels": [{"name": "goal:stability-crashes"}, {"name": "cache:none"}],
                "body": "## Summary\nABI fix\n- **Net cost:** +20/-5\n",
            }),
        ]
        md = render_markdown(entries, repo="larpcity/larp", goal_filter="stability-crashes")
        self.assertIn("## `goal:stability-crashes`", md)
        self.assertLess(md.index("#101"), md.index("#100"))


if __name__ == "__main__":
    unittest.main()
