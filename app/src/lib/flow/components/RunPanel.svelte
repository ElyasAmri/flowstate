<script lang="ts">
  import { onMount } from "svelte";
  import type { ChannelRegistry, FlowDefinition } from "../types";
  import { entryPayloadFields } from "../types";
  import { tryInvoke } from "../tauri";
  import { demoMode } from "../demo-mode";
  import { draftDecisionLetter, residenceCertificateRunnable } from "../fixtures";
  import {
    FlowRun,
    type Executors,
    type RunContext,
    type Value,
  } from "../run/run.svelte";

  interface Props {
    /** The flow to run (the editor's current in-memory flow). */
    flow: FlowDefinition;
    /** The channel registry, for resolving the entry node's payload contract. */
    channels: ChannelRegistry;
    /** The inbound channel node the consumer submits to (the flow's entry door). */
    entryNodeId: string;
    /** Reports active node/edge ids for diagram highlights during a live run. */
    onactive?: (nodeId: string | null, edgeId: string | null) => void;
    /** Fires once when a run reaches a successful terminal state, with the entry
     *  door id (the loop demo uses it to grow the main flow on completion). */
    oncomplete?: (entryNodeId: string) => void;
    onclose: () => void;
  }

  let { flow, channels, entryNodeId, onactive, oncomplete, onclose }: Props = $props();

  // The entry node and its channel. A flow is triggered by submitting a payload
  // across an inbound channel node -- there is no global Run button. The panel is
  // remounted per submission target ({#key}), so capturing these once is fine.
  // svelte-ignore state_referenced_locally
  const entryNode = flow.nodes.find((n) => n.id === entryNodeId);
  // svelte-ignore state_referenced_locally
  const channel = entryNode?.channelId ? channels[entryNode.channelId] : undefined;

  // The payload fields the consumer submits: the channel's inbound (`returns`)
  // message contract. Each field becomes a flow variable of the same name
  // when the consumer submits.
  const payloadFields = channel ? entryPayloadFields(channel) : [];

  // Editable payload. Pre-filled from each field's `default` (handy for demos);
  // the consumer can edit before submitting across the inbound channel.
  // svelte-ignore state_referenced_locally
  let values = $state<Record<string, string>>(
    Object.fromEntries(payloadFields.map((f) => [f.name, f.default ?? ""])),
  );

  let run = $state<FlowRun | null>(null);
  let starting = $state(false);
  const runBusy = $derived(starting || run?.status === "running" || run?.status === "awaiting" || run?.status === "waiting");
  let startError = $state<string | null>(null);
  let backends = $state<{ name: string; model: string }[]>([]);
  let backend = $state("fanar");
  let backendError = $state<string | null>(null);
  let loadingBackends = $state(true);

  async function loadBackends() {
    loadingBackends = true;
    backendError = null;
    try {
      const dir = await tryInvoke<string>("project_dir");
      if (dir === null) return;
      backends = await tryInvoke<typeof backends>("list_agent_backends", { dir }) ?? [];
      if (!backends.some((b) => b.name === backend)) backend = backends[0]?.name ?? "";
      if (!backends.length) backendError = "No OpenAI-compatible agent backends in .maestro/backends.json.";
    } catch (e) {
      backendError = String(e);
    } finally {
      loadingBackends = false;
    }
  }
  onMount(() => { void loadBackends(); });

  // Report the run's current/edge ids to the parent so FlowCanvas can highlight
  // them on the diagram.
  $effect(() => {
    onactive?.(run?.currentId ?? null, run?.activeEdgeId ?? null);
  });

  // Fire oncomplete exactly once when this run finishes successfully.
  let completed = false;
  $effect(() => {
    if (run?.status === "done" && !completed) {
      completed = true;
      oncomplete?.(entryNodeId);
    }
  });

  /** Wire the runner's side effects to the Tauri backend. Off-Tauri there is
   *  no backend: demo mode substitutes canned replies (so the worked example
   *  runs in a plain browser); otherwise the step fails honestly. */
  async function executors(selectedBackend: string): Promise<Executors> {
    const dir = await tryInvoke<string>("project_dir");
    if (dir === null) {
      if (!demoMode) {
        const unavailable = (what: string) => async () => {
          throw new Error(`${what} requires the desktop shell (no backend available)`);
        };
        return {
          runShell: unavailable("a shell action"),
          runAgent: unavailable("an agent step"),
        };
      }
      return {
        runShell: async () => ({ exit: 0, text: "(dev: shell stub)" }),
        runAgent: async (p) => {
          if (p.includes("Mine") || p.includes("event log"))
            return "Routine spine: create -> notify -> pay; appeals fork out.\nVERDICT: mined";
          if (p.includes("draft a Flowstate"))
            return '{"id":"fine-management-routine","nodes":["spine","agent","gate"]}';
          if (p.includes("propose a concrete flow update") || p.includes("VERDICT: material"))
            return "Add a pre-appeal check on article 7 (38% appeal rate).\nVERDICT: material";
          if (p.includes("P.O. Box") || p.includes("ambiguous"))
            return "Reasoning...\nThe provided proof has an unclear date and uses a P.O. Box address.\nVERDICT: ambiguous";
          if (p.includes("utility bill"))
            return "Reasoning...\nThe utility bill matches the applicant's name and listed Doha address.\nVERDICT: sufficient";
          return "Reasoning...\nVERDICT: sufficient";
        },
      };
    }
    return {
      runShell: async (command) =>
        (await tryInvoke<{ exit: number; text: string }>("run_shell", { dir, command })) ?? {
          exit: -1,
          text: "shell unavailable",
        },
      runAgent: async (prompt, _agentRef, image, backend) => {
        if (!backend && !selectedBackend) throw new Error("Select an agent backend before running agent steps.");
        const text = await tryInvoke<string>("run_agent", { dir, prompt, image, backend: backend || selectedBackend });
        if (text === null) throw new Error("Agent backend unavailable");
        return text;
      },
    };
  }

  /** The submitted payload as a name -> value map seeding the run's variables. */
  function payload(): Record<string, Value> {
    const out: Record<string, Value> = {};
    for (const f of payloadFields) out[f.name] = values[f.name] ?? "";
    return out;
  }

  /** Build the run context that resolves nested-flow channels. Pre-loads every
   *  flow referenced by a `{ kind: "flow" }` channel in this flow (the backend
   *  read is async, but the runner resolves synchronously), so a channel node
   *  bound to another flow runs that sub-flow inline. */
  async function runContext(): Promise<RunContext> {
    const dir = await tryInvoke<string>("project_dir");
    const flows = new Map<string, FlowDefinition>();
    if (demoMode) {
      // Bundled fixtures are always resolvable (covers dev / off-Tauri).
      flows.set(residenceCertificateRunnable.id, residenceCertificateRunnable);
      flows.set(draftDecisionLetter.id, draftDecisionLetter);
    }
    for (const node of flow.nodes) {
      const ch = node.channelId ? channels[node.channelId] : undefined;
      if (!ch || ch.binding.kind !== "flow") continue;
      const id = ch.binding.flowId;
      if (flows.has(id) || dir === null) continue;
      const sub = await tryInvoke<FlowDefinition>("read_flow", { dir, name: id });
      if (sub) flows.set(id, sub);
    }
    return {
      channels,
      resolveFlow: (id) => flows.get(id) ?? null,
    };
  }

  /** Read a chosen file into the named payload field as a base64 data URL, so a
   *  `file`-typed field (e.g. a receipt image) reaches the flow as the base64 an
   *  agent node's `imageVar` expects. Images are downscaled to <=1280px first: a
   *  full-res phone photo (~1MB) pushes the Fanar vision model past its gateway
   *  timeout (~34s -> 504), while a 1280px copy returns in a few seconds with the
   *  same extraction quality. Non-images (e.g. PDF) pass through unchanged. */
  function readFileField(name: string, e: Event): void {
    const input = e.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      const dataUrl = String(reader.result ?? "");
      if (!file.type.startsWith("image/")) {
        values[name] = dataUrl; // PDFs etc.: no canvas downscale
        return;
      }
      const img = new Image();
      img.onload = () => {
        const max = 1280;
        const scale = Math.min(1, max / Math.max(img.width, img.height));
        const w = Math.round(img.width * scale);
        const h = Math.round(img.height * scale);
        const canvas = document.createElement("canvas");
        canvas.width = w;
        canvas.height = h;
        const ctx = canvas.getContext("2d");
        if (!ctx) {
          values[name] = dataUrl;
          return;
        }
        ctx.drawImage(img, 0, 0, w, h);
        values[name] = canvas.toDataURL("image/jpeg", 0.85);
      };
      img.onerror = () => (values[name] = dataUrl); // fall back to the raw file
      img.src = dataUrl;
    };
    reader.readAsDataURL(file);
  }

  /** Static Tailwind classes for the verdict banner, by verdict family. */
  function verdictClasses(v: string): string {
    if (v.startsWith("APPROVED"))
      return "border-emerald-300 bg-emerald-50 text-emerald-800 dark:border-emerald-900 dark:bg-emerald-950/40 dark:text-emerald-200";
    if (v.startsWith("REJECTED"))
      return "border-rose-300 bg-rose-50 text-rose-800 dark:border-rose-900 dark:bg-rose-950/40 dark:text-rose-200";
    if (v.startsWith("ESCALATE"))
      return "border-amber-300 bg-amber-50 text-amber-900 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200";
    return "border-black/10 bg-zinc-50 text-zinc-700 dark:border-white/10 dark:bg-zinc-800 dark:text-zinc-200";
  }

  async function submit() {
    if (!entryNode || runBusy) return;
    starting = true;
    startError = null;
    completed = false;
    try {
      const r = new FlowRun(
        structuredClone(flow),
        await executors(backend),
        await runContext(),
      );
      run = r;
      await r.start(entryNode.id, payload());
    } catch (e) {
      startError = String(e);
    } finally {
      starting = false;
    }
  }

  const statusLabel: Record<string, string> = {
    idle: "Ready",
    running: "Running…",
    awaiting: "Waiting for you",
    waiting: "Waiting (timer)",
    done: "Done",
    error: "Error",
  };

  // Timer nodes park the run; in the studio simulation the wait is not real
  // (the runtime service waits the actual duration). Resume after one step
  // delay so the pause is visible on the canvas, then move on.
  $effect(() => {
    if (run?.status !== "waiting") return;
    const r = run;
    const t = setTimeout(() => void r.resumeTimer(), Math.max(r.stepDelay, 300));
    return () => clearTimeout(t);
  });

  /** True while the run is in-flight and we can hide the expanded panel. */
  const liveRunning = $derived(
    run !== null &&
      (run.status === "running" ||
        run.status === "waiting" ||
        run.status === "done" ||
        run.status === "error"),
  );

  /** Collapse to the mini-bar on demand. The panel is a side drawer, so the
   *  diagram stays visible during a run without collapsing. */
  let collapsed = $state(false);
