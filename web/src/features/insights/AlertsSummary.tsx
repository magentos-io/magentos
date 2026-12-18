import { Link } from "@tanstack/react-router";
import { BellRing, CircleCheck } from "lucide-react";
import { useAlerts } from "@/api/analytics";
import { CARD } from "@/components/ui/layout";

/** How many alert rules fire, offered to other pages as a widget (see `app/widgets.ts`). */
export function AlertsSummary() {
  const alerts = useAlerts();
  const rules = alerts.data?.rules;
  // Analytics is optional: without it there is nothing to say.
  if (!rules || rules.length === 0) return null;
  const firing = rules.filter((rule) => rule.state.firing).length;
  const Icon = firing > 0 ? BellRing : CircleCheck;
  return (
    <Link
      to="/insights"
      className={`${CARD} flex items-center gap-3 p-5 text-foreground no-underline hover:border-border-strong hover:text-foreground`}
    >
      <Icon className={firing > 0 ? "size-5 text-primary" : "size-5 text-soft"} aria-hidden />
      <span className="flex flex-col">
        <span className="text-[13px] font-semibold">
          {firing > 0 ? `${firing} alert${firing === 1 ? "" : "s"} firing` : "All quiet"}
        </span>
        <span className="text-xs text-muted-foreground">
          {rules.length} rule{rules.length === 1 ? "" : "s"} watched in Insights
        </span>
      </span>
    </Link>
  );
}
