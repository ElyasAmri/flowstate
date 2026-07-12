<script lang="ts">
  // Deploy the authored flow to a runtime server: sign in as a policy maker,
  // push the referenced channels and the flow draft, then publish an immutable
  // version citizens can submit against. Authoring stays local; deployment is
  // an explicit act, like pushing a release.
  import type { ChannelRegistry, FlowDefinition } from "../types";

  interface Props {
    flow: FlowDefinition;
    channels: ChannelRegistry;
    onclose: () => void;
  }
  let { flow, channels, onclose }: Props = $props();

  let serverUrl = $state(
    localStorage.getItem("flowstate_deploy_url") ?? "http://localhost:8080",
  );
  let token = $state(localStorage.getItem("flowstate_deploy_token") ?? "");
  let username = $state("");
  let password = $state("");
  // Deliberately the initial value: a stored session starts signed-in.
  // svelte-ignore state_referenced_locally
  let needsLogin = $state(!token);
  let busy = $state(false);
  let log = $state<string[]>([]);
  let error = $state("");

  function base(): string {
    return serverUrl.trim().replace(/\/+$/, "");
  }

  async function api(path: string, method: string, body?: unknown): Promise<Response> {
    return fetch(`${base()}${path}`, {
      method,
      headers: {
        ...(body !== undefined ? { "content-type": "application/json" } : {}),
        ...(token ? { authorization: `Bearer ${token}` } : {}),
      },
      body: body !== undefined ? JSON.stringify(body) : undefined,
    });
  }

  async function signIn() {
    busy = true;
    error = "";
    try {
      const resp = await fetch(`${base()}/api/auth/login`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ username, password }),
      });
      const data = await resp.json();
      if (!resp.ok) throw new Error(data.error ?? `HTTP ${resp.status}`);
      token = data.token;
      localStorage.setItem("flowstate_deploy_url", base());
      localStorage.setItem("flowstate_deploy_token", token);
      needsLogin = false;
      password = "";
      log = [`Signed in as ${data.user.displayName} (${data.user.role})`];
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  async function step(label: string, path: string, method: string, body: unknown) {
    const resp = await api(path, method, body);
    if (resp.status === 401) {
      needsLogin = true;
      token = "";
      localStorage.removeItem("flowstate_deploy_token");
      throw new Error("session expired — sign in again");
    }
    if (!resp.ok) {
      const data = await resp.json().catch(() => ({}));
      throw new Error(`${label}: ${data.error ?? `HTTP ${resp.status}`}`);
    }
    log = [...log, `✓ ${label}`];
    return resp;
  }

  async function deploy() {
    busy = true;
    error = "";
    log = [];
    try {
      // Only the channels this flow references travel with it.
      const referenced = [
        ...new Set(flow.nodes.map((n) => n.channelId).filter(Boolean)),
      ] as string[];
      for (const id of referenced) {
        const ch = channels[id];
        if (!ch) throw new Error(`channel ${id} is not in the local registry`);
        await step(`channel ${id}`, `/api/channels/${encodeURIComponent(id)}`, "PUT", ch);
      }
      await step(`flow ${flow.id}`, `/api/flows/${encodeURIComponent(flow.id)}`, "PUT", flow);
      const resp = await step("publish", `/api/flows/${encodeURIComponent(flow.id)}/publish`, "POST", {});
      const { version } = await resp.json();
      log = [...log, `Published ${flow.id} v${version} — live for citizens.`];
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div
  class="absolute inset-y-0 right-0 z-30 flex w-80 flex-col gap-3 overflow-y-auto border-l border-black/10 bg-white p-4 shadow-xl dark:border-white/10 dark:bg-zinc-900"
  data-testid="deploy-panel"
>
  <div class="flex items-center justify-between">
    <h3 class="text-sm font-semibold">Deploy to server</h3>
    <button
      type="button"
      class="rounded px-2 py-1 text-xs text-zinc-500 hover:bg-black/5 dark:hover:bg-white/10"
      onclick={onclose}>✕</button
    >
  </div>

  <label class="block space-y-1 text-sm">
    <span class="text-zinc-500">Server URL</span>
    <input
      class="w-full rounded-md border border-black/10 bg-transparent px-2 py-1.5 font-mono text-xs dark:border-white/10"
      value={serverUrl}
      oninput={(e) => (serverUrl = e.currentTarget.value)}
    />
  </label>

  {#if needsLogin}
    <label class="block space-y-1 text-sm">
      <span class="text-zinc-500">Username</span>
      <input
        class="w-full rounded-md border border-black/10 bg-transparent px-2 py-1.5 text-xs dark:border-white/10"
        value={username}
        oninput={(e) => (username = e.currentTarget.value)}
      />
    </label>
    <label class="block space-y-1 text-sm">
      <span class="text-zinc-500">Password</span>
      <input
        type="password"
        class="w-full rounded-md border border-black/10 bg-transparent px-2 py-1.5 text-xs dark:border-white/10"
        value={password}
        oninput={(e) => (password = e.currentTarget.value)}
      />
    </label>
    <button
      type="button"
      class="rounded-lg bg-zinc-900 px-3 py-1.5 text-sm font-medium text-white disabled:opacity-50 dark:bg-zinc-100 dark:text-black"
      disabled={busy || !username || !password}
      onclick={signIn}>Sign in</button
    >
  {:else}
    <p class="text-xs text-zinc-500">
      Pushes {flow.id} and its channels, then publishes a new immutable
      version. Running cases keep the version they started on.
    </p>
    <div class="flex gap-2">
      <button
        type="button"
        class="rounded-lg bg-emerald-600 px-3 py-1.5 text-sm font-medium text-white disabled:opacity-50"
        data-testid="deploy-publish"
        disabled={busy}
        onclick={deploy}>{busy ? "Deploying…" : "Deploy & publish"}</button
      >
      <button
        type="button"
        class="rounded-lg border border-black/10 px-3 py-1.5 text-sm dark:border-white/10"
        onclick={() => {
          needsLogin = true;
          token = "";
          localStorage.removeItem("flowstate_deploy_token");
        }}>Switch user</button
      >
    </div>
  {/if}

  {#if error}<p class="text-xs text-rose-500">{error}</p>{/if}
  {#if log.length}
    <div class="space-y-0.5 rounded-md border border-black/10 p-2 text-xs text-zinc-600 dark:border-white/10 dark:text-zinc-300">
      {#each log as line (line)}
        <p>{line}</p>
      {/each}
    </div>
  {/if}
</div>
