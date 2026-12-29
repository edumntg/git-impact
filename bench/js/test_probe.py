import unittest

from probe import CASES, score
from context_probe import measure


class Scoring(unittest.TestCase):
    def test_text_probe_counts_only_exact_resolved_test_paths(self):
        case = {"issue": "1", "symbol": "m.js#x", "targets": ["a.js", "b.js"]}
        text = b"  [TEST] a.js +2\n[TEST?] b.js\n[SUGGESTED] b.js\n[TEST] b.js.bak\n"
        row = measure(case, {"compact": text})
        self.assertEqual(row["compact_matched"], 1)
        self.assertEqual(row["compact_bytes"], len(text))
        self.assertNotIn("compact_tokens", row)

    def test_hints_do_not_count_as_graph_matches(self):
        row = score({"issue": "1", "symbol": "m.js#x", "targets": ["a", "b"]}, {
            "candidate_tests": ["a", "a", "other"],
            "suggested_tests": [{"file": "b"}],
            "impacted_files": [],
        })
        self.assertEqual((row["matched"], row["suggested"], row["candidates"]), (1, 1, 2))

    def test_new_fixtures_have_no_retrieval_denominator(self):
        self.assertEqual(sum(bool(c["targets"]) for c in CASES), 4)
        self.assertEqual(len({c["issue"] for c in CASES}), 6)
        case = next(c for c in CASES if c["issue"] == "24500")
        row = score(case, {"candidate_tests": ["other"], "impacted_files": []})
        self.assertIsNone(row["matched"])
        self.assertIsNone(row["suggested"])


if __name__ == "__main__":
    unittest.main()
