/**
 * Demo mode gates the hackathon conveniences: seeding the bundled example
 * flows/channels into an empty library, listing fixtures when no backend is
 * available, and answering agent/shell steps with canned replies outside the
 * desktop shell. Off by default: a production library starts empty, and
 * off-Tauri execution fails honestly instead of pretending.
 *
 * Enable at dev/build time: `VITE_DEMO_MODE=1 npm run dev:app`.
 */
export const demoMode = import.meta.env.VITE_DEMO_MODE === "1";
