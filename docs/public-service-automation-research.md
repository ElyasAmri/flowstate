# Flowstate research: accountable automation of Arabic public services

12 December 2026 | First evidence review | Product baseline: 31138195

**Decision:** Test whether a bilingual caseworker can verify a receipt faster and more accurately with Flowstate than with a structured form alone. Keep the official decision with the officer. Do not start by predicting who should receive a benefit.

The most promising product is an evidence trail that an applicant can correct, an officer can defend and a policy owner can update. A visual workflow is useful infrastructure. The harder problem is keeping a decision defensible after a document was misread, an exception was missed or a rule changed.

## 1. What the project actually establishes

The [project description](../README.md#L3-L17) proposes visually authored state machines, typed channels and Fanar-assisted interpretation. The [reported interpreter run](../README.md#L323-L341) demonstrates one pause, review and resumption. That supports feasibility, not production throughput, compliance or appeal quality.

| Question | Evidence in this checkout | What remains unproven |
| --- | --- | --- |
| Can a model recover a recorded outcome? | The [project comparison](../README.md#L304-L321) reports 100% for four models when judicial reasoning is included. | Whether the model can decide a new case; the reasoning can reveal the answer. |
| Can it predict from facts alone? | On the reported small Arabic exercise, results fall to 56% for Fanar, 60% for DeepSeek, 74% for Claude and 84% for GPT-5.5. | These are neither receipt OCR scores nor measures of legal correctness. Historical outcomes can themselves be disputed. |
| Are the receipt verdicts independently adjudicated? | [The generator](../eval/parse_coru.py#L252-L296) defaults to 20 synthetic receipts. It gives the blind task extracted fields and generates the answer key with the policy. | Agreement with this key tests conformity to a specification. It cannot validate the specification or reading a photograph. |
| Is automation volume known? | Counting the [20 checked-in labels](../eval/data/coru_key.json) gives 5 approvals, 7 rejections and 8 escalations across 12 verdict names. | This is branch coverage material, not a prevalence sample. Neither 40% review in this file nor the [illustrative policy's](receipt-claims-policy.md#L48-L83) roughly 10% should drive staffing. |

Track model, endpoint, date, prompts, input fields and split per experiment. The [harness notes](../eval/README.md#L1-L6) describe a Claude substitute for one track; the [project findings](../README.md#L288-L302) also describe live Fanar runs. Do not attribute every result to the deployed model. These are repository reports and a fresh count of labels, not a replication.

## 2. Where the delay might actually be

Before buying or building more AI, trace a consecutive sample of cases from first attempt through correction, decision and appeal. Distinguish queue time, officer touch time, waiting for the applicant and waiting for another institution. Include abandoned submissions. A 90% reduction in transcription time barely changes a ten-day queue if transcription took two minutes and a weekly committee controls release.

| Observed bottleneck | Lowest-complexity intervention | What would justify adding AI? |
| --- | --- | --- |
| Applicants submit incomplete packets | Bilingual checklist, examples, save and resume | A model detects a missing or illegible page better than form checks without blocking valid uploads. |
| Staff retype totals and dates | Accept structured electronic receipts or validate typed amounts | Photo extraction saves net correction time on paper receipts. |
| Officers disagree about eligibility | Resolve ambiguous guidance and publish worked examples | Do not automate unresolved discretion. Search for relevant approved guidance instead. |
| Work sits between departments | Visible ownership, timer and handoff receipt | None required to test this explanation. |
| Appeals require recreating the original case | Versioned evidence and reason codes | Draft a plain-language summary only if officers can verify every statement. |

Interview applicants who needed assistance as well as successful online users. Ask them to demonstrate the last correction they made. Ask officers to show a case they sent back and a case they overrode; ask policy owners which exceptions are lawful and which merely reflect backlogs. Log differences between the written rule and actual practice. A frequently observed path is not legal authority.

## 3. Government and governance context

Qatar's [Digital Agenda 2030](https://www.mcit.gov.qa/en/about-us/digital-agenda-2030) identifies digital government as a pillar. This is strategic context, not approval of a specific service, vendor, model or hosting region. The local starting point for privacy review is [Law No. 13 of 2016, Arabic text](https://almeezan.qa/legislations/law/2016/13/general). Verify the current text, guidance, applicable sector rules and exceptions with qualified local counsel before using real records. Neither a self-hosted model nor a human sign-off proves compliance.

Proposed pre-pilot dossier:

1. Service owner identifies legal authority, delegated decisions, effective dates, mandatory discretion, response times and appeal route. Distinguish guidance from binding rules.
2. Privacy lead maps each field from intake through model calls, logs, reviewer exports, backups and deletion. A pharmacy receipt may reveal sensitive information even without an explicit diagnosis. Establish permitted purpose, access, retention, transfer terms, provider reuse restrictions and incident handling before collection.
3. Operations appoints a named reviewer, independent appeal owner and outage fallback. Preserve the original submission time when a user switches to assisted service.
4. Publish how assistance works, what is uncertain, who is accountable and how to contest an error. Test that the applicant can complete the correction without starting over.

International comparators, not Qatari obligations: [Canada's scope guide](https://www.canada.ca/en/government/system/digital-government/digital-government-innovations/responsible-use-ai/automated-decision-making/guide-scope-directive-automated-decision-making.html) covers certain partial as well as full automation. Assess the effect on a case, not simply whether an officer clicks the last button. Use the [NIST AI RMF](https://www.nist.gov/itl/ai-risk-management-framework) as a voluntary structure for ownership, context, measurement and response. Use [WCAG 2.2](https://www.w3.org/TR/WCAG22/) as an accessibility test target, including language identification, errors, focus and redundant entry. Also test Arabic reading order, mixed-direction receipt numbers, keyboard operation, small screens and screen readers with users.

## 4. Rules as code and alternatives

The [New Zealand Better Rules discovery report](https://www.digital.govt.nz/dmsdocument/95-better-rules-for-government-discovery-report/html) is a starting point for collaborative drafting. Run a workshop with a policy drafter, frontline officer, engineer and applicant advocate. Translate one clause into definitions, examples and counterexamples before drawing nodes. Give each rule a stable identifier, source clause, owner, effective interval, input definitions, precedence, explanation and tests. A rule can be deterministic and still be wrong.

| Alternative | Established capability or baseline | How Flowstate should be compared |
| --- | --- | --- |
| Staff plus a validated bilingual form | Captures structured facts without a model | Can assisted intake reduce total effort, including work transferred to applicants? |
| [Camunda business rule tasks](https://docs.camunda.io/docs/components/modeler/bpmn/business-rule-tasks/) | Separates process orchestration from evaluating a DMN decision | Give both tools a cap change. Measure time to review the affected cases, run regression tests and explain the difference. |
| [AWS Step Functions](https://docs.aws.amazon.com/step-functions/latest/dg/tutorial-human-approval.html) | Documents pausing for human approval and continuing on response | Test delegated review, expired requests, retries and recovery. Pause and resume alone is not differentiation. |
| Existing case-management system plus extraction service | A plausible integration alternative, not a verified local installation | Compare a side panel against replacing intake. Include integration cost, staff training and ownership of appeals. |

**Hypothesis to test:** policy owners will value seeing the exact Arabic source fragment, normalized value, applicable rule and correction path together more than a larger catalog of automation nodes. Compare task completion and errors with a conventional case view. This review does not establish that competitors lack these features.

Keep policy evaluation separate from process state. For replay, freeze normalized inputs, the relevant date and time zone, policy version, registry snapshot and duplicate history as of the original decision. Store a permitted evidence reference and the original model output under retention controls. Re-running the model today is a new experiment. Replaying the old rule on recorded inputs explains the old decision. Reassessing under a new rule answers a third question.

## 5. Arabic document processing: narrow the claim

The [Fanar technical paper](https://arxiv.org/abs/2501.13944) describes an Arabic-centric platform with multiple capabilities. It does not give a guarantee for the precise endpoint, model revision or pharmacy receipts used here. Pin the deployed configuration. The updated [ReceiptSense paper, formerly CORU](https://arxiv.org/abs/2406.04493) reports 20,000 annotated receipts, 30,000 OCR-annotated images and 10,000 item-level annotations. These are different tasks and units, not 60,000 independent benefit decisions. Check the release, permitted uses, overlap and local representativeness before training or evaluation.

Compare three paths on the same images: conventional OCR plus field rules, direct vision extraction and officer transcription. Separately run the policy on independently verified fields. This isolates reading failures from policy failures. Include mixed Arabic and English, Arabic-Indic digits, alternate separators, ambiguous dates, rotated photos, thermal fading, long receipts, discounts, returns, subtotal versus total, unseen shops and unfamiliar templates. Split by merchant family and template as well as time. Report performance on previously unseen merchants separately from registry coverage.

Example for the [illustrative 1,000 QAR cap and 5% review band](receipt-claims-policy.md#L48-L83):

- A receipt shows 1,020 QAR. This is both above the cap and inside the review band. Obtain a signed precedence rule before treating either action as correct. Test 950, 1,000 and 1,050 plus one minor unit on each side.
- If extraction produces 102.00 instead, a deterministic engine could confidently apply the wrong branch. Show the total in context and compare line arithmetic, currency and discounts. Do not silently fix a mismatch.
- Two purchases at the same shop on the same day with the same amount can be genuine. A match is evidence for investigation, not necessarily proof of duplication. Test repeated uploads separately from distinct transactions.
- Distinguish a missing document from an unreadable image or an unavailable model. Provide correction or manual intake instead of turning a technical failure into an adverse eligibility finding.

## 6. Human oversight that can change the outcome

[Bucinca, Malaya and Gajos](https://arxiv.org/abs/2102.09692) studied 199 participants. Interventions requiring more active thought reduced overreliance relative to simple explanations, with a cost in perceived usability. That is evidence for testing an interface, not an estimate of local officer behavior.

Randomize comparable practice cases across officers. Compare evidence alone, evidence with an immediate suggestion and evidence with the suggestion revealed after an independent field check. Balance order and avoid showing the same officer the same receipt twice. Seed plausible incorrect recommendations only in simulation. Measure incorrect advice accepted, correct advice overturned, handling time and workload. Audit some apparently routine cases too: a reviewer cannot correct an error the workflow never sends them.

The reviewer needs the original field crop in context, competing readings, applicable rule, authority to change the field and an option to request clarification. A correction should show which downstream decisions change. The applicant needs a reason and a next action, not model confidence. For example: "We could not distinguish the subtotal from the amount paid. Upload a clearer photo of the bottom of the receipt or ask for manual review. Your original submission date will be kept." Use this wording only if the service can honor it.

## 7. Pilot protocol and stop conditions

See the [follow-up receipt pilot](receipt-pilot.md) for a reproducible missing-output experiment, scoring tool and sample plan.

**Stage A: establish a baseline.** Pick one service and one office. Use a consecutive cohort for realistic prevalence and a separate challenge set for rare harms. Pre-register primary outcomes, minimum useful time saving, harm tolerances and subgroup reporting before selecting a model. Obtain permissions first. Start with synthetic examples if permissions are pending.

**Stage B: independent reference.** Two bilingual reviewers label fields, evidence locations, applicable clauses and appropriate next action without seeing model output. A third resolves disagreements. Retain unresolved cases as review-required. Do not derive test truth solely from the running rule engine. Freeze a holdout and document exclusions.

**Stage C: shadow operation.** Run alongside normal service without affecting decisions, payments, queue order or notices. Compare the current process, validated form and assisted intake on equivalent cases. Measure both applicant burden and office time. Include outages and corrections in denominators.

| Metric | Denominator and interpretation |
| --- | --- |
| Critical field accuracy | Exact normalized matches per reference field, plus share of receipts with every critical field correct. Report unreadable inputs separately. |
| Wrong adverse action | Incorrect proposed denials divided by eligible cases; also report incorrect denials divided by proposed denials. |
| Wrong approval | Incorrect proposed approvals divided by ineligible cases. Report monetary exposure separately. |
| Missed review | Cases incorrectly bypassing review divided by all reference review-required cases. |
| Coverage and residual error | Share proposed for automatic handling, paired with error among that subset. Compare at matched coverage. |
| Service performance | Median and 95th percentile elapsed time, staff minutes per resolved case, repeat submissions and abandonment. Include follow-up. |
| Distribution | Show counts and uncertainty by language, layout, channel and image quality. Do not claim parity from sparse groups. |

With zero observed errors in 100 independent eligible cases, the one-sided 95% binomial upper bound on erroneous denial is still about 2.95% (`1 - 0.05^(1/100)`). To put that bound below 1% with zero errors requires at least 299 eligible cases, not merely 299 uploads. This is an illustration, not a release threshold. Correlated templates, sampling bias and repeated model selection can make it optimistic.

**Stage D: decision.** Stop and investigate any real-world action during shadow mode, exposure of personal data, inability to reconstruct a decision or systematic error in a language group. Resume only after the owner documents remediation and repeats affected tests. If assisted intake saves time without exceeding agreed harm limits, consider officer-confirmed prefill only. Automatic adverse decisions require a separate authority and evidence review.

Estimate net minutes saved per case as current staff minutes minus assisted verification, exception handling, correction and audit minutes, weighted by observed case mix. Convert to value using actual loaded costs and subtract hosting, model, integration, support and policy-maintenance costs. Report applicant time separately. Reject the AI component if a simpler form produces equivalent service outcomes at lower cost.

## 8. Evidence limits and next research

This is a targeted desk review, not a systematic review, legal opinion or field trial. Research papers were reviewed at abstract level; product documentation describes capabilities, not independent performance. Qatar MCIT, Al Meezan and New Zealand discovery references were located through official search excerpts; full text was not verified here. Validate these locally before relying on them. No agency demand, real case distribution, processing cost or willingness to procure has been established.

Next deliverables in order: a measured case journey with drop-offs; a signed policy table with contested examples; a bilingual annotation guide and frozen holdout; a comparative shadow report with errors and costs; a documented decision to proceed, simplify or stop. The first question for a partner is: **Which step consumes the most time after counting returned applications, and what evidence would let us remove that step safely?**
