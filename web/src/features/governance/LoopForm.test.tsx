// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, describe, expect, it } from "vitest";
import {
  type LoopDocument,
  LoopForm,
  freshModuleId,
  loopFailureFor,
  moveModule,
  parseLoop,
} from "./LoopForm";

const MODULES = [
  { id: "work", kind: "harness" as const },
  { id: "verify", kind: "checks" as const },
];

describe("loop form helpers", () => {
  it("reads a loop and refuses what is not one", () => {
    expect(parseLoop('{"modules":[]}')).toEqual({ modules: [] });
    expect(parseLoop("nope")).toBeNull();
    expect(parseLoop('{"rules":[]}')).toBeNull();
  });

  it("names, moves, and returns", () => {
    expect(freshModuleId([])).toBe("module-1");
    expect(moveModule(MODULES, 0, 1).map((module) => module.id)).toEqual(["verify", "work"]);
    expect(moveModule(MODULES, 0, -1).map((module) => module.id)).toEqual(["work", "verify"]);
    expect(loopFailureFor("back", MODULES)).toEqual({ action: "back", to: "verify", max: 2 });
  });
});

function Harness({ initial }: { initial: LoopDocument }) {
  const [loop, setLoop] = useState(initial);
  return (
    <>
      <LoopForm loop={loop} onChange={setLoop} />
      <pre data-testid="json">{JSON.stringify(loop)}</pre>
    </>
  );
}

describe("LoopForm", () => {
  afterEach(cleanup);

  it("edits modules, gates, and writes the document the server reads", async () => {
    const user = userEvent.setup();
    render(<Harness initial={{ modules: MODULES }} />);

    await user.selectOptions(screen.getByLabelText("Module 2 gate"), "approval");
    await user.selectOptions(screen.getByLabelText("Module 2 on failure"), "back");
    await user.click(screen.getByRole("button", { name: "Gate after repeated failures" }));

    const written = JSON.parse(screen.getByTestId("json").textContent ?? "");
    expect(written.modules[1]).toEqual({
      id: "verify",
      kind: "checks",
      gate: "approval",
      on_failure: { action: "back", to: "work", max: 2 },
    });
    expect(written.adapt).toEqual([{ after_failures: 2, gate_before: "work" }]);
  });
});
