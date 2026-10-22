<script lang="ts">
  import { isTauri } from "@tauri-apps/api/core";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import Sidebar from "./lib/components/Sidebar.svelte";
  import FlowsList from "./lib/views/FlowsList.svelte";
  import FlowEditor from "./lib/views/FlowEditor.svelte";

  // Manual, state-driven routing: a typed Route union held in $state. The flow
  // selector is the default view; opening a flow threads its id into the editor
  // route. Top-level navigation is the in-app Sidebar; opening/closing a specific
  // flow is handled by the selector (onopen) and the editor's back button.
  type Route =
    | { name: "flows" }
    | { name: "flow"; id: string };

  const customTitlebar = isTauri() && navigator.userAgent.includes("Windows");
  let route = $state<Route>({ name: "flows" });

  // The sidebar's active item. The editor route belongs to the "flows" section.
  type NavName = "flows";
  const current = $derived<NavName>("flows");

  // The editor is a focused, full-screen mode (its own palette/canvas/inspector
  // 3-pane layout + back button); the sidebar is hidden there to give the canvas
  // maximum width.
  const showSidebar = $derived(route.name !== "flow");
</script>

<div class="window-shell">
  {#if customTitlebar}
    <div class="window-titlebar">
      <div class="window-drag-region" data-tauri-drag-region title="Drag to move window"></div>
      <div class="window-controls" aria-label="Window controls">
        <button aria-label="Minimize window" title="Minimize" onclick={() => void getCurrentWindow().minimize()}>
          <svg aria-hidden="true" width="12" height="12" viewBox="0 0 12 12" fill="none"><path d="M1 6h10" stroke="currentColor" /></svg>
        </button>
        <button aria-label="Maximize or restore window" title="Maximize or restore" onclick={() => void getCurrentWindow().toggleMaximize()}>
          <svg aria-hidden="true" width="12" height="12" viewBox="0 0 12 12" fill="none"><rect x="1.5" y="1.5" width="9" height="9" stroke="currentColor" /></svg>
        </button>
        <button class="window-close" aria-label="Close window" title="Close" onclick={() => void getCurrentWindow().close()}>
          <svg aria-hidden="true" width="12" height="12" viewBox="0 0 12 12" fill="none"><path d="m1 1 10 10M11 1 1 11" stroke="currentColor" /></svg>
        </button>
      </div>
    </div>
  {/if}
  <div class="app-shell">
    {#if showSidebar}
      <Sidebar {current} onnavigate={(name) => (route = { name })} />
    {/if}

    <main class="min-h-0 min-w-0 flex-1 overflow-auto {route.name === 'flow' ? '' : 'library-page'}">
      {#if route.name === "flows"}
        <FlowsList onopen={(id) => (route = { name: "flow", id })} />
      {:else}
        {#key route.id}
          <FlowEditor flowId={route.id} onback={() => (route = { name: "flows" })} />
        {/key}
      {/if}
    </main>
  </div>
</div>
