<script lang="ts">
  import { onMount } from "svelte";
  import {
    ApiError, listRecovery, recoveryDetail, decideRecovery,
    type RecoveryCase, type RecoveryDetail, type RecoveryAction,
  } from "../lib/api";
  import { t } from "../lib/i18n.svelte";

  let { token, onexpired }: { token: string; onexpired: () => void } = $props();
  let items = $state<RecoveryCase[]>([]);
  let offset = $state(0);
  let detail = $state<RecoveryDetail | null>(null);
  let busy = $state(false);
  let error = $state("");
  let recorded = $state(false);
  let action = $state<RecoveryAction>("record_review");
  let note = $state("");
  let evidence = $state("");
  let confirmed = $state(false);
  const actionable = $derived(detail?.case.caseStatus === "failed" && detail.case.runStatus === "error");
  const canSubmit = $derived(actionable && detail?.audit.chainValid && !busy && note.trim().length > 0
    && (action !== "retry" || detail.case.retrySafe)
    && (action !== "close_external" || evidence.trim().length > 0)
    && (action === "record_review" || confirmed));

  function failed(cause: unknown) {
    error = String(cause);
    if (cause instanceof ApiError && cause.status === 401) onexpired();
  }

  async function refresh(next = offset) {
    busy = true;
    error = "";
    try {
      const page = await listRecovery(next, token);
      items = page;
      offset = next;
    } catch (cause) { failed(cause); }
    finally { busy = false; }
  }

  async function open(runId: string) {
    busy = true;
    error = "";
    recorded = false;
    detail = null;
    action = "record_review";
    note = "";
    evidence = "";
    confirmed = false;
    try { detail = await recoveryDetail(runId, token); }
    catch (cause) { failed(cause); }
    finally { busy = false; }
  }

  async function decide() {
    if (!detail || !canSubmit) return;
    const runId = detail.case.runId;
    busy = true;
    recorded = false;
    error = "";
    try {
      await decideRecovery(runId, {
        action, expectedEventCount: detail.case.eventCount,
        note: note.trim(), evidence: evidence.trim() || undefined,
      }, token);
      await open(runId);
      recorded = true;
    } catch (cause) { failed(cause); }
    finally { busy = false; }
  }

  onMount(() => { void refresh(); });
</script>

<section class="card" data-testid="recovery-panel">
  <div class="row">
    <h2 class="grow">{t("recoveryQueue")}</h2>
    {#if detail}
      <button disabled={busy} onclick={() => { detail = null; recorded = false; void refresh(); }}>{t("back")}</button>
      <button disabled={busy} onclick={() => detail && open(detail.case.runId)}>{t("refresh")}</button>
    {:else}
      <button disabled={busy} onclick={() => refresh()}>{t("refresh")}</button>
    {/if}
  </div>
  {#if error}<p class="error" role="alert" data-testid="recovery-error">{error}</p>{/if}
  {#if busy}<p class="muted" role="status">{t("loading")}</p>{/if}
  {#if recorded}<p role="status" data-testid="recovery-recorded">{t("recoveryRecorded")}</p>{/if}

  {#if detail}
    <h3 dir="auto">{detail.case.caseReference} / {detail.case.flowId}</h3>
    <p>{t("statusLabel")}: <strong data-testid="recovery-status">{detail.case.caseStatus}</strong> / {detail.case.runStatus}</p>
    <p class="muted">{t("lastRecordedStep")}: <span dir="auto">{detail.case.lastNodeId ?? t("noneRecorded")}</span></p>
    {#if actionable}
      <div class="msg" dir="auto">{detail.case.failureReason}
{detail.case.diagnostic ?? ""}</div>
    {/if}
    {#if !detail.audit.chainValid}
      <p class="error" role="alert">{t("recoveryInvalidAudit")}</p>
    {/if}
    {#if actionable}
      <p class="msg" data-testid="retry-safety">{detail.case.retrySafe ? t("recoverySafeRetry") : t("recoveryUncertain")}</p>
      <label class="field">
        <span>{t("recoveryAction")}</span>
        <select data-testid="recovery-action" disabled={busy || !detail.audit.chainValid} value={action}
          onchange={(event) => { action = event.currentTarget.value as RecoveryAction; confirmed = false; }}>
          <option value="record_review">{t("recordReview")}</option>
          <option value="retry" disabled={!detail.case.retrySafe}>{t("retryCase")}</option>
          <option value="close_external">{t("closeExternal")}</option>
          <option value="cancel">{t("cancelCase")}</option>
        </select>
      </label>
      {#if action === "close_external"}<p class="muted">{t("externalClosureWarning")}</p>{/if}
      {#if action === "cancel"}<p class="muted">{t("cancelWarning")}</p>{/if}
      <label class="field">
        <span>{t("recoveryReason")}</span>
        <textarea data-testid="recovery-note" rows="3" maxlength="2000" dir="auto" disabled={busy} bind:value={note}></textarea>
      </label>
      <label class="field">
        <span>{t("recoveryEvidence")}{action === "close_external" ? ` (${t("required")})` : ""}</span>
        <input data-testid="recovery-evidence" maxlength="1000" dir="auto" disabled={busy} bind:value={evidence} />
      </label>
      {#if action !== "record_review"}
        <label class="row">
          <input data-testid="recovery-confirm" type="checkbox" style="width:auto" disabled={busy} bind:checked={confirmed} />
          <span>{t("recoveryConfirm")}</span>
        </label>
      {/if}
      <button class="primary" data-testid="recovery-submit" disabled={!canSubmit} onclick={decide}>{t("recordDecision")}</button>
    {/if}

    {#if detail.documents.length}
      <h3>{t("documentsTitle")}</h3>
      <ul>{#each detail.documents as document (document.id)}<li dir="auto">{document.filename} ({document.size} bytes)</li>{/each}</ul>
    {/if}
    <h3>{t("caseTrail")}</h3>
    <div class="trace" data-testid="recovery-audit">
      {#each detail.audit.events as event (event.seq)}
        <details class="entry">
          <summary>{event.seq}: {event.kind} {event.nodeId ?? ""} / {event.createdAt}</summary>
          <pre class="msg" dir="auto" style="overflow-wrap:anywhere">{JSON.stringify(event.detail, null, 2)}</pre>
        </details>
      {/each}
    </div>
  {:else}
    {#if !busy && !items.length}<p class="muted">{t("noRecoveryCases")}</p>{/if}
    {#each items as item (item.runId)}
      <div class="task" data-testid="recovery-case">
        <div class="grow">
          <strong dir="auto">{item.caseReference} / {item.flowId}</strong>
          <p class="error" dir="auto">{item.failureReason}</p>
          <p class="muted">{t("lastRecordedStep")}: {item.lastNodeId ?? t("noneRecorded")} / {item.updatedAt}</p>
          <p>{item.retrySafe ? t("retryEligible") : t("reconciliationRequired")}</p>
        </div>
        <button disabled={busy} onclick={() => open(item.runId)}>{t("view")}</button>
      </div>
    {/each}
    <div class="row">
      <button disabled={busy || offset === 0} onclick={() => refresh(Math.max(0, offset - 50))}>{t("previousPage")}</button>
      <button disabled={busy || items.length < 50} onclick={() => refresh(offset + 50)}>{t("nextPage")}</button>
    </div>
  {/if}
</section>
