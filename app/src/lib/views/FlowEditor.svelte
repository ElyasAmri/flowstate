<script lang="ts">
  import { onMount, onDestroy, untrack } from "svelte";
  import { FlowEditor, slugifyFlowName, type SaveState } from "../flow/editor.svelte";
  import {
    blankFlow,
    draftDecisionLetter,
    exampleChannels,
    loopDemo,
    loopDemoSpine,
    loopDemoUpdate,
    residenceCertificateRunnable,
  } from "../flow/fixtures";
  import { loadRegistry, toRegistry } from "../flow/channels";
  import { demoMode } from "../flow/demo-mode";
  import type { FlowNode, NodeKind } from "../flow/types";
  import { isEntryChannel } from "../flow/types";
  import type { BoundingBox } from "../flow/viewport.svelte";
  import FlowCanvas from "../flow/components/FlowCanvas.svelte";
  import NodePalette from "../flow/components/NodePalette.svelte";
  import NodeInspector from "../flow/components/NodeInspector.svelte";
  import RunPanel from "../flow/components/RunPanel.svelte";
  import DeployPanel from "../flow/components/DeployPanel.svelte";
  // Self-import so a nested-flow window can host another editor (the modern
  // replacement for the deprecated `<svelte:self>`).
  import Self from "./FlowEditor.svelte";

  interface Props {
    /** Which flow to open (a bare flow id from the selector). */
    flowId: string;
    /** Return to the flow selector. */
    onback: () => void;
  }

  let { flowId, onback }: Props = $props();

  // Seed the editor with the right template for this id, then try to replace it
  // with the saved copy from the backend library. The fixture id seeds the
  // worked example; any other id seeds a blank flow. Structured-clone so editing
  // never mutates the shared fixture module. `flowId` is captured once: App.svelte
  // wraps this view in {#key route.id}, so a different flow remounts it fresh.
  // svelte-ignore state_referenced_locally
  const initialId = flowId;
  const bundled = [loopDemo, residenceCertificateRunnable, draftDecisionLetter];
  const fixture = demoMode ? bundled.find((f) => f.id === initialId) : undefined;
  const seed = fixture ? structuredClone(fixture) : blankFlow(initialId);
  const editor = new FlowEditor(seed);

  let ready = $state(false);
  let setupError = $state<string | null>(null);
  async function initialize() {
    ready = false;
    setupError = null;
    try {
      await editor.load(initialId);
      if (editor.loadError) return;
      const registry = await loadRegistry();
      editor.setChannels(
        Object.keys(registry).length || !demoMode
          ? registry
          : toRegistry(exampleChannels),
      );
      ready = true;
    } catch (e) {
      setupError = String(e);
    }
  }

  onMount(() => {
    void initialize();
    window.addEventListener("keydown", handleKeydown);
    return () => window.removeEventListener("keydown", handleKeydown);
  });

  onDestroy(() => {
    clearTimeout(saveTimer);
    if (ready) void editor.save();
  });

  /** True when the keystroke targets a text field (let the browser handle it). */
  function isTyping(target: EventTarget | null): boolean {
    const el = target as HTMLElement | null;
    if (!el) return false;
    const tag = el.tagName;
    return (
      tag === "INPUT" ||
      tag === "TEXTAREA" ||
      tag === "SELECT" ||
      el.isContentEditable
    );
  }

  // Ctrl/Cmd+Z = undo; Ctrl/Cmd+Shift+Z and Ctrl/Cmd+Y = redo. Ignored while
  // typing in a field so the browser's own text undo still works there.
  function handleKeydown(e: KeyboardEvent) {
    if (!(e.ctrlKey || e.metaKey) || e.altKey || !ready) return;
    const key = e.key.toLowerCase();
    if (key === "s") {
      e.preventDefault();
      clearTimeout(saveTimer);
      void persistAndCompile();
      return;
    }
    if (isTyping(e.target)) return;
    if (key === "z" && !e.shiftKey) {
      if (editor.undo()) e.preventDefault();
    } else if ((key === "z" && e.shiftKey) || key === "y") {
      if (editor.redo()) e.preventDefault();
    }
  }

  // Compile-to-maestro errors. Only surfaced as a dismissable bar when compiling
  // fails; a successful auto-compile clears it silently.
  let compileResult = $state<{ lines: string[] } | null>(null);

  // Save before compiling; failed writes remain visible and retryable.
  async function persistAndCompile() {
    if (!ready || !(await editor.save())) return;
    try {
      const r = await editor.compileToMaestro();
      compileResult = r.ok || r.errors.some((e) => e.includes("Not running under Tauri"))
        ? null : { lines: r.errors };
    } catch (e) {
      compileResult = { lines: [String(e)] };
    }
  }

  let saveTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    JSON.stringify(editor.flow);
    if (!ready) return;
    if (!untrack(() => editor.isDirty())) return;
    saveTimer = setTimeout(() => void persistAndCompile(), 400);
    return () => clearTimeout(saveTimer);
  });

  async function handleBack() {
    clearTimeout(saveTimer);
    if (!ready || await editor.save()) onback();
  }

  // Human-readable save indicator.
  const saveLabel: Record<SaveState, string> = {
    idle: "Unsaved changes",
    saving: "Saving…",
    saved: "Saved",
    error: "Save failed",
  };

  let canvas: ReturnType<typeof FlowCanvas>;

  function handleAdd(kind: NodeKind) {
    void canvas.addStep(kind);
  }

  // Double-clicking an inbound channel node ("door") on the canvas triggers a
  // run. A flow can have several doors. `submitTarget` holds the chosen entry
  // node id while its submission panel is open.
  let submitTarget = $state<string | null>(null);

  // Live-run diagram highlights: while a run is active, FlowCanvas shows the
  // current node and edge so the user can follow the execution visually.
  let activeNodeId = $state<string | null>(null);
  let activeEdgeId = $state<string | null>(null);
  // The world box to frame before a completed run adds its sub-flow (loop demo),
  // so the new nodes appear against a settled scene rather than during the pan.
  let fitBox = $state<BoundingBox | null>(null);

  function handleRunActive(nodeId: string | null, edgeId: string | null) {
    activeNodeId = nodeId;
    activeEdgeId = edgeId;
  }

  function handleRunClose() {
    activeNodeId = null;
    activeEdgeId = null;
    fitBox = null;
    submitTarget = null;
  }

  /** World bounding box of `nodes` (approx node size), for framing. */
  function boxOf(nodes: FlowNode[]): BoundingBox {
    let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
    for (const n of nodes) {
      if (n.position.y < -5000) continue; // skip off-canvas sentinels
      minX = Math.min(minX, n.position.x);
      minY = Math.min(minY, n.position.y);
      maxX = Math.max(maxX, n.position.x + 300);
      maxY = Math.max(maxY, n.position.y + 96);
    }
    return { minX, minY, maxX, maxY };
  }

  // Loop-demo only: a completed meta-flow run grows the main flow on the canvas,
  // so the causal loop is visible -- the init flow drafts the routine procedure
  // into existence, and the periodic-update flow adds a step to it.
  function handleRunComplete(entryId: string) {
    if (editor.flow.id !== "loop-demo") return;
    // Settle the camera on the final framing first, then add the sub-flow a beat
    // later, so the audience sees it appear against a static scene (not mid-pan).
    if (entryId === "svc-mining") {
      fitBox = boxOf([...editor.flow.nodes, ...loopDemoSpine.nodes]);
      setTimeout(() => {
        editor.addSubgraph(loopDemoSpine.nodes, loopDemoSpine.edges);
        editor.select("n-input");
      }, 1200);
    } else if (entryId === "svc-exceptions") {
      fitBox = boxOf([...editor.flow.nodes, ...loopDemoUpdate.nodes]);
      setTimeout(() => {
        editor.addSubgraph(loopDemoUpdate.nodes, loopDemoUpdate.edges);
        editor.select("n-fasttrack");
      }, 1200);
    }
  }

  function openSubmit(nodeId: string) {
    submitTarget = nodeId;
  }

  // Double-clicking an entry "door" opens its submission modal. Double-clicking
  // a channel node bound to another flow opens that nested flow in its own
  // window (layered over this editor). Any other node double-click is a no-op.
  function handleNodeActivate(node: FlowNode) {
    const ch = node.channelId ? editor.channels[node.channelId] : undefined;
    if (ch?.binding.kind === "flow") {
      openNested(ch.binding.flowId);
      return;
    }
    if (isEntryChannel(node, editor.channels, editor.flow.edges)) openSubmit(node.id);
  }

  // The nested flow currently opened in its own window (layered over this
  // editor), or null when none. A nested editor can itself open further nests,
  // so this supports arbitrary drill-in depth.
  let openNestedId = $state<string | null>(null);
  /** Whether the deploy-to-server drawer is open. */
  let deployOpen = $state(false);
  function openNested(flowId: string) {
    openNestedId = flowId;
  }
  function closeNested() {
    openNestedId = null;
  }

  // Dev-only probe: expose the node-activate handler so automated UI checks can
  // drive a node double-click reliably (synthetic pointer gestures don't trigger
  // canvas selection). Stripped from production builds.
  $effect(() => {
    if (import.meta.env.DEV) {
      (window as unknown as Record<string, unknown>).__activateNode = (id: string) => {
        const n = editor.flow.nodes.find((x) => x.id === id);
        if (n) handleNodeActivate(n);
      };
      (window as unknown as Record<string, unknown>).__selectNode = (id: string) => {
        editor.select(id);
      };
    }
  });

  // Inline rename of the flow (title + file name). `renaming` holds the draft
  // title while the input is open; committing slugs it to the file name too.
  let renaming = $state<string | null>(null);
  let renameError = $state<string | null>(null);

  function startRename() {
    renameError = null;
    renaming = editor.flow.title;
  }

  async function commitRename() {
    if (renaming === null) return;
    const draft = renaming;
    const r = await editor.rename(draft);
    if (r.ok) {
      renaming = null;
      renameError = null;
    } else {
      renameError = r.error;
    }
  }

  function cancelRename() {
    renaming = null;
    renameError = null;
  }

  function onRenameKey(e: KeyboardEvent) {
    if (e.key === "Enter") {
      e.preventDefault();
      void commitRename();
    } else if (e.key === "Escape") {
      e.preventDefault();
      cancelRename();
    }
  }
