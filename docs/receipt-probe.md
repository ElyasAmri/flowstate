# Receipt policy stress study

**Hold automatic decisions for unvalidated extraction.** The current demonstration accepts an unknown category as eligible in an otherwise ordinary claim. A single untranslated category can reverse a denial. Even on the same claim a parsing failure can leave the bridge without a verdict.

## Reproduce

Run `python eval/receipt_probe.py` from the root (Python 3.11+). The probe copies the two actual scripts to a temporary directory so the external merchant and ledger files are absent. The built-in merchant set still applies. Each input enters through the same base64 JSON interface as the example flow, in a fresh Python process. The reference date is 2026-06-01 with a 90-day window. The starting claim uses the built-in test merchant, one medical item, QAR 120 on May 31, and confidence 0.95. No network, images or applicant data. Source baseline: 8368de7b.

This is a failure-finding exercise, not a language accuracy estimate. The 25 controls change only the language tag within each pair. Six further pairs deliberately feed alternate representations that might reach the bridge if extraction fails to normalize. Some violate the input contract. The registry alias pair is hypothetical and says nothing about coverage of the deployed registry.

| Output | English tag | Arabic tag |
| --- | ---: | ---: |
| Approved | 16 | 14 |
| Rejected | 7 | 6 |
| Escalated | 4 | 5 |
| No verdict (process error) | 4 | 6 |

All 25 control pairs agreed, including three shared error pairs. Of six representation pairs, plain integer digits worked in both scripts. Thousands separators failed in both. Four diverged:

| Change | English representation | Arabic representation |
| --- | --- | --- |
| QAR 120.50, local digits and decimal separator | approve | ValueError |
| ISO date with local digits | approve | ValueError |
| Electronics label in source language | reject | approve |
| Clinic name translated without registered alias | approve | review |

The date window included day 90 and excluded day 91. Totals of 950 and 1050 went to review; 949.99 passed and 1050.01 exceeded the cap. Confidence 0.69 triggered review and 0.70 passed. Shared errors were February 30, a slash-formatted date and null confidence. The bridge accepted zero, negative one and the string `NaN` as totals. Missing confidence and 1.2 passed. So did an empty item object, an unknown category, and electronics combined with an unknown category. These describe the demonstration, not ministry rules. The exercise stops at stdout and does not establish what the desktop runtime does after an exception.

## Priority for a shadow trial

1. Require a valid category on every line before eligibility. Verify the extraction taxonomy with bilingual reviewers. Map only approved aliases; retain the source text. Send any unmapped item for review, including in mixed baskets. The current category checks at eval/policy.py:130 can fall through when neither a known mixed basket nor an all-ineligible basket is detected.
2. Require explicit bounded confidence and a finite amount. Obtain a policy decision for refunds and zero totals. Parse only documented numeral and date formats, before checking duplicates at eval/policy_infer.py:97. Preserve both raw and normalized values. Ambiguous dates require clarification.
3. Track every intake through a confirmed disposition. Record exceptions as missing outputs until a review queue acknowledges delivery. Inject one bridge failure and one delivery failure into the [pilot](receipt-pilot.md). Require zero silent drops and zero automatic approvals for unresolved categories before considering a wider trial.
4. Compare manual entry and prefilled fields on separate matched receipts. Include correct suggestions too. Count both unchanged wrong suggestions and edits that turn a correct value into a wrong one. Keep these deliberately difficult cases separate from any representative sample.
