/**
 * Named places in a page where other features may show a small piece of their
 * own, so the Atelier can host Insights' alert summary without importing it.
 * The app registers the widgets (`app/widgets.ts`); a page only says where
 * they go: `<Slot name="atelier.aside" />`. Nothing is drawn for an empty slot.
 */
import { type ComponentType, createContext, Suspense, useContext } from "react";

export type SlotWidget = { id: string; slot: string; component: ComponentType };

const SlotsContext = createContext<readonly SlotWidget[]>([]);

/** Offers `widgets`, already filtered to what the caller may see, to the slots below. */
export function SlotsProvider({
  widgets,
  children,
}: {
  widgets: readonly SlotWidget[];
  children: React.ReactNode;
}) {
  return <SlotsContext.Provider value={widgets}>{children}</SlotsContext.Provider>;
}

export function Slot({ name, className }: { name: string; className?: string }) {
  const widgets = useContext(SlotsContext).filter((widget) => widget.slot === name);
  if (widgets.length === 0) return null;
  return (
    <div className={className} data-slot={name}>
      {widgets.map(({ id, component: Widget }) => (
        <Suspense key={id} fallback={null}>
          <Widget />
        </Suspense>
      ))}
    </div>
  );
}