</script>

<div class="flex h-full flex-col">
  <header class="editor-toolbar flex items-center justify-between">
    <div class="flex items-center gap-2">
      <button
        type="button"
        class="self-center rounded px-2 py-1 text-xs text-zinc-600 hover:bg-black/5 dark:text-zinc-300 dark:hover:bg-white/10"
        title="Back to flows"
        aria-label="Back to flows"
        data-testid="back"
        onclick={handleBack}>←</button
      >
      {#if renaming !== null}
        <!-- svelte-ignore a11y_autofocus -->
        <input
          type="text"
          class="rounded border border-emerald-500 bg-transparent px-1.5 py-0.5 text-base font-semibold outline-none"
          autofocus
          data-testid="rename-input"
          bind:value={renaming}
          onkeydown={onRenameKey}
          onblur={commitRename}
        />
        <span class="text-xs text-zinc-400" data-testid="rename-slug">
          {slugifyFlowName(renaming) || "…"}.json
        </span>
        {#if renameError}
          <span class="text-xs text-rose-500" data-testid="rename-error">{renameError}</span>
        {/if}
      {:else}
        <h1 class="text-base font-semibold">{editor.flow.title}</h1>
        <button
          type="button"
          class="rounded px-1 py-0.5 text-xs text-zinc-500 hover:bg-black/5 dark:hover:bg-white/10"
          title="Rename flow (and its file name)"
          aria-label="Rename flow"
          data-testid="rename"
          disabled={!ready}
          onclick={startRename}>✎</button
        >
      {/if}
    </div>
    <div class="flex items-center gap-3">
      <div class="flex items-center gap-1">
        <button
          type="button"
          class="rounded px-2 py-1 text-xs text-zinc-600 enabled:hover:bg-black/5 disabled:opacity-40 dark:text-zinc-300 dark:enabled:hover:bg-white/10"
          title="Undo (Ctrl+Z)"
          aria-label="Undo"
          data-testid="undo"
          disabled={!ready || !editor.canUndo}
          onclick={() => editor.undo()}>↶ Undo</button
        >
        <button
          type="button"
          class="rounded px-2 py-1 text-xs text-zinc-600 enabled:hover:bg-black/5 disabled:opacity-40 dark:text-zinc-300 dark:enabled:hover:bg-white/10"
          title="Redo (Ctrl+Shift+Z)"
          aria-label="Redo"
          data-testid="redo"
          disabled={!ready || !editor.canRedo}
          onclick={() => editor.redo()}>↷ Redo</button
        >
      </div>
      {#if ready && saveLabel[editor.saveState]}
        <span
          role="status"
          class="text-xs {editor.saveState === 'error'
            ? 'text-rose-500'
            : 'text-zinc-400'}"
          data-testid="save-state">{saveLabel[editor.saveState]}</span
        >
      {/if}
      <span class="text-xs text-zinc-500" data-testid="flow-counts">
        {editor.flow.nodes.length} nodes · {editor.flow.edges.length} transitions
      </span>
      <button
        type="button"
        class="rounded-lg border border-black/10 px-2.5 py-1 text-xs font-medium hover:bg-black/5 dark:border-white/10 dark:hover:bg-white/10"
        title="Deploy this flow to a runtime server and publish a version"
        data-testid="deploy-open"
        disabled={!ready}
        onclick={() => (deployOpen = !deployOpen)}>Deploy</button
      >
    </div>
  </header>

  {#if editor.loadError || setupError}
    <div role="alert" class="border-b border-rose-200 bg-rose-50 px-4 py-3 text-sm text-rose-800 dark:bg-rose-950 dark:text-rose-200" data-testid="load-error">
      <p>Could not open this flow. Existing files have not been replaced.</p>
      <p class="font-mono text-xs">{editor.loadError ?? setupError}</p>
      <button type="button" class="mt-2 underline" onclick={initialize}>Retry loading</button>
    </div>
  {:else if !ready}
    <p role="status" class="px-4 py-3 text-sm text-zinc-500">Loading flow&hellip;</p>
  {/if}
  {#if editor.saveError}
    <div role="alert" class="border-b border-rose-200 bg-rose-50 px-4 py-2 text-sm text-rose-800 dark:bg-rose-950 dark:text-rose-200" data-testid="save-error">
      <p>Changes have not been saved: {editor.saveError}</p>
      <button type="button" class="underline" disabled={editor.saveState === "saving"} onclick={persistAndCompile}>Retry save</button>
    </div>
  {/if}

  {#if compileResult}
    <div
      class="flex items-start justify-between gap-3 border-b border-rose-200 bg-rose-50 px-4 py-2 text-xs text-rose-800 dark:border-rose-900 dark:bg-rose-950/40 dark:text-rose-200"
      data-testid="compile-result"
    >
      <div class="space-y-0.5">
        <p class="font-medium">Cannot compile yet</p>
        {#each compileResult.lines as line (line)}
          <p class="font-mono">{line}</p>
        {/each}
      </div>
      <button
        type="button"
        class="shrink-0 rounded px-1.5 py-0.5 hover:bg-black/5 dark:hover:bg-white/10"
        title="Dismiss"
        onclick={() => (compileResult = null)}>✕</button
      >
    </div>
  {/if}

  <div class="relative flex min-h-0 flex-1" inert={!ready}>
    <NodePalette onadd={handleAdd} />
    <div class="relative min-h-0 min-w-0 flex-1">
      <FlowCanvas bind:this={canvas} {editor} {activeNodeId} {activeEdgeId} {fitBox} onnodeactivate={handleNodeActivate} />
      {#if ready && !editor.flow.nodes.length}
        <div class="pointer-events-none absolute inset-0 grid place-items-center px-5 text-center">
          <div class="rounded-2xl border border-white/10 bg-zinc-900 p-7 shadow-xl">
            <h2 class="text-lg font-semibold">Start your flow</h2>
            <p class="mt-1 text-sm text-zinc-400">Choose a step on the left or start with a channel.</p>
            <button type="button" class="pointer-events-auto mt-5 rounded-lg bg-accent px-4 py-2 text-sm font-semibold text-zinc-950 hover:bg-indigo-200" onclick={() => handleAdd("channel")}>Add channel</button>
          </div>
        </div>
      {/if}
    </div>
    {#if editor.selectedNode}
      <NodeInspector {editor} onsubmit={openSubmit} onopenflow={openNested} />
    {/if}
    {#if deployOpen}
      <DeployPanel
        flow={editor.serialize()}
        channels={editor.channels}
        onclose={() => (deployOpen = false)}
      />
    {/if}
  </div>
</div>

{#if submitTarget}
  {#key submitTarget}
    <RunPanel
      flow={editor.serialize()}
      channels={editor.channels}
      entryNodeId={submitTarget}
      onactive={handleRunActive}
      oncomplete={handleRunComplete}
      onclose={handleRunClose}
    />
  {/key}
{/if}

{#if openNestedId}
  <!-- Nested flow window: a full-screen overlay hosting another editor for the
       referenced sub-flow. Keyed on the id so opening a different nest remounts
       it fresh; its own back button closes this layer (drilling back out). A
       nested editor can open further nests, so this stacks to any depth. -->
  {#key openNestedId}
    <div class="fixed inset-0 z-40 flex flex-col bg-white dark:bg-zinc-950" data-testid="nested-window">
      <div
        class="flex items-center gap-2 border-b border-purple-300 bg-purple-50 px-4 py-1.5 text-xs text-purple-700 dark:border-purple-900 dark:bg-purple-950/30 dark:text-purple-300"
      >
        <span class="font-medium">Nested flow</span>
        <span class="font-mono text-purple-600 dark:text-purple-400">{openNestedId}</span>
        <span class="text-purple-400">— opened from “{editor.flow.title}”</span>
        <button
          type="button"
          class="ml-auto rounded px-2 py-0.5 hover:bg-purple-100 dark:hover:bg-purple-900/40"
          data-testid="nested-close"
          onclick={closeNested}>Close ✕</button
        >
      </div>
      <div class="min-h-0 flex-1">
        <Self flowId={openNestedId} onback={closeNested} />
      </div>
    </div>
  {/key}
{/if}
