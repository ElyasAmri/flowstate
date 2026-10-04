import { describe, expect, it, vi } from "vitest";
import { ApiError, intakePayload, prepareSubmission, submit, type DoorField } from "../../../web/src/lib/api";

const fields: DoorField[] = [
  { name: "consent", type: "boolean", required: true },
  { name: "credits", type: "number", required: true },
  { name: "proof", type: "file", required: true },
  { name: "optional", type: "number", required: false },
];

describe("idempotent submission attempts", () => {
  it("snapshots inputs so a retry cannot accidentally change the request", () => {
    const payload = { consent: false, credits: 0 };
    const attachments = ["upload-id"];
    const attempt = prepareSubmission("service", "door", payload, "student@example.test", attachments);
    payload.credits = 5;
    attachments.push("new-upload");
    expect(attempt.payload).toEqual({ consent: false, credits: 0 });
    expect(attempt.attachments).toEqual(["upload-id"]);
    expect(attempt.key).toMatch(/^[0-9a-f-]{36}$/);
    expect(prepareSubmission("service", "door", payload).key).not.toBe(attempt.key);
  });

  it("reuses the original body and key after a lost response", async () => {
    const fetchMock = vi.fn()
      .mockRejectedValueOnce(new TypeError("connection lost"))
      .mockResolvedValueOnce(new Response(JSON.stringify({ referenceNo: "FS-test", status: "queued" }), { status: 202 }));
    vi.stubGlobal("fetch", fetchMock);
    try {
      const attempt = prepareSubmission("service", "door", { name: "Student" });
      await expect(submit(attempt)).rejects.toThrow("connection lost");
      await expect(submit(attempt)).resolves.toMatchObject({ referenceNo: "FS-test", status: "queued" });
      const first = fetchMock.mock.calls[0][1];
      const retry = fetchMock.mock.calls[1][1];
      expect(first.body).toBe(retry.body);
      expect(first.headers.get("idempotency-key")).toBe(attempt.key);
      expect(retry.headers.get("idempotency-key")).toBe(attempt.key);
      expect(retry.headers.get("content-type")).toBe("application/json");
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe("citizen intake payload", () => {
  it("preserves false and zero and uses upload IDs rather than filenames", () => {
    expect(intakePayload(fields, { consent: "false", credits: "0", proof: "scan.png", optional: "" }, { proof: "upload-id" }))
      .toEqual({ consent: false, credits: 0, proof: "upload-id" });
  });

  it("does not turn an unanswered boolean into false", () => {
    expect(intakePayload(fields, {}, {})).toEqual({ consent: "", credits: "", proof: "" });
  });

  it("omits optional blank fields and never includes undeclared values", () => {
    expect(intakePayload([{ name: "flag", type: "boolean", required: false }], { flag: "", outcome: "issued" }, {}))
      .toEqual({});
  });

  it("reports nonfinite numeric values against their field", () => {
    try {
      intakePayload(fields, { credits: "Infinity" }, {});
      expect.fail("invalid number accepted");
    } catch (error) {
      expect(error).toBeInstanceOf(ApiError);
      expect((error as ApiError).fieldErrors).toEqual({ credits: "expected_number" });
    }
  });
});
