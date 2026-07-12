import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { resolve } from "node:path";

export default defineConfig({
  plugins: [svelte()],
  build: {
    target: "es2022",
    rollupOptions: {
      input: {
        // Two separate pages: citizens never see inbox chrome, and the inbox
        // never ships to the citizen bundle.
        citizen: resolve(import.meta.dirname, "index.html"),
        inbox: resolve(import.meta.dirname, "inbox.html"),
      },
    },
  },
  server: {
    // Dev-mode: the runtime service runs separately; proxy the API to it.
    proxy: {
      "/api": "http://localhost:8080",
    },
  },
});
