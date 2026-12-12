<script lang="ts">
  import { NODE_KINDS, type NodeKind } from "../types";
  import { kindIconPath } from "../kind-icon";

  let { onadd }: { onadd: (kind: NodeKind) => void } = $props();
  let expanded = $state(true);
  const hints: Record<NodeKind, string> = {
    channel: "Connect an app, service or flow",
    agent: "Ask AI to classify or draft",
    action: "Run internal logic",
    decision: "Branch based on conditions",
    timer: "Wait before continuing",
    group: "Organize related steps",
  };
</script>

<aside class="editor-panel shrink-0 overflow-auto border-r p-2 {expanded ? 'w-56' : 'w-16'}" aria-label="Step library">
  <div class="mb-2 flex h-11 items-center justify-between px-2">
    {#if expanded}<h2 class="text-sm font-semibold">Add step</h2>{/if}
    <button type="button" class="grid size-8 place-items-center rounded-lg text-zinc-400 hover:bg-white/10 hover:text-white"
      aria-expanded={expanded} aria-label={expanded ? "Collapse step library" : "Expand step library"}
      title={expanded ? "Collapse step library" : "Expand step library"} onclick={() => expanded = !expanded}>
      <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" aria-hidden="true">
        <rect x="3" y="4" width="18" height="16" rx="3"/><path d="M10 4v16"/>
      </svg>
    </button>
  </div>
  {#each NODE_KINDS as meta (meta.kind)}
    <button type="button" data-flow-kind={meta.kind} onclick={() => onadd(meta.kind)}
      class="palette-item flex w-full items-center gap-2.5 text-left text-sm"
      aria-label={'Add ' + meta.label} title={meta.label + ': ' + meta.blurb}>
      <span class="step-icon grid size-8 shrink-0 place-items-center rounded-lg">
        <svg viewBox="0 0 24 24" class="size-[18px]" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          {@html kindIconPath[meta.kind]}
        </svg>
      </span>
      {#if expanded}
        <span>
          <span class="block font-medium">{meta.label}</span>
          <span class="block text-[11px] leading-4 text-zinc-400">{hints[meta.kind]}</span>
        </span>
      {/if}
    </button>
  {/each}
</aside>

<style>
  .step-icon { color: #c4b5fd; background: color-mix(in srgb, currentColor 12%, transparent); }
  [data-flow-kind="channel"] .step-icon { color: #fcd079; }
  [data-flow-kind="agent"] .step-icon { color: #67e8f9; }
  [data-flow-kind="action"] .step-icon { color: #cbd5e1; }
  [data-flow-kind="timer"] .step-icon { color: #99e3c3; }
  [data-flow-kind="group"] .step-icon { color: #a5b4fc; }
</style>
