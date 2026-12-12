# Can a receipt fall out of the review queue unnoticed?

Follow-up to the [public service research brief](public-service-automation-research.md). The first measurement decision is to freeze the set of submissions independently of the prediction log. An absent row cannot establish that an applicant reached an officer.

See the [receipt policy stress study](receipt-probe.md) for cases where the bridge itself produces no verdict or an unexpected approval.

## Reviewer rehearsal

Open [the local exercise](../eval/review/index.html) from the checkout in a browser. Keep its sibling scripts beside it. No installation or server is needed. Run `node eval/review/test.cjs` to check scoring.

Randomly assign bilingual reviewers to A or B in equal numbers. Each person completes one set once, without interruption. Both sets use the same eight synthetic receipts in fixed order. The sets swap manual and assisted assignment per receipt. Each arm includes two receipts per language and one obscured total. Two of four simulated prefills per set are wrong. Give no hints about which ones. Do not enter personal data.

Save the JSON at completion. Each row contains the case number, language, mode, elapsed milliseconds including idle time and outcome flags. No entered values or reviewer identifiers are included. A correct response matches both fields or flags an obscured total as unresolved. A correction is a correct final response to a planted error. Compare each case across sets and retain the number of abandoned sessions separately. Refresh discards data.

Use this to rehearse the protocol only. The task tests transcription and category matching with scripted suggestions. It cannot measure model accuracy, benefit eligibility, actual queue delivery or the full time cost of staff review. Do not estimate language effects from these unmatched case types.

## Controlled experiment

The existing scorer (eval/score.py:64) uses submitted predictions for accuracy, and looks for review-required cases within those predictions. Its false approval rate counts unsafe approvals per returned prediction. That is useful for measuring the mix of returned work, but cannot quantify the risk for a specific reference group or detect a missing case by itself.

Start with the bundled synthetic answer key as perfect predictions. Change one case at a time, resetting after each change. The offline demo calls the existing scorer with in-memory inputs, then audits the same predictions against all 20 IDs. No model, applicant data or service is involved.

| Intervention | Existing accuracy | Existing review recall | Existing false approval rate | Cohort result |
| --- | ---: | ---: | ---: | --- |
| Copy reference | 100% | 100% | 0% | 20/20 exact |
| Drop SYN-010 | 100% | 100% | 0% | 19/20 exact; 7/8 routed to review, 1/8 missing |
| Deny SYN-001 for exceeding cap | 95% | 100% | 0% | 1/5 eligible denied |
| Approve SYN-004 | 95% | 100% | 5% | 1/7 ineligible approved |
| Approve SYN-010 | 95% | 87.5% | 5% | 1/8 required reviews bypassed |

The last two errors produce identical aggregate approval rates but call for different investigations: eligibility checks versus human routing. Missing output calls for a third investigation: reconcile intake, attempts and queue receipts. A predicted referral is only a proposed route. Verify delivery separately in an authorized environment. These are injected errors, never estimates of model performance.

## Reproduce locally

From the repository root with Python 3.10 or later, standard library only:

```sh
python eval/receipt_audit.py --demo
python -m unittest discover -s eval -p test_receipt_audit.py
python eval/receipt_audit.py --key key.json --predictions predictions.json --languages languages.json
```

For the last command save these illustrative UTF-8 files outside version control, or pass paths to an approved local directory:

- `key.json`: `{"01":"APPROVED","02":"ESCALATE_BORDERLINE","03":"REJECTED_OVER_CAP"}`
- `predictions.json`: `[{"id":"01","decision":"APPROVED"},{"id":"03","decision":"APPROVED"}]`
- `languages.json`: `{"01":"ar","02":"mixed","03":"en"}`

Expect one missing review and one incorrect approval. Without `--key` the default is the bundled receipt key. Without `--languages` only overall results appear. If provided, language must cover every reference ID; use `unknown` for ambiguous text. Annotate document language independently from interface language. Never infer a person's identity from script. Keep tokens opaque; never submit names, images or written reasons to the audit.

Use one final pre-operator prediction per reference by a predeclared cutoff. Reconcile retries separately. Omit timed-out cases from predictions only. Unknown IDs, duplicates, invalid verdicts and operator outcomes stop the run. JSON rows represent reference routes and columns represent predicted routes. Rates include counts and denominators; null means no observations. Review routed, bypassed and missing partition the required reviews. The two unsafe-among metrics count automatic decisions that should have gone to review as well as opposite decisions. Wrong automatic route ignores reason mismatches within a route; exact verdict counts them. A successful command means the report was generated, never that a release gate passed.

## Bilingual pilot design

1. **Freeze before inference.** Agree on one receipt policy version, currency, date window, handling deadline and service owner. Obtain authorization for data use and deletion. Maintain a private intake manifest including unreadable submissions, failures and withdrawals with permitted disposition. Reconcile every in-scope ID to the reference before scoring. This audit cannot detect omissions from the key itself.
2. **Separate two samples.** Take consecutive cases for operational estimates. Build a separate challenge set balanced across Arabic, English and mixed documents. Cross language with low contrast, cropped totals, refunds, digit styles, competing date formats, subtotal versus total, duplicate submissions and unfamiliar merchants. Keep related receipts and templates together when splitting development and holdout data. Report overlap with any known merchant list. Never pool challenge-set percentages into traffic estimates.
3. **Set independent truth.** Two bilingual reviewers independently record exact printed amounts, normalized minor units, dates, merchant, currency, evidence location, clause and route. A third adjudicates differences without model output. Resolve ambiguity to review under an agreed rule. Keep an adjudication log and count disagreements. Use independent double checks on any translation of reviewer prompts.
4. **Compare intake methods.** In simulation, randomly counterbalance validated manual entry and evidence-linked prefill within language and difficulty. Assign the same receipt to different reviewers across arms. Capture initial field matches, corrected values, completion time including retries and queue acknowledgment. Compare paired case differences in total staff time with uncertainty accounting for reviewer and template clustering. Report applicant effort separately. Only proposed routes go into this tool; field, time and delivery outcomes require separate collection.
5. **Inspect failures first.** Reconcile any missing output before interpreting rates. Trace each unsafe decision to input, extraction, rule or queue handoff. Test a simulated outage with the owner. Pause for privacy exposure, real-world effects, unreconciled loss or unexplained language disparities. Recheck fixes on fresh cases. No automated adverse action during the pilot.

## Planning denominators

For zero observed errors in independent trials with common error probability p, the probability of zero is `(1-p)^n`. Setting this to 0.05 gives a one-sided 95% upper limit of `1 - 0.05^(1/n)`. See [NIST on proportion confidence intervals](https://www.itl.nist.gov/div898/handbook/prc/section2/prc241.htm). Use an appropriate interval for nonzero counts. These examples illustrate precision, not regulatory thresholds.

| Target upper limit with zero errors | Minimum relevant cases |
| --- | ---: |
| Below 5% | 59 |
| Below 2% | 149 |
| Below 1% | 299 |

For separate 1% bounds on wrongful denials for Arabic and English, each needs 299 independent eligible cases. A 299-upload bilingual sample cannot establish both. These are individual bounds; simultaneous claims require multiplicity planning. Correlated templates reduce effective sample size. The 20 constructed cases are unsuitable for population inference.

Before collecting data, specify acceptable harm bounds per route and language, minimum worthwhile time saved including corrections, and who can stop the study. Advance only to another supervised trial if the predeclared bounds and time target are met with complete reconciliation. Otherwise extend the sample under a preplanned design, redesign the failing step, or retain validated entry. Treat sparse groups as unresolved.
