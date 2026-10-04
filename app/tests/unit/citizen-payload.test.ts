import { describe, expect, it } from "vitest";
import { ApiError, intakePayload, type DoorField } from "../../../web/src/lib/api";

const fields: DoorField[] = [
  { name: "consent", type: "boolean", required: true },
  { name: "credits", type: "number", required: true },
  { name: "proof", type: "file", required: true },
  { name: "optional", type: "number", required: false },
];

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
