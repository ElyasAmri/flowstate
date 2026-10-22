<script lang="ts">
  import {
    listTasks,
    claimTask,
    resolveTask,
    runAudit,
    caseByReference,
    caseDocuments,
    documentUrl,
    login as apiLogin,
    logout as apiLogout,
    me as apiMe,
    ApiError,
    type TaskView,
    type AuditView,
    type CaseView,
    type DocumentView,
    type UserView,
  } from "../lib/api";
  import RecoveryPanel from "./RecoveryPanel.svelte";
  import { t, lang, setLang } from "../lib/i18n.svelte";

  let token = $state(localStorage.getItem("flowstate_session") ?? "");
  let user = $state<UserView | null>(null);
  let username = $state("");
  let password = $state("");
  let connected = $state(false);
  let recoveryOpen = $state(false);
  const canRecover = $derived(connected && (!user || user.role === "admin"));
  let connectError = $state("");

  // Restore a live session on load.
  $effect(() => {
    if (!token || connected) return;
    void (async () => {
      try {
        const who = await apiMe(token);
        user = who.user ?? null;
        await refresh();
        connected = true;
      } catch {
        token = "";
        localStorage.removeItem("flowstate_session");
      }
    })();
  });

  function endSession() {
    connected = false;
    user = null;
    selected = null;
    recoveryOpen = false;
    token = "";
    localStorage.removeItem("flowstate_session");
  }

  async function signOut() {
    try {
      await apiLogout(token);
    } finally {
      endSession();
    }
  }

  /** A 401 mid-session (expiry, revocation) drops back to the login form. */
  function onApiError(err: unknown) {
    if (err instanceof ApiError && err.status === 401) endSession();
  }

  let tasks = $state<TaskView[]>([]);
  let selected = $state<TaskView | null>(null);
  let audit = $state<AuditView | null>(null);
  let caseView = $state<CaseView | null>(null);
  let note = $state("");
  let deciding = $state(false);
  let decideError = $state("");
  let decidedCase = $state<CaseView | null>(null);

  async function refresh() {
    const [open, claimed] = await Promise.all([
      listTasks("open", token),
      listTasks("claimed", token),
    ]);
    tasks = [...claimed, ...open];
  }

  async function connect(e: SubmitEvent) {
    e.preventDefault();
    connectError = "";
    try {
      const session = await apiLogin(username, password);
      token = session.token;
      user = session.user;
      localStorage.setItem("flowstate_session", token);
      await refresh();
      connected = true;
      password = "";
    } catch (err) {
      connectError = String(err);
    }
  }

  // Poll the queue while connected and no case is open.
  $effect(() => {
    if (!connected || selected || recoveryOpen) return;
    const id = setInterval(() => void refresh().catch(onApiError), 5000);
    return () => clearInterval(id);
  });

  let documents = $state<DocumentView[]>([]);

  async function open(task: TaskView) {
    selected = task;
    decidedCase = null;
    note = "";
    decideError = "";
    audit = null;
    caseView = null;
    documents = [];
    try {
      [audit, caseView, documents] = await Promise.all([
        runAudit(task.runId, token),
        caseByReference(task.caseReference),
        caseDocuments(task.caseReference, token),
      ]);
    } catch (err) {
      decideError = String(err);
    }
  }

  async function claim(task: TaskView) {
    try {
      await claimTask(task.id, token);
      await refresh();
    } catch (err) {
      onApiError(err);
      connectError = String(err);
    }
  }

  async function decide(decision: "approve" | "reject") {
    if (!selected) return;
    deciding = true;
    decideError = "";
    try {
      decidedCase = await resolveTask(selected.id, decision, note, token);
      await refresh();
    } catch (err) {
      onApiError(err);
      decideError = String(err);
    } finally {
      deciding = false;
    }
  }

  function back() {
    selected = null;
    void refresh().catch(() => {});
  }

  /** The submitted payload from the case_submitted event, for display. */
  const payload = $derived.by(() => {
    const first = audit?.events.find((e) => e.kind === "case_submitted");
    return (first?.detail?.payload ?? {}) as Record<string, unknown>;
  });

  /** Steps for the trail view (skip bookkeeping events). */
  const steps = $derived(
    (audit?.events ?? []).filter((e) =>
      ["step", "gate_opened", "gate_resolved", "timer_started", "timer_fired", "run_finished", "run_failed"].includes(e.kind),
    ),
  );

  interface AgentDetail {
    prompt?: string;
    reply?: string;
    backend?: string;
  }
  function agentOf(e: { detail: Record<string, unknown> }): AgentDetail | null {
    const a = e.detail["agent"];
    return a && typeof a === "object" ? (a as AgentDetail) : null;
  }
</script>

