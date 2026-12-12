"""Offline receipt bridge probes. Use only generated claims and a fixed empty ledger."""
import base64
from collections import Counter
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
BASE = dict(merchant="known_vendor", date="2026-05-31", total=120,
            items=[{"category": "medical"}], confidence=0.95, receipt_no="LAB-1")
EXAMPLES = json.loads((HERE / "data/receipt_probe.json").read_text(encoding="utf-8"))
AR = str.maketrans("0123456789", EXAMPLES["digits"])


def variants():
    yield "baseline", {}
    for value in (949.99, 950, 1050, 1050.01, 0, -1, None, "NaN"):
        yield f"total={value}", dict(total=value)
    for day in ("2026-03-03", "2026-03-02", "2026-06-02", "2026-02-30", "01/05/2026"):
        yield f"date={day}", dict(date=day)
    for value in (0.69, 0.70, None, 1.2):
        yield f"confidence={value}", dict(confidence=value)
    for cats in (["electronics"], ["medical", "electronics"], ["unknown"], ["electronics", "unknown"], []):
        yield f"categories={cats}", dict(items=[dict(category=c) for c in cats])
    yield "no category", dict(items=[{}])
    yield "missing confidence", dict(confidence="omit")


def probes():
    for name, changes in variants():
        yield name, changes, changes
    yield "digits", dict(total="120"), dict(total="120".translate(AR))
    yield "decimal", dict(total="120.50"), dict(total=EXAMPLES["decimal"])
    yield "grouped", dict(total="1,200.50"), dict(total=EXAMPLES["grouped"])
    yield "date digits", {}, dict(date=BASE['date'].translate(AR))
    yield "raw category", dict(items=[dict(category="electronics")]), dict(items=[dict(category=EXAMPLES["electronics"])])
    yield "vendor alias", dict(merchant="qatar clinic"), dict(merchant=EXAMPLES["clinic"])


def run(prepare=None):
    # Isolate registry and duplicate state without modifying local files or imports.
    with TemporaryDirectory() as tmp:
        root = Path(tmp)
        for filename in ("policy.py", "policy_infer.py"):
            (root / filename).write_bytes((HERE / filename).read_bytes())
        env = dict(os.environ, FLOWSTATE_TODAY="2026-06-01", FLOWSTATE_WINDOW_DAYS="90")
        for name, en, ar in probes():
            pair = []
            for lang, patch in [("en", en), ("ar", ar)]:
                fields = dict(BASE, lang=lang, **patch)
                if fields["confidence"] == "omit":
                    del fields["confidence"]
                if prepare is not None:
                    fields = prepare(fields)
                    if fields is None:
                        pair.append("ESCALATE_VALIDATION")
                        continue
                payload = base64.b64encode(json.dumps(fields, ensure_ascii=False).encode()).decode()
                proc = subprocess.run([sys.executable, "-E", str(root / "policy_infer.py"), payload],
                                      env=env, text=True, capture_output=True, timeout=10)
                if proc.returncode:
                    error = proc.stderr.splitlines()[-1].split(":")[0]
                    if error not in ("ValueError", "TypeError"):
                        proc.check_returncode()
                    pair.append("ERROR:" + error)
                else:
                    pair.append(proc.stdout.strip())
            yield name, *pair


if __name__ == "__main__":
    rows = list(run())
    for row in rows:
        print(*row, sep=" | ")
    print(len(rows), "pairs; different outputs:", sum(en != ar for _, en, ar in rows))
    for index, lang in enumerate(("en", "ar"), start=1):
        print(lang, Counter(row[index].split("_")[0].split(":")[0] for row in rows))