</script>

{#if run && collapsed}
  <!-- Mini floating bar at the bottom while the run animates on the diagram -->
  <div
    class="pointer-events-none fixed bottom-4 left-1/2 z-50 -translate-x-1/2"
    role="status"
    data-testid="run-bar"
  >
    <div class="flex items-center gap-3 rounded-full border border-black/10 bg-white px-4 py-2 shadow-lg dark:border-white/10 dark:bg-zinc-800">
      {#if run.status === "running"}
        <span class="h-2 w-2 animate-pulse rounded-full bg-emerald-500"></span>
        <span class="text-sm text-zinc-600 dark:text-zinc-300">Running…</span>
      {:else if run.status === "done"}
        <span class="h-2 w-2 rounded-full bg-emerald-500"></span>
        <span class="text-sm font-medium text-emerald-700 dark:text-emerald-300">
          Outcome: {run.vars.outcome || "done"}
        </span>
      {:else if run.status === "error"}
        <span class="h-2 w-2 rounded-full bg-rose-500"></span>
        <span class="text-sm text-rose-600 dark:text-rose-300">Error</span>
      {/if}
      <button
        type="button"
        class="pointer-events-auto rounded px-2 py-1 text-xs text-zinc-500 hover:bg-black/5 dark:hover:bg-white/10"
        onclick={() => (collapsed = false)}>Show details</button
      >
      <button
        type="button"
        class="pointer-events-auto rounded px-2 py-1 text-xs text-zinc-500 hover:bg-black/5 dark:hover:bg-white/10"
        onclick={onclose}>Close</button
      >
    </div>
  </div>
{:else}
  <!-- Side drawer: anchored right so the diagram stays visible (and the camera
       can pan/zoom to the active node) during a run. The wrapper ignores pointer
       events so the canvas behind it stays interactive; only the panel catches them. -->
  <div
    class="pointer-events-none fixed inset-y-0 right-0 z-40 flex items-stretch p-4"
    role="dialog"
    data-testid="run-panel"
  >
    <div
      class="pointer-events-auto flex h-full w-[400px] max-w-[92vw] flex-col overflow-hidden rounded-xl border border-black/10 bg-white shadow-2xl dark:border-white/10 dark:bg-zinc-900"
    >
      <header class="flex items-center justify-between border-b border-black/10 px-4 py-3 dark:border-white/10">
        <div>
          <h2 class="text-sm font-semibold" data-testid="submit-title">
            Submit to {channel?.title ?? entryNode?.label ?? "channel"}
          </h2>
          <p class="text-[11px] text-zinc-500">
            Submitting a query across this inbound channel triggers the flow.
          </p>
        </div>
        <div class="flex items-center gap-2">
          {#if run}
            <span
              class="rounded-full px-2 py-0.5 text-[11px] font-medium {run.status === 'error'
                ? 'bg-rose-100 text-rose-700 dark:bg-rose-950/50 dark:text-rose-300'
                : run.status === 'done'
                  ? 'bg-emerald-100 text-emerald-700 dark:bg-emerald-950/50 dark:text-emerald-300'
                  : 'bg-amber-100 text-amber-700 dark:bg-amber-950/50 dark:text-amber-300'}"
              data-testid="run-status">{statusLabel[run.status] ?? run.status}</span
            >
          {/if}
          <button
            type="button"
            class="rounded px-2 py-1 text-xs hover:bg-black/5 dark:hover:bg-white/10"
            onclick={onclose}>Close</button
          >
        </div>
      </header>

      <div class="min-h-0 flex-1 space-y-4 overflow-auto p-4">
        <!-- The payload the consumer submits across the inbound channel -->
        <section class="space-y-2">
          <h3 class="text-xs font-semibold uppercase tracking-wide text-zinc-500">Payload</h3>
          {#if !entryNode || !channel}
            <p class="text-xs text-rose-500">
              This node is not bound to an inbound channel, so it cannot be submitted to.
            </p>
          {:else if payloadFields.length}
            {#each payloadFields as f (f.name)}
              <label class="block space-y-0.5 text-sm">
                <span class="font-mono text-[11px] text-zinc-500">
                  {f.name}<span class="text-zinc-400"> · {f.type}</span>
                </span>
                {#if f.type === "file"}
                  <input
                    type="file"
                    accept="image/*,application/pdf"
                    class="w-full rounded-md border border-black/10 bg-transparent px-2 py-1 text-sm file:mr-2 file:rounded file:border-0 file:bg-zinc-100 file:px-2 file:py-0.5 file:text-xs dark:border-white/10 dark:file:bg-zinc-700"
                    onchange={(e) => readFileField(f.name, e)}
                  />
                  {#if values[f.name]}
                    <span class="text-[11px] text-emerald-600 dark:text-emerald-400"
                      >loaded / {Math.round((values[f.name].length * 3) / 4 / 1024)} KB</span
                    >
                  {/if}
                {:else}
                  <input
                    class="w-full rounded-md border border-black/10 bg-transparent px-2 py-1 text-sm dark:border-white/10"
                    value={values[f.name]}
                    oninput={(e) => (values[f.name] = e.currentTarget.value)}
                  />
                {/if}
              </label>
            {/each}
          {:else}
            <p class="text-xs text-zinc-400">
              This channel declares no inbound fields; submitting sends an empty payload.
            </p>
          {/if}
          {#if backends.length}
            <label class="block space-y-1 text-sm">
              <span class="text-xs text-zinc-500">Agent backend for this desktop run</span>
              <select class="w-full rounded-md border border-black/10 bg-transparent px-2 py-1 dark:border-white/10" data-testid="run-backend" bind:value={backend} disabled={runBusy}>
                {#each backends as b (b.name)}
                  <option value={b.name}>{b.name} &middot; {b.model}</option>
                {/each}
              </select>
              <span class="block text-[11px] text-zinc-500">Applies to all agent steps, including nested flows. Does not change deployed flows.</span>
            </label>
          {/if}
          {#if backendError}
            <p role="alert" class="text-xs text-rose-500">{backendError}</p>
            <button type="button" class="text-xs underline" disabled={loadingBackends || runBusy} onclick={loadBackends}>Reload backends</button>
          {/if}
          {#if startError}
            <p role="alert" class="text-xs text-rose-500" data-testid="run-start-error">Could not start run: {startError}</p>
          {/if}
          <button
            type="button"
            class="rounded bg-emerald-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-emerald-700 disabled:opacity-50"
            data-testid="run-start"
            disabled={loadingBackends || runBusy || !entryNode || !channel}
            onclick={submit}>{run ? "Submit again" : "Submit ▸"}</button
          >
        </section>

        <!-- The human-escalation inbox: shown only while the run waits on a person -->
        {#if run && run.status === "awaiting" && run.pending}
          <section
            class="space-y-2 rounded-lg border border-amber-300 bg-amber-50 p-3 dark:border-amber-900 dark:bg-amber-950/30"
            data-testid="approval"
          >
            <h3 class="text-xs font-semibold uppercase tracking-wide text-amber-700 dark:text-amber-300">
              Escalated — {run.pending.label}
            </h3>
            <p class="whitespace-pre-wrap text-sm text-amber-900 dark:text-amber-100">{run.pending.prompt}</p>
            <div class="flex gap-2">
              <button
                type="button"
                class="rounded bg-emerald-600 px-3 py-1 text-xs font-medium text-white hover:bg-emerald-700"
                data-testid="approve"
                onclick={() => run?.resolve("approve")}>Approve</button
              >
              <button
                type="button"
                class="rounded bg-rose-600 px-3 py-1 text-xs font-medium text-white hover:bg-rose-700"
                data-testid="reject"
                onclick={() => run?.resolve("reject")}>Reject</button
              >
            </div>
          </section>
        {/if}

        <!-- What Fanar Oryx extracted from the receipt -->
        {#if run && (run.vars.merchant || run.vars.total !== undefined)}
          <section
            class="space-y-1 rounded-lg border border-black/10 bg-zinc-50 p-3 text-sm dark:border-white/10 dark:bg-zinc-800/50"
            data-testid="extracted"
          >
            <h3 class="text-xs font-semibold uppercase tracking-wide text-zinc-500">Extracted by Fanar Oryx</h3>
            <div class="grid grid-cols-2 gap-x-4 gap-y-0.5" dir="auto">
              {#if run.vars.merchant}<div><span class="text-zinc-400">merchant</span> {run.vars.merchant}</div>{/if}
              {#if run.vars.date}<div><span class="text-zinc-400">date</span> {run.vars.date}</div>{/if}
              {#if run.vars.total !== undefined}<div><span class="text-zinc-400">total</span> {run.vars.total} {run.vars.currency ?? ""}</div>{/if}
              {#if run.vars.confidence !== undefined}<div><span class="text-zinc-400">confidence</span> {run.vars.confidence}</div>{/if}
            </div>
          </section>
        {/if}

        <!-- The deterministic policy verdict -->
        {#if run && run.verdict}
          <section class="rounded-lg border p-3 {verdictClasses(run.verdict)}" data-testid="verdict">
            <span class="text-xs font-semibold uppercase tracking-wide opacity-70">Verdict</span>
            <div class="font-mono text-sm font-semibold">{run.verdict}</div>
          </section>
        {/if}

        <!-- Final outcome -->
        {#if run && run.status === "done"}
          <section class="space-y-1 rounded-lg border border-emerald-200 bg-emerald-50 p-3 dark:border-emerald-900 dark:bg-emerald-950/30">
            <h3 class="text-xs font-semibold uppercase tracking-wide text-emerald-700 dark:text-emerald-300">
              Outcome: {run.vars.outcome || "(none)"}
            </h3>
            {#if run.result && !run.result.trimStart().startsWith("{") && !run.result.trimStart().startsWith("```")}
              <p class="whitespace-pre-wrap text-sm text-emerald-900 dark:text-emerald-100" dir="auto">{run.result}</p>
            {/if}
          </section>
        {/if}

        {#if run && run.status === "error"}
          <p class="rounded-lg border border-rose-200 bg-rose-50 p-3 text-sm text-rose-800 dark:border-rose-900 dark:bg-rose-950/30 dark:text-rose-200">
            {run.error}
          </p>
        {/if}

        <!-- Step-by-step trace -->
        {#if run && run.trace.length}
          <section class="space-y-1">
            <h3 class="text-xs font-semibold uppercase tracking-wide text-zinc-500">Trace</h3>
            <ol class="space-y-1 text-sm">
              {#each run.trace as step, i (i)}
                <li class="flex items-start gap-2">
                  <span class="mt-0.5 w-5 shrink-0 text-right font-mono text-[11px] text-zinc-400">{i + 1}</span>
                  <span class="min-w-0">
                    <span class="font-medium">{step.label}</span>
                    <span class="text-[11px] text-zinc-400"> · {step.kind}</span>
                    <span class="block truncate text-[12px] text-zinc-500" dir="auto">{step.detail}</span>
                  </span>
                </li>
              {/each}
            </ol>
          </section>
        {/if}
      </div>
    </div>
  </div>
{/if}
