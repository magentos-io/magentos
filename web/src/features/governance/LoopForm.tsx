/**
 * A form for a loop document: its modules (what each does, whether a person
 * approves first, what a failure does) and the adaptations that gate a module
 * once the attempt keeps failing. It reads and writes the same JSON the text
 * editor shows; the rules (first module a harness, bounded returns) stay the
 * server's.
 */
import { ArrowDown, ArrowUp, Plus, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";

export type LoopFailure = { action: "stop" } | { action: "back"; to: string; max: number };

export type LoopModule = {
  id: string;
  kind: "harness" | "checks";
  gate?: "auto" | "approval";
  on_failure?: LoopFailure;
};

export type LoopAdapt = { after_failures: number; gate_before: string };

export type LoopDocument = { description?: string; modules: LoopModule[]; adapt?: LoopAdapt[] };

/** The loop in `text`, or `null` when it is not JSON a form can show. */
export function parseLoop(text: string): LoopDocument | null {
  try {
    const value: unknown = JSON.parse(text);
    if (typeof value !== "object" || value === null) return null;
    if (!Array.isArray((value as { modules?: unknown }).modules)) return null;
    return value as LoopDocument;
  } catch {
    return null;
  }
}

/** A module id not used yet: `module-1`, `module-2`, … */
export function freshModuleId(modules: readonly LoopModule[]): string {
  for (let n = modules.length + 1; ; n += 1) {
    const id = `module-${n}`;
    if (!modules.some((module) => module.id === id)) return id;
  }
}

/** `modules` with the one at `index` moved by `by`, or unchanged at the ends. */
export function moveModule(
  modules: readonly LoopModule[],
  index: number,
  by: -1 | 1,
): LoopModule[] {
  const target = index + by;
  if (target < 0 || target >= modules.length) return [...modules];
  const next = [...modules];
  const [moved] = next.splice(index, 1);
  if (moved) next.splice(target, 0, moved);
  return next;
}

/** The failure after the person picked `action` for a module. */
export function loopFailureFor(
  action: LoopFailure["action"],
  earlier: readonly LoopModule[],
): LoopFailure {
  if (action === "back")
    return { action: "back", to: earlier[earlier.length - 1]?.id ?? "", max: 2 };
  return { action: "stop" };
}

export function LoopForm({
  loop,
  onChange,
}: {
  loop: LoopDocument;
  onChange: (loop: LoopDocument) => void;
}) {
  const setModules = (modules: LoopModule[]) => onChange({ ...loop, modules });
  const setModule = (index: number, patch: Partial<LoopModule>) =>
    setModules(loop.modules.map((module, at) => (at === index ? { ...module, ...patch } : module)));
  const adapt = loop.adapt ?? [];
  const setAdapt = (next: LoopAdapt[]) =>
    onChange({ ...loop, adapt: next.length === 0 ? undefined : next });

  return (
    <div className="flex flex-col gap-3">
      <label className="flex flex-col gap-1 text-xs">
        <span className="text-faint">What the loop is for</span>
        <Input
          aria-label="Description"
          value={loop.description ?? ""}
          onChange={(event) => onChange({ ...loop, description: event.target.value })}
        />
      </label>
      {loop.modules.map((module, index) => {
        const earlier = loop.modules.slice(0, index);
        const failure = module.on_failure ?? { action: "stop" };
        return (
          <fieldset
            // biome-ignore lint/suspicious/noArrayIndexKey: the id is editable, so keying by it would remount the field on every keystroke and lose focus
            key={index}
            className="grid grid-cols-2 gap-2 rounded-md border border-border p-3 text-xs"
          >
            <legend className="px-1 text-faint">Module {index + 1}</legend>
            <label className="flex flex-col gap-1">
              Id
              <Input
                aria-label={`Module ${index + 1} id`}
                value={module.id}
                onChange={(event) => setModule(index, { id: event.target.value.trim() })}
              />
            </label>
            <label className="flex flex-col gap-1">
              What it does
              <Select
                aria-label={`Module ${index + 1} kind`}
                value={module.kind}
                onChange={(event) =>
                  setModule(index, { kind: event.target.value as LoopModule["kind"] })
                }
              >
                <option value="harness">run the harness</option>
                <option value="checks">run the checks</option>
              </Select>
            </label>
            <label className="flex flex-col gap-1">
              Before it starts
              <Select
                aria-label={`Module ${index + 1} gate`}
                value={module.gate ?? "auto"}
                onChange={(event) =>
                  setModule(index, { gate: event.target.value as "auto" | "approval" })
                }
              >
                <option value="auto">starts at once</option>
                <option value="approval">a person approves</option>
              </Select>
            </label>
            <label className="flex flex-col gap-1">
              When it fails
              <Select
                aria-label={`Module ${index + 1} on failure`}
                value={failure.action}
                onChange={(event) =>
                  setModule(index, {
                    on_failure: loopFailureFor(
                      event.target.value as LoopFailure["action"],
                      earlier,
                    ),
                  })
                }
              >
                <option value="stop">release the task</option>
                <option value="back" disabled={earlier.length === 0}>
                  go back to an earlier module
                </option>
              </Select>
            </label>
            {failure.action === "back" && (
              <>
                <label className="flex flex-col gap-1">
                  Back to
                  <Select
                    aria-label={`Module ${index + 1} back to`}
                    value={failure.to}
                    onChange={(event) =>
                      setModule(index, {
                        on_failure: { action: "back", to: event.target.value, max: failure.max },
                      })
                    }
                  >
                    {earlier.map((other) => (
                      <option key={other.id} value={other.id}>
                        {other.id}
                      </option>
                    ))}
                  </Select>
                </label>
                <label className="flex flex-col gap-1">
                  Times at most (0 to 10)
                  <Input
                    type="number"
                    min={0}
                    max={10}
                    aria-label={`Module ${index + 1} returns`}
                    value={failure.max}
                    onChange={(event) =>
                      setModule(index, {
                        on_failure: {
                          action: "back",
                          to: failure.to,
                          max: Number(event.target.value),
                        },
                      })
                    }
                  />
                </label>
              </>
            )}
            <div className="col-span-2 flex gap-1.5">
              <Button
                variant="ghost"
                size="icon"
                aria-label={`Move module ${index + 1} up`}
                disabled={index === 0}
                onClick={() => setModules(moveModule(loop.modules, index, -1))}
              >
                <ArrowUp className="size-4" aria-hidden />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                aria-label={`Move module ${index + 1} down`}
                disabled={index === loop.modules.length - 1}
                onClick={() => setModules(moveModule(loop.modules, index, 1))}
              >
                <ArrowDown className="size-4" aria-hidden />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                aria-label={`Remove module ${index + 1}`}
                onClick={() => setModules(loop.modules.filter((_, at) => at !== index))}
              >
                <Trash2 className="size-4" aria-hidden />
              </Button>
            </div>
          </fieldset>
        );
      })}
      <div>
        <Button
          variant="outline"
          onClick={() =>
            setModules([
              ...loop.modules,
              {
                id: freshModuleId(loop.modules),
                kind: loop.modules.length === 0 ? "harness" : "checks",
              },
            ])
          }
        >
          <Plus className="size-4" aria-hidden /> Add a module
        </Button>
      </div>
      {adapt.map((rule, index) => (
        <div
          // biome-ignore lint/suspicious/noArrayIndexKey: a rule has no id of its own
          key={index}
          className="flex flex-wrap items-center gap-2 text-xs"
        >
          After
          <Input
            type="number"
            min={1}
            max={10}
            className="w-16"
            aria-label={`Adaptation ${index + 1} failures`}
            value={rule.after_failures}
            onChange={(event) =>
              setAdapt(
                adapt.map((entry, at) =>
                  at === index ? { ...entry, after_failures: Number(event.target.value) } : entry,
                ),
              )
            }
          />
          failures, a person approves before
          <Select
            aria-label={`Adaptation ${index + 1} module`}
            value={rule.gate_before}
            onChange={(event) =>
              setAdapt(
                adapt.map((entry, at) =>
                  at === index ? { ...entry, gate_before: event.target.value } : entry,
                ),
              )
            }
          >
            {loop.modules.map((module) => (
              <option key={module.id} value={module.id}>
                {module.id}
              </option>
            ))}
          </Select>
          <Button
            variant="ghost"
            size="icon"
            aria-label={`Remove adaptation ${index + 1}`}
            onClick={() => setAdapt(adapt.filter((_, at) => at !== index))}
          >
            <Trash2 className="size-4" aria-hidden />
          </Button>
        </div>
      ))}
      <div>
        <Button
          variant="outline"
          disabled={loop.modules.length === 0}
          onClick={() =>
            setAdapt([...adapt, { after_failures: 2, gate_before: loop.modules[0]?.id ?? "" }])
          }
        >
          <Plus className="size-4" aria-hidden /> Gate after repeated failures
        </Button>
      </div>
    </div>
  );
}
