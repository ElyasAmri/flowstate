"""Offline pre-operator routing audit. See docs/receipt-pilot.md."""
import argparse
from collections import Counter
import json
from pathlib import Path

from policy import APPROVED, ESCALATE_VERDICTS, REJECTED_VERDICTS

DATA = Path(__file__).parent / "data"
ROUTES = {APPROVED: "approve", **dict.fromkeys(ESCALATE_VERDICTS, "review"),
          **dict.fromkeys(REJECTED_VERDICTS, "deny")}
LANGUAGES = {"ar", "en", "mixed", "unknown"}


def unique_object(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError("duplicate JSON property")
    return result


def read(path):
    return json.loads(path.read_text(encoding="utf-8-sig"), object_pairs_hook=unique_object)


def rate(count, total):
    return {"count": count, "total": total, "rate": count / total if total else None}


def summarize(ids, key, predictions):
    matrix = Counter((ROUTES[key[i]], ROUTES.get(predictions.get(i), "missing")) for i in ids)
    approve, deny, review = "approve", "deny", "review"
    rows = (approve, deny, review)
    cols = (*rows, "missing")
    reference = {a: sum(matrix[a, b] for b in cols) for a in rows}
    proposed = {b: sum(matrix[a, b] for a in rows) for b in cols}
    auto = proposed[approve] + proposed[deny]
    wrong = auto - matrix[approve, approve] - matrix[deny, deny]
    return {
        "cases": len(ids),
        "reference_by_prediction": {a: {b: matrix[a, b] for b in cols} for a in rows},
        "exact_verdict": rate(sum(key[i] == predictions.get(i) for i in ids), len(ids)),
        "missing": rate(proposed["missing"], len(ids)),
        "eligible_denied": rate(matrix[approve, deny], reference[approve]),
        "ineligible_approved": rate(matrix[deny, approve], reference[deny]),
        "unsafe_among_denials": rate(proposed[deny] - matrix[deny, deny], proposed[deny]),
        "unsafe_among_approvals": rate(proposed[approve] - matrix[approve, approve], proposed[approve]),
        "review_bypassed": rate(matrix[review, approve] + matrix[review, deny], reference[review]),
        "review_missing": rate(matrix[review, "missing"], reference[review]),
        "review_routed": rate(matrix[review, review], reference[review]),
        "auto_coverage": rate(auto, len(ids)),
        "wrong_route_among_auto": rate(wrong, auto),
    }


def audit(key, rows, languages=None):
    if not isinstance(key, dict) or not key or any(
        not i.strip() or not isinstance(v, str) or v not in ROUTES for i, v in key.items()
    ):
        raise ValueError("expected nonempty id to pre-operator verdict mapping")
    if not isinstance(rows, list):
        raise ValueError("expected prediction array")
    predictions = {}
    for n, row in enumerate(rows, 1):
        if not isinstance(row, dict) or not isinstance(row.get("id"), str) or row["id"] not in key:
            raise ValueError(f"unknown or missing id at row {n}")
        if row["id"] in predictions:
            raise ValueError(f"duplicate id at row {n}")
        if not isinstance(row.get("decision"), str) or row["decision"] not in ROUTES:
            raise ValueError(f"invalid pre-operator verdict at row {n}")
        predictions[row["id"]] = row["decision"]
    result = {"overall": summarize(key, key, predictions)}
    if languages is not None:
        if not isinstance(languages, dict) or languages.keys() != key.keys() or any(
            not isinstance(v, str) or v not in LANGUAGES for v in languages.values()
        ):
            raise ValueError("expected language for each reference id: ar, en, mixed or unknown")
        result["by_language"] = {
            lang: summarize([i for i in key if languages[i] == lang], key, predictions)
            for lang in sorted(set(languages.values()))
        }
    return result


def demo():
    # Reproduce historical scoring in memory without writing to eval/data.
    import contextlib
    import io
    from unittest.mock import patch
    import score

    key = read(DATA / "coru_key.json")
    scenarios = {"control": {}, "missing_review": {"SYN-010": None},
                 "wrong_denial": {"SYN-001": "REJECTED_OVER_CAP"},
                 "wrong_approval": {"SYN-004": APPROVED},
                 "bypass": {"SYN-010": APPROVED}}
    for name, changes in scenarios.items():
        rows = [{"id": i, "decision": changes.get(i, v)} for i, v in key.items()
                if changes.get(i, v) is not None]
        with patch.object(score, "load", {"key": key, "rows": rows}.__getitem__), \
                contextlib.redirect_stdout(io.StringIO()):
            old = score.coru_track(name, "rows", "key")
        current = audit(key, rows)["overall"]
        print(name, "legacy accuracy / review recall / false approvals:",
              *(f"{old[k]:.1%}" for k in ("accuracy", "escalation_recall", "false_auto_approve_rate")))
        for metric in ("exact_verdict", "review_routed", "missing", "eligible_denied",
                       "ineligible_approved", "review_bypassed"):
            item = current[metric]
            print(f"  {metric}: {item['count']}/{item['total']}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--demo", action="store_true")
    mode.add_argument("--predictions", type=Path)
    parser.add_argument("--key", type=Path)
    parser.add_argument("--languages", type=Path)
    args = parser.parse_args()
    if args.demo:
        if args.key or args.languages:
            parser.error("demo uses only the bundled fixture")
        demo()
        return
    try:
        languages = read(args.languages) if args.languages else None
        if args.languages and languages is None:
            raise ValueError("expected language mapping")
        result = audit(read(args.key or DATA / "coru_key.json"), read(args.predictions), languages)
    except (OSError, ValueError) as exc:
        parser.error(str(exc))
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
