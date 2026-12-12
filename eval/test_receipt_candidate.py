import unittest

from receipt_candidate import prepare
from receipt_probe import AR, BASE, EXAMPLES


class CandidateTest(unittest.TestCase):
    def test_invalid_evidence(self):
        for field, values in {
            'total': [False, 0, -1, 'NaN', float('inf'), '1e2', '1.234', EXAMPLES['grouped']],
            'date': ['2026-02-30', '01/05/2026', '20260531', None],
            'confidence': [True, float('nan'), None, 1.2, -1],
            'items': [[], [{}], [None], [{'category': []}], [*BASE['items'], {'category': 'unknown'}]],
            'merchant': [' ', 1],
            'unrecognized': [True, 'false'],
        }.items():
            for value in values:
                with self.subTest(field=field, value=value):
                    self.assertIsNone(prepare({**BASE, field: value}))

    def test_preserve_original(self):
        source = dict(BASE, date=BASE['date'].translate(AR), total=EXAMPLES['decimal'],
                      items=[{'category': EXAMPLES['electronics']}])
        result = prepare(source)
        self.assertEqual(result['date'], BASE['date'])
        self.assertEqual(result['total'], '120.50')
        self.assertEqual(result['items'][0]['category'], 'electronics')
        self.assertEqual(source['items'][0]['category'], EXAMPLES['electronics'])

    def test_thresholds_pass_through(self):
        for total in (949.99, 950, 1050, 1050.01):
            for confidence in (0, 0.69, 0.70, 1):
                result = prepare(dict(BASE, total=total, confidence=confidence))
                self.assertEqual(float(result['total']), total)
                self.assertEqual(result['confidence'], confidence)
