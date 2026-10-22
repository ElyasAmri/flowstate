<script lang="ts">
  // In-app navigation rail. Replaces the former native window menubar: clicking
  // an item sets the route directly via `onnavigate` (no Tauri event round-trip).
  type NavName = "flows";

  interface Props {
    /** The active top-level route, for highlighting. */
    current: NavName;
    /** Switch to a top-level route. */
    onnavigate: (name: NavName) => void;
  }

  let { current, onnavigate }: Props = $props();

  const items: { name: NavName; label: string }[] = [
    { name: "flows", label: "Flows" },
  ];
</script>

<nav
  class="sidebar"
  data-testid="sidebar"
>
  <div class="brand">Flowstate</div>

  {#each items as item (item.name)}
    <button
      type="button"
      class="nav-item"
      data-nav={item.name}
      aria-current={current === item.name ? "page" : undefined}
      onclick={() => onnavigate(item.name)}
    >
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true">
        <rect x="3" y="3" width="6" height="6" rx="1.5" />
        <rect x="15" y="15" width="6" height="6" rx="1.5" />
        <path d="M6 9v9h9M9 6h9v9" />
      </svg>
      {item.label}
    </button>
  {/each}
</nav>
