<script lang="ts">
  import {
    listDoors,
    submit,
    uploadFile,
    caseByReference,
    type Door,
    type CaseView,
  } from "../lib/api";
  import { t, lang, setLang } from "../lib/i18n.svelte";

  let tab = $state<"submit" | "track">("submit");
  let doors = $state<Door[] | null>(null);
  let loadError = $state("");
  let selectedIdx = $state(0);
  let values = $state<Record<string, string>>({});
  let files = $state<Record<string, File | null>>({});
  let contact = $state("");
  let submitting = $state(false);
  let submitError = $state("");
  let submitted = $state<CaseView | null>(null);

  let trackRef = $state("");
  let tracking = $state(false);
  let trackError = $state("");
  let tracked = $state<CaseView | null>(null);

  const door = $derived(doors?.[selectedIdx] ?? null);

  $effect(() => {
    void (async () => {
      try {
        doors = await listDoors();
        seedDefaults(doors[0]);
      } catch (e) {
        loadError = String(e);
      }
    })();
  });

  function seedDefaults(d: Door | undefined) {
    values = Object.fromEntries(
      (d?.fields ?? []).map((f) => [f.name, f.default ?? ""]),
    );
    files = {};
  }

  function selectDoor(i: number) {
    selectedIdx = i;
    seedDefaults(doors?.[i]);
  }

  async function doSubmit(e: SubmitEvent) {
    e.preventDefault();
    if (!door) return;
    submitting = true;
    submitError = "";
    try {
      // Documents first: each file field uploads its file, the payload
      // carries the filename (a readable flow variable), and the upload ids
      // travel as attachments bound to the case.
      const attachments: string[] = [];
      const payload: Record<string, string | number | boolean> = {};
      for (const f of door.fields) {
        if (f.type === "file") {
          const file = files[f.name];
          if (file) {
            const doc = await uploadFile(file);
            attachments.push(doc.id);
            payload[f.name] = file.name;
          } else {
            payload[f.name] = "";
          }
          continue;
        }
        const raw = values[f.name] ?? "";
        payload[f.name] =
          f.type === "number" && raw !== "" ? Number(raw) : raw;
      }
      submitted = await submit(
        door.flowId,
        door.doorId,
        payload,
        contact.trim(),
        attachments,
      );
    } catch (e) {
      submitError = String(e);
    } finally {
      submitting = false;
    }
  }

  async function doTrack(e: SubmitEvent) {
    e.preventDefault();
    tracking = true;
    trackError = "";
    tracked = null;
    try {
      tracked = await caseByReference(trackRef);
    } catch (e) {
      trackError = String(e);
    } finally {
      tracking = false;
    }
  }

  function trackSubmitted() {
    if (!submitted) return;
    trackRef = submitted.referenceNo;
    tab = "track";
    void doTrack(new SubmitEvent("submit"));
  }

  function statusKey(s: string) {
    return `status_${s}` as Parameters<typeof t>[0];
  }
  function outcomeKey(o: string) {
    return `outcome_${o}` as Parameters<typeof t>[0];
  }
</script>

<div class="shell">
  <header class="top">
    <h1>{t("appTitle")}</h1>
    <button
      onclick={() => setLang(lang.current === "ar" ? "en" : "ar")}
      aria-label="language"
    >
      {lang.current === "ar" ? "English" : "العربية"}
    </button>
  </header>

  <div class="tabs">
    <button class={tab === "submit" ? "active" : ""} onclick={() => (tab = "submit")}>
      {t("submitTab")}
    </button>
    <button class={tab === "track" ? "active" : ""} onclick={() => (tab = "track")}>
      {t("trackTab")}
    </button>
  </div>

  {#if tab === "submit"}
    {#if submitted}
      <div class="card">
        <h2>{t("submittedTitle")}</h2>
        <p>{t("keepReference")}</p>
        <div class="reference" data-testid="reference">{submitted.referenceNo}</div>
        <div class="row">
          <button class="primary" onclick={trackSubmitted}>{t("trackAnother")}</button>
          <button onclick={() => { submitted = null; seedDefaults(door ?? undefined); }}>
            {t("newApplication")}
          </button>
        </div>
      </div>
    {:else if doors === null}
      <div class="card muted">{loadError || t("loading")}</div>
    {:else if doors.length === 0}
      <div class="card muted">{t("noDoors")}</div>
    {:else}
      <form class="card" onsubmit={doSubmit}>
        {#if doors.length > 1}
          <label class="field">
            <span>{t("service")}</span>
            <select
              value={String(selectedIdx)}
              onchange={(e) => selectDoor(Number(e.currentTarget.value))}
            >
              {#each doors as d, i (d.flowId + d.doorId)}
                <option value={String(i)}>{d.flowTitle} — {d.doorLabel}</option>
              {/each}
            </select>
          </label>
        {:else}
          <h2>{door?.flowTitle}</h2>
        {/if}
        {#if door?.description}
          <p class="muted" dir="auto">{door.description}</p>
        {/if}

        {#each door?.fields ?? [] as f (f.name)}
          <label class="field">
            <span dir="auto">
              {f.description || f.name}
              {#if f.required}<em> ({t("required")})</em>{/if}
            </span>
            {#if f.type === "file"}
              <input
                type="file"
                accept="image/jpeg,image/png,image/webp,application/pdf"
                required={f.required}
                onchange={(e) => (files[f.name] = e.currentTarget.files?.[0] ?? null)}
              />
            {:else if f.type === "boolean"}
              <select
                value={values[f.name] ?? ""}
                onchange={(e) => (values[f.name] = e.currentTarget.value)}
              >
                <option value="true">✓</option>
                <option value="false">✗</option>
              </select>
            {:else}
              <input
                dir="auto"
                type={f.type === "number" ? "number" : f.type === "date" ? "date" : "text"}
                required={f.required}
                value={values[f.name] ?? ""}
                oninput={(e) => (values[f.name] = e.currentTarget.value)}
              />
            {/if}
          </label>
        {/each}

        <label class="field">
          <span>{t("contactLabel")}</span>
          <input
            dir="ltr"
            value={contact}
            oninput={(e) => (contact = e.currentTarget.value)}
          />
        </label>

        {#if submitError}<p class="error">{submitError}</p>{/if}
        <button class="primary" type="submit" disabled={submitting}>
          {submitting ? t("submitting") : t("submitBtn")}
        </button>
      </form>
    {/if}
  {:else}
    <form class="card" onsubmit={doTrack}>
      <label class="field">
        <span>{t("referenceLabel")}</span>
        <input
          dir="ltr"
          placeholder="FS-XXXXXXXX"
          required
          value={trackRef}
          oninput={(e) => (trackRef = e.currentTarget.value)}
        />
      </label>
      {#if trackError}<p class="error">{trackError}</p>{/if}
      <button class="primary" type="submit" disabled={tracking}>
        {tracking ? t("loading") : t("trackBtn")}
      </button>
    </form>

    {#if tracked}
      <div class="card" data-testid="tracked-case">
        <p>
          <span class="muted">{t("statusLabel")}: </span>
          <span class="status-pill {tracked.status}" data-testid="case-status">
            {t(statusKey(tracked.status))}
          </span>
        </p>
        {#if tracked.outcome}
          <p>
            <span class="muted">{t("outcomeLabel")}: </span>
            <strong data-testid="case-outcome">{t(outcomeKey(tracked.outcome))}</strong>
          </p>
        {/if}
        {#if tracked.result}
          <p class="muted">{t("messageLabel")}:</p>
          <div class="msg" dir="auto">{tracked.result}</div>
        {/if}
      </div>
    {/if}
  {/if}
</div>
