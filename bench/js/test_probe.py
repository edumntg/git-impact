import unittest

from probe import CASES, score


class Scoring(unittest.TestCase):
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
