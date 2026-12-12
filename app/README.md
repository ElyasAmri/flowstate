# Flowstate desktop editor

The Svelte frontend lives in [src/](src/). The Tauri shell and native
commands live in [src-tauri/](src-tauri/).

Follow the [setup guide](../demo.md#4-using-flowstate), then run these
commands from the **repository root**:

| Command | Purpose |
| --- | --- |
| `npm run tauri -w app -- dev` | Launch the desktop app with hot reload |
| `npm run dev:app` | Start only the frontend, without native commands |
| `npm run check -w app` | Check Svelte and TypeScript |
| `npm test` | Run desktop unit tests |

See [end-to-end tests](tests/e2e/README.md) and [release builds](../compile.md).
