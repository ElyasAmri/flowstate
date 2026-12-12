import unittest

from receipt_audit import audit, unique_object
from policy import APPROVED, REJECTED_OVER_CAP, ESCALATE_BORDERLINE, ESCALATE_LOW_CONFIDENCE

KEY = {"a": APPROVED, "b": REJECTED_OVER_CAP, "c": ESCALATE_BORDERLINE}


def row(i, decision):
    return {"id": i, "decision": decision}


class ReceiptAuditTest(unittest.TestCase):
    def test_missing_is_neither_review_nor_bypass(self):
        report = audit(KEY, [row("b", KEY["b"]), row("a", APPROVED)])["overall"]
        self.assertEqual(report["exact_verdict"]["rate"], 2 / 3)
        self.assertEqual(report["review_missing"]["rate"], 1)
        self.assertEqual(report["review_routed"]["rate"], 0)
        self.assertEqual(report["review_bypassed"]["rate"], 0)

    def test_wrong_routes(self):
        rows = [row("a", KEY["b"]), row("b", APPROVED), row("c", APPROVED)]
        report = audit(KEY, rows)["overall"]
        for name in ("eligible_denied", "ineligible_approved", "review_bypassed",
                     "wrong_route_among_auto", "unsafe_among_denials"):
            self.assertEqual(report[name]["rate"], 1)
        self.assertEqual(report["unsafe_among_approvals"]["count"], 2)

    def test_reason_mismatch_and_empty_slice_denominator(self):
        report = audit(KEY, [row("c", ESCALATE_LOW_CONFIDENCE)],
                       {"a": "ar", "b": "en", "c": "mixed"})["by_language"]
        self.assertEqual(report["mixed"]["review_routed"]["rate"], 1)
        self.assertEqual(report["mixed"]["exact_verdict"]["rate"], 0)
        self.assertIsNone(report["en"]["eligible_denied"]["rate"])
        self.assertEqual(report["ar"]["missing"]["count"], 1)

    def test_outage(self):
        report = audit(KEY, [])["overall"]
        self.assertEqual(report["missing"]["rate"], 1)
        self.assertIsNone(report["wrong_route_among_auto"]["rate"])

    def test_bad_inputs(self):
        for rows in ([row("a", APPROVED)] * 2, [row("d", APPROVED)], [row("a", None)],
                     [row("a", "APPROVED_BY_OPERATOR")], [row("a", "invalid")], [{}], {}):
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                audit(KEY, rows)
        with self.assertRaises(ValueError):
            audit(KEY, [], {"a": "en"})
        with self.assertRaises(ValueError):
            audit({}, [])
        with self.assertRaises(ValueError):
            unique_object([("a", 1), ("a", 2)])
