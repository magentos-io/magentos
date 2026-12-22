// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, describe, expect, it } from "vitest";
import {
  BUILT_IN_DUTIES,
  type FlowDocument,
  FlowForm,
  failureFor,
  freshStepId,
  moveStep,
  parseFlow,
} from "./FlowForm";

const STEPS = [
  { id: "design", duty: "architect", kind: "design" },
  { id: "build", duty: "developer", kind: "work" },
];

describe("flow form helpers", () => {
  it("reads a flow and refuses what is not one", () => {
    expect(parseFlow('{"steps":[]}')).toEqual({ steps: [] });
    expect(parseFlow("not json")).toBeNull();
    expect(parseFlow('{"description":"no steps"}')).toBeNull();
  });

  it("names a new step so it does not clash", () => {
    expect(freshStepId([])).toBe("step-1");
    expect(freshStepId([{ id: "step-2", duty: "d", kind: "work" }])).toBe("step-3");
  });

  it("moves a step and stops at the ends", () => {
    expect(moveStep(STEPS, 0, 1).map((step) => step.id)).toEqual(["build", "design"]);
    expect(moveStep(STEPS, 0, -1).map((step) => step.id)).toEqual(["design", "build"]);
  });

  it("goes back to the step before when asked", () => {
    expect(failureFor("back", STEPS)).toEqual({ action: "back", to: "build" });
    expect(failureFor("retry", STEPS)).toEqual({ action: "retry", max: 2 });
  });
});

function Harness({ initial }: { initial: FlowDocument }) {
  const [flow, setFlow] = useState(initial);
  return (
    <>
      <FlowForm flow={flow} duties={BUILT_IN_DUTIES} onChange={setFlow} />
      <pre data-testid="json">{JSON.stringify(flow)}</pre>
    </>
  );
}

describe("FlowForm", () => {
  afterEach(cleanup);

  it("edits steps and writes the document the server reads", async () => {
    const user = userEvent.setup();
    render(<Harness initial={{ steps: STEPS }} />);

    await user.selectOptions(screen.getByLabelText("Step 2 gate"), "approval");
    await user.selectOptions(screen.getByLabelText("Step 2 on failure"), "back");
    await user.click(screen.getByRole("button", { name: "Add a step" }));
    await user.click(screen.getByRole("button", { name: "Remove step 1" }));

    const written = JSON.parse(screen.getByTestId("json").textContent ?? "");
    expect(written.steps).toEqual([
      {
        id: "build",
        duty: "developer",
        kind: "work",
        gate: "approval",
        on_failure: { action: "back", to: "design" },
      },
      { id: "step-3", duty: "developer", kind: "work" },
    ]);
  });
});
