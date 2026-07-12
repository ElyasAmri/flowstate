# Flowstate demo

One command stands up the whole product story:

```bash
bash demo/run.sh            # start (reuses demo state)
bash demo/run.sh --fresh    # wipe state and start clean
```

It builds what's missing, starts the runtime (serving the citizen portal and
the inbox), seeds two published Arabic services and staff accounts, and runs a
terminal **notification gateway** — the citizen's "SMS" prints right in your
terminal when their case resolves.

| What | Where |
| --- | --- |
| Citizen portal (Arabic, RTL) | `http://localhost:8080/` |
| Bureaucrat inbox | `http://localhost:8080/inbox` — `rana / clerk-pass-1` |
| Policy-maker (studio Deploy) | `sami / policy-pass-1` |
| Admin (API) | `admin / flowstate-demo` |

## The 5-minute walkthrough

**Beat 1 — the citizen (شهادة سكن).** Open the portal. The form is generated
from the flow's channel schema — Arabic labels, a document upload. Fill it,
attach any photo/PDF as the lease, add your email under "لتنبيهك عند صدور
القرار", submit. A reference number (FS-XXXXXXXX) appears — have the audience
note it.

**Beat 2 — the AI + the human gate.** The agent read the proof and returned a
constrained verdict (`ambiguous` — the demo backend simulates Fanar flagging a
P.O.-box lease). The flow suspends at the human gate. In the inbox, sign in as
رنا, open the case: the submitted data, the uploaded lease **rendered inline**,
and the model's full prompt/reply are on one screen. Approve with a note.

**Beat 3 — the citizen hears back.** The terminal running `run.sh` prints the
notification (contact, reference, outcome, decision letter). Track the
reference in the portal: مكتمل — تم الإصدار, with the Arabic message.

**Beat 4 — no humans needed (شهادة عدم ممانعة).** Submit the second service
with a contact. Status shows "قيد المعالجة" — the run is durably parked on a
timer (30 s here, standing in for a statutory objection window; kill the
server mid-wait and restart it if you want to prove durability). It
auto-issues and the notification prints, untouched by staff.

**Beat 5 — accountability.** Any case's full story: audit trail with the exact
agent prompt/reply, the decision, the reviewer's name and note; hash-chained,
replayable (`GET /api/runs/{id}/replay` re-executes the run from the trail and
confirms it matches).

## Swapping in real Fanar

The demo backend (`demo/backends.json`) is the `static` simulation kind. Real
model, one config change, no code:

```json
[
  {
    "name": "assessor",
    "kind": "openai",
    "base_url": "https://api.fanar.qa/v1",
    "model": "Fanar",
    "api_key_env": "FANAR_API_KEY"
  }
]
```

Any OpenAI-compatible server works the same way (vLLM, Ollama, …) — the
on-prem/air-gapped story is the same file.

## Ports & knobs

`PORT` (default 8080), `GW_PORT` (8091), `ADMIN_PASSWORD` (flowstate-demo) —
override via environment. Demo state lives in `demo/.state/` (gitignored).
