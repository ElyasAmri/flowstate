# First pilot: enrollment-verification letters

Working packet for [#21](https://github.com/ElyasAmri/flowstate/issues/21),
[#1](https://github.com/ElyasAmri/flowstate/issues/1), and
[#20](https://github.com/ElyasAmri/flowstate/issues/20).
Backlog: [#25](https://github.com/ElyasAmri/flowstate/issues/25).

**Status: proposal, not an approved university policy or customer commitment.**
No partner, source-system access, baseline, price acceptance, or production
outcome has been established. Do not use real applicant data until the
institution approves identity, access, and data handling.

## Offer and buying hypothesis

Reduce turnaround and staff handling time for one university's enrollment
letters without replacing its student information system (SIS).

| Role to identify | Evidence to collect |
| --- | --- |
| Registrar/process owner | A recent real case, governing procedure, exceptions, authority to remove steps |
| Frontline officer | Actual handling time, systems used, rework, handoffs, unofficial workarounds |
| Applicant | First attempt through usable letter, repeated information, visits, unexplained delays |
| IT/integration owner | SIS vendor/version, supported API, sandbox, identity provider, access approval |
| Security/privacy owner | Data classification, retention, model processing restrictions, review process |
| Economic buyer | Budget, alternatives, procurement path, measurable reason to pay |

Ask each person to walk through a recent case rather than rate a hypothetical
product. Request redacted artifacts only through an approved channel. Record
counterexamples, rejected assumptions, and reasons not to buy.

Discovery is complete only when named people confirm the service boundary,
source of truth, decision authority, required integrations, and purchase path.
No calendar or savings estimate substitutes for those answers.

## Proposed service boundary

One institution, one enrollment-letter service, Arabic/English output, one
approved issuance destination, and one notification route. Existing staff
remain accountable for policy and disputed records.

Exclude payments, changes to the student record, automated discretionary
rejections, appeals policy invention, generalized process mining, and a
multi-tenant platform from this first agreement.

### Simplification worksheet

The current process below is a hypothesis to replace after discovery, not a
claim about any university.

| Candidate step | Proposed treatment | Evidence/approval still required |
| --- | --- | --- |
| Student types identity and enrollment details | Reuse verified identity and SIS facts | Identity mapping and authoritative fields |
| Student uploads proof of enrollment already held by university | Remove | Policy owner confirms no independent evidence requirement |
| Officer copies data between systems | Replace with typed lookup and issuance | Supported interfaces, permissions, freshness |
| Supervisor approves every routine letter | Remove only if explicit rules and delegated authority permit | Written authority and exception definition |
| Name or enrollment facts conflict | Pause for authorized review; request only missing evidence | Correction policy, reviewer role, permitted documents |
| Student asks by email for status | Show next action and notify of meaningful changes | Contact verification and disclosure rules |

For every retained rule record: rule ID, policy document/clause, owner,
approver, effective dates, authoritative inputs, deterministic condition,
permitted outcomes, exception route, and test cases. Unresolved rules block
publication; model output does not supply missing institutional authority.

### Proposed rule table (not executable policy)

| Rule | Input and proposed behavior | Unresolved authority |
| --- | --- | --- |
| R1: identify applicant | Bind the request to an authenticated student; do not trust a typed student ID as identity | Institution's SSO/identity owner |
| R2: retrieve enrollment | Fetch current facts from the approved SIS source; absent/stale/unavailable data goes to pending/review, not rejection | Registrar defines freshness and record scope |
| R3: decide routine eligibility | Apply only signed-off eligibility rules; no LLM needed on this path | Registrar supplies rules and exceptions |
| R4: resolve discrepancy | Request specific information in the same case; preserve old answers and evidence | Authorized reviewer and correction deadline policy |
| R5: issue | Use approved template and issuer; confirm external registration before marking issued | Artifact/signature/verification requirements |
| R6: deliver | Notify through verified contact and authorized retrieval; distinguish provider acceptance from delivery | Communications/privacy owner |

## Three acceptance scenarios

1. **Routine:** verified identity -> SIS lookup -> explicit rules -> real letter
   registered and retrievable. Applicant does not re-enter authoritative facts
   or upload redundant evidence.
2. **Correction:** conflicting facts -> officer requests a specific correction
   -> applicant responds -> same case resumes with complete history.
3. **Outage:** request is durably received while SIS/issuance is unavailable ->
   retry/reconciliation -> one case and one artifact, even if the initial
   external success response was lost.

For each scenario retain the release version, evidence source, expected and
actual result, resulting external record, notification outcome, and reviewer
sign-off. Mark fixtures, static model replies, and simulated connectors visibly.
Current tests do not establish these three institutional workflows end to end.

## Failed-case recovery (current runtime)

Run one server process per SQLite database. At startup, claimed initial intake
is retained as failed for review; queued work is processed normally. In the
staff inbox, an admin opens **Failed cases and recovery** to inspect the failure,
recorded steps, documents, and hash-chained audit.

- Retry only when the persisted execution marker proves engine execution never
  started. Fix backend configuration first and restart to reload it. Retry uses
  the same case, receipt, attachments, pinned flow, and submission context.
- If execution may have started (including legacy jobs without the marker),
  inspect the authoritative systems and record review notes. Automated replay
  is blocked even when no step result was committed.
- External closure requires a reconciliation reference; it records the staff
  decision without issuing a document or approving the case. Cancellation ends
  automated processing; neither action reverses external effects or recalls
  notifications already dispatched. Pending notifications are cancelled.
- Every decision requires a reason and the current event count. A stale view or
  inconsistent audit chain blocks changes; refresh after a conflict.

This recovery boundary covers initial intake. It does not establish exactly-once
external issuance, notification delivery, or crash-safe replay of later human
resolution/timer segments. Those require connector-specific reconciliation.

## Integration decision sheet (blocks #3)

Before selecting or coding a live adapter, obtain:

- SIS vendor/version, supported API or approved export, stable record identifier,
  field meanings, freshness guarantees, rate limits, and sandbox access.
- Identity-provider subject -> student-record mapping, approved scopes, service
  credentials delivery method, and who can revoke access.
- An approved definition for not found, stale, contradictory, and unavailable
  responses. Missing infrastructure is not a policy decision.
- Issuance system interface, approved templates/languages, artifact identifier,
  signature requirements, verification/access policy, and revocation behavior.
- A retry/idempotency/reconciliation contract for each external write.
- Data-processing approval and the people responsible for incident escalation.

A CSV import can be an explicitly agreed temporary mode. It must not be
presented as a live authoritative connection. No credentials belong in this
packet or GitHub issues.

## Baseline and pilot measurement protocol

Use consecutive eligible requests over an agreed window, not only successful
cases. Capture incomplete attempts and late/open cases. Select a comparable
baseline service, volume period, and case mix; explain differences and exclude
training/test traffic explicitly. Do not discard failures to improve averages.

| Metric | Definition | Required evidence |
| --- | --- | --- |
| Time to usable outcome | First recorded applicant attempt to an available, valid artifact; report median/p90 for completed cases and open-case age separately | Attempt, submission, issuance, availability timestamps |
| Staff handling | Sum of active handling intervals, excluding idle queue time; report per case and role | Agreed time study or activity measurements, not session duration |
| Applicant effort | Interactions, visits, re-entry, and documents requested per attempted case | Short diary/interview plus recorded requests/responses |
| Completion without intervention | Correct completed cases with no staff action / all eligible submitted cases | Task history plus sampled quality review |
| Rework | Correction, resubmission, reopening and appeal counts with explicit denominators | Case lifecycle and reason codes |
| Backlog | Pending cases by age, stage and responsible party | State transitions and waiting reasons |
| Correctness | Material errors and inappropriate rejections/issuance among reviewed cases, with sampling limits | Independent authorized review |
| Total cost | Staff + model + hosting + notifications + support, with implementation cost reported separately and an agreed allocation period | Actual billed costs and measured handling effort |

Needed events: attempt started, submitted, external wait entered/exited,
information requested/responded, staff work started/stopped, issued,
artifact available, notification status, reopened, withdrawn and failed.
These are measurement requirements, **not a claim that all events are currently
instrumented**. Use approved observation where software instrumentation is absent;
mark missing data instead of deriving staff time from a login or queue timestamp.

Retain pseudonymous case/release identifiers, UTC time, actor category, outcome
and reason codes. Keep names, document bodies, tokens, and raw prompts out of
analytics exports. Agree retention and access with the institution.

Before launch, the process owner and buyer must fill in baseline window,
pilot window, eligible cohort, sample/review size, acceptable material-error
rate, turnaround/effort targets, maximum cost, and stop conditions. Until then,
all targets and savings remain **TBD**. Report uncertainty, case-mix differences,
and applicant burden shifted elsewhere alongside any improvement.

## Commercial and launch agreement

Proposed pricing structure, pending customer evidence: a fixed paid pilot fee
covering the bounded integration and support scope; a separate recurring-price
hypothesis after actual service cost and value are measured. No price or
willingness-to-pay has been validated.

The signed scope must identify the buyer, process/policy owner, IT/security
approvers, responsibilities, approved data, environments, support hours,
acceptance evidence, payment terms, procurement gates, and pilot exit date.

Launch only after identity/access approval, policy sign-off, real integration
checks, durable recovery/idempotency tests, backup restore rehearsal, and an
operational owner are in place. Pre-agree rollback to the institution's existing
service and how queued cases/artifacts will be reconciled. Stop on an agreed
material-error/security threshold or loss of authoritative data integrity.

At review: renew/expand only if the agreed outcomes and safety limits are met.
Record implementation hours, custom code and ongoing support separately so a
successful founder-assisted pilot is not mistaken for repeatable onboarding.

## Next customer input

Name a prospective institution and an introduction to its registrar/process
owner. The first meeting should establish the current service and buying path;
the SIS product and integration owner follow from that conversation. Discovery,
signed policy, baseline collection and live integration remain open in GitHub.
