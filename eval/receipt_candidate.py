"""Shadow comparison only. No validation outcome is sent to a review queue."""
from collections import Counter
from datetime import date
import re

from policy import ELIGIBLE_CATEGORIES, INELIGIBLE_CATEGORIES
from receipt_probe import EXAMPLES, run

DIGITS = str.maketrans(EXAMPLES['digits'], '0123456789')
DECIMAL = chr(0x066B)  # Arabic decimal separator
CATEGORIES = ELIGIBLE_CATEGORIES | INELIGIBLE_CATEGORIES


def prepare(fields):
    """Return a normalized copy or None for unresolved evidence."""
    if not isinstance(fields, dict):
        return None
    for flag in ('unrecognized', 'unparseable'):
        if fields.get(flag, False) is not False:
            return None
    merchant = fields.get('merchant')
    if not isinstance(merchant, str) or not merchant.strip():
        return None
    receipt = fields.get('receipt_no')
    if receipt is not None and not isinstance(receipt, str):
        return None
    confidence = fields.get('confidence')
    if type(confidence) not in (int, float) or not 0 <= confidence <= 1:
        return None
    total = fields.get('total')
    if type(total) not in (str, int, float):
        return None
    amount = str(total).translate(DIGITS).replace(DECIMAL, '.')
    if not re.fullmatch(r'[0-9]{1,9}(?:\.[0-9]{1,2})?', amount) or float(amount) <= 0:
        return None
    raw = fields.get('date')
    if not isinstance(raw, str):
        return None
    day = raw.translate(DIGITS)
    if not re.fullmatch(r'[0-9]{4}-[0-9]{2}-[0-9]{2}', day):
        return None
    try:
        date.fromisoformat(day)
    except ValueError:
        return None
    items = fields.get('items')
    if not isinstance(items, list) or not items:
        return None
    normalized = []
    for item in items:
        category = item.get('category') if isinstance(item, dict) else None
        if category == EXAMPLES['electronics']:
            category = 'electronics'
        if not isinstance(category, str) or category not in CATEGORIES:
            return None
        normalized.append(dict(item, category=category))
    return dict(fields, items=normalized, date=day, total=amount)


def group(result):
    return result.split('_')[0].split(':')[0]


if __name__ == '__main__':
    transitions = Counter()
    for before, after in zip(run(), run(prepare), strict=True):
        if before[0] != after[0]:
            raise ValueError('Unpaired inputs')
        for lang, old, new in zip(('en', 'ar'), before[1:], after[1:], strict=True):
            transitions[group(old), group(new)] += 1
            if old != new:
                print(before[0], lang, old, '->', new)
    for (old, new), count in sorted(transitions.items()):
        print(old, '->', new, count)