<div class="shell wide">
  <header class="top">
    <h1>{t("inboxTitle")}</h1>
    <div class="row">
      {#if connected && user}
        <span class="muted">{user.displayName} · {user.role}</span>
        <button onclick={signOut}>{t("signOut")}</button>
      {/if}
      <button onclick={() => setLang(lang.current === "ar" ? "en" : "ar")}>
        {lang.current === "ar" ? "English" : "العربية"}
      </button>
    </div>
  </header>

  {#if canRecover && !selected}
    <div class="tabs">
      <button class:active={!recoveryOpen} onclick={() => { recoveryOpen = false; void refresh().catch(onApiError); }}>{t("openTasks")}</button>
      <button data-testid="open-recovery" class:active={recoveryOpen} onclick={() => (recoveryOpen = true)}>{t("recoveryQueue")}</button>
    </div>
  {/if}

  {#if !connected}
    <form class="card" onsubmit={connect}>
      <label class="field">
        <span>{t("username")}</span>
        <input
          dir="ltr"
          autocomplete="username"
          required
          value={username}
          oninput={(e) => (username = e.currentTarget.value)}
        />
      </label>
      <label class="field">
        <span>{t("password")}</span>
        <input
          dir="ltr"
          type="password"
          autocomplete="current-password"
          required
          value={password}
          oninput={(e) => (password = e.currentTarget.value)}
        />
      </label>
      {#if connectError}<p class="error">{connectError}</p>{/if}
      <button class="primary" type="submit">{t("signIn")}</button>
    </form>
  {:else if recoveryOpen && canRecover}
    {#key token}<RecoveryPanel {token} onexpired={endSession} />{/key}
  {:else if !selected}
    <div class="card">
      <h2>{t("openTasks")}</h2>
      {#if tasks.length === 0}
        <p class="muted">{t("noTasks")}</p>
      {/if}
      {#each tasks as task (task.id)}
        <div class="task" data-testid="task-{task.caseReference}">
          <div class="grow">
            <strong dir="auto">{task.label}</strong>
            <span class="muted" dir="ltr"> · {task.caseReference}</span>
            <div class="muted" dir="auto">{task.prompt}</div>
            {#if task.assignee}
              <div class="muted">{t("claimedBy")}: {task.assignee}</div>
            {/if}
          </div>
          <div class="row">
            {#if task.status === "open"}
              <button onclick={() => claim(task)}>{t("claim")}</button>
            {/if}
            <button class="primary" onclick={() => open(task)}>{t("view")}</button>
          </div>
        </div>
      {/each}
    </div>
  {:else}
    <div class="card">
      <div class="row">
        <button onclick={back}>← {t("back")}</button>
        <h2 class="grow" dir="auto" style="margin:0">
          {selected.label}
          <span class="muted" dir="ltr">· {selected.caseReference}</span>
        </h2>
        {#if caseView}
          <span class="status-pill {caseView.status}">{caseView.status}</span>
        {/if}
      </div>

      <p class="msg" dir="auto">{selected.prompt}</p>

      <h3>{t("submittedPayload")}</h3>
      <div class="msg" dir="auto">
        {#each Object.entries(payload) as [k, v] (k)}
          <div><strong>{k}</strong>: {String(v)}</div>
        {/each}
      </div>

      {#if documents.length}
        <h3>{t("documentsTitle")}</h3>
        <div class="row" data-testid="case-documents">
          {#each documents as doc (doc.id)}
            {#if doc.mime.startsWith("image/")}
              <a href={documentUrl(doc.id, token)} target="_blank" rel="noreferrer">
                <img
                  src={documentUrl(doc.id, token)}
                  alt={doc.filename}
                  style="max-width: 220px; max-height: 160px; border-radius: 0.5rem; border: 1px solid var(--line);"
                />
                <div class="muted" dir="auto">{doc.filename}</div>
              </a>
            {:else}
              <a href={documentUrl(doc.id, token)} target="_blank" rel="noreferrer">
                📄 {doc.filename} <span class="muted">({Math.round(doc.size / 1024)} KB)</span>
              </a>
            {/if}
          {/each}
        </div>
      {/if}

      <h3>{t("caseTrail")}</h3>
      <div class="trace">
        {#each steps as e (e.seq)}
          <div class="entry">
            <div class="kind">{e.kind}{e.nodeId ? ` · ${e.nodeId}` : ""}</div>
            <div dir="auto">
              {String(e.detail["detail"] ?? e.detail["decision"] ?? e.detail["error"] ?? e.detail["result"] ?? "")}
            </div>
            {#if agentOf(e)}
              {@const a = agentOf(e)!}
              <details class="agent">
                <summary>{t("agentExchange")} ({a.backend})</summary>
                <pre>» {a.prompt}

« {a.reply}</pre>
              </details>
            {/if}
          </div>
        {/each}
      </div>

      {#if decidedCase}
        <p>
          <strong>{t("decided")}</strong>
          {#if decidedCase.outcome}— {decidedCase.outcome}{/if}
        </p>
      {:else}
        <label class="field">
          <span>{t("decisionNote")}</span>
          <textarea
            rows="2"
            dir="auto"
            value={note}
            oninput={(e) => (note = e.currentTarget.value)}
          ></textarea>
        </label>
        {#if decideError}<p class="error">{decideError}</p>{/if}
        <div class="row">
          <button class="ok" disabled={deciding} onclick={() => decide("approve")}>
            {t("approve")}
          </button>
          <button class="bad" disabled={deciding} onclick={() => decide("reject")}>
            {t("reject")}
          </button>
        </div>
      {/if}
    </div>
  {/if}
</div>
