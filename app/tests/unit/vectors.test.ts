// Golden-vector harness (TS side). Runs every vector in spec/vectors/ through
// the in-app interpreter. The Rust runtime engine (server/tests/vectors.rs)
// runs the same vectors; both engines must agree — see spec/vectors/README.md.
import { describe, it, expect } from "vitest";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  FlowRun,
  type Executors,
  type RunContext,
  type Value,
} from "../../src/lib/flow/run/run.svelte";
import type { ChannelDefinition, FlowDefinition } from "../../src/lib/flow/types";

interface ShellScript {
  command?: string;
  exit: number;
  text: string;
}
interface AgentScript {
  prompt?: string;
  text: string;
}
interface Vector {
  name?: string;
  flow: FlowDefinition;
  channels?: ChannelDefinition[];
  flows?: FlowDefinition[];
  entryNodeId: string;
  payload?: Record<string, Value>;
  shell?: ShellScript[];
  agent?: AgentScript[];
  gates?: ("approve" | "reject")[];
  /** Max timer resumes (absent: resume every timer immediately). */
  timers?: number;
  expect: {
    status: string;
    error?: string;
    vars?: Record<string, Value>;
    result?: string;
    visited: string[];
    pendingNodeId?: string;
    pendingPrompt?: string;
    pendingTimer?: { nodeId: string; seconds: number };
  };
}

const dir = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../../spec/vectors",
);
const files = fs
  .readdirSync(dir)
  .filter((f) => f.endsWith(".json"))
  .sort();

describe("golden vectors (TS engine)", () => {
  for (const file of files) {
    const vector: Vector = JSON.parse(
      fs.readFileSync(path.join(dir, file), "utf8"),
    );
    it(`${file}: ${vector.name ?? ""}`, async () => {
      // Scripted effects, consumed FIFO; optional command/prompt assertions.
      const shell = [...(vector.shell ?? [])];
      const agent = [...(vector.agent ?? [])];
      const exec: Executors = {
        runShell: async (command) => {
          const s = shell.shift();
          if (!s) throw new Error(`unexpected shell call: ${command}`);
          if (s.command !== undefined) expect(command).toBe(s.command);
          return { exit: s.exit, text: s.text };
        },
        runAgent: async (prompt) => {
          const a = agent.shift();
          if (!a) throw new Error(`unexpected agent call: ${prompt}`);
          if (a.prompt !== undefined) expect(prompt).toBe(a.prompt);
          return a.text;
        },
      };

      // A context exists only when the vector declares channels/flows,
      // matching how the app runs plain flows with a null context.
      let context: RunContext | null = null;
      if (vector.channels || vector.flows) {
        const registry = Object.fromEntries(
          (vector.channels ?? []).map((c) => [c.id, c]),
        );
        const flowMap = new Map(
          (vector.flows ?? []).map((f) => [f.id, f]),
        );
        context = {
          channels: registry,
          resolveFlow: (id) => flowMap.get(id) ?? null,
        };
      }

      const run = new FlowRun(vector.flow, exec, context);
      run.stepDelay = 0;
      await run.start(vector.entryNodeId, vector.payload ?? {});
      const gates = [...(vector.gates ?? [])];
      let timerBudget = vector.timers ?? Infinity;
      for (;;) {
        if (run.status === "awaiting" && gates.length) {
          await run.resolve(gates.shift()!);
        } else if (run.status === "waiting" && timerBudget > 0) {
          timerBudget--;
          await run.resumeTimer();
        } else {
          break;
        }
      }

      expect(run.status).toBe(vector.expect.status);
      if (vector.expect.error !== undefined)
        expect(run.error).toBe(vector.expect.error);
      expect({ ...run.vars }).toEqual(vector.expect.vars ?? {});
      expect(run.result).toBe(vector.expect.result ?? "");
      expect(run.trace.map((t) => t.nodeId)).toEqual(vector.expect.visited);
      if (vector.expect.pendingNodeId !== undefined)
        expect(run.pending?.nodeId).toBe(vector.expect.pendingNodeId);
      if (vector.expect.pendingPrompt !== undefined)
        expect(run.pending?.prompt).toBe(vector.expect.pendingPrompt);
      if (vector.expect.pendingTimer !== undefined)
        expect({ ...run.pendingTimer }).toEqual(vector.expect.pendingTimer);
      // Every scripted effect and gate answer must have been consumed.
      expect(shell).toHaveLength(0);
      expect(agent).toHaveLength(0);
      expect(gates).toHaveLength(0);
    });
  }
});
