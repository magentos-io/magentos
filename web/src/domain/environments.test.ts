import { describe, expect, it } from "vitest";
import { environmentNameProblem, variableNameProblem } from "./environments";

describe("environmentNameProblem", () => {
  it("accepts lower-case labels", () => {
    for (const name of ["test", "staging", "pr-42", "a"]) {
      expect(environmentNameProblem(name)).toBeNull();
    }
  });

  it("refuses what the API refuses", () => {
    for (const name of ["", "Test", "1up", "-x", "has space", "under_score", "a".repeat(64)]) {
      expect(environmentNameProblem(name), name).not.toBeNull();
    }
  });
});

describe("variableNameProblem", () => {
  it("follows the secret name rules", () => {
    expect(variableNameProblem("RUST_LOG")).toBeNull();
    expect(variableNameProblem("rust_log")).not.toBeNull();
    expect(variableNameProblem("MAGENTOS_TOKEN")).not.toBeNull();
    expect(variableNameProblem("PATH")).not.toBeNull();
  });
});
