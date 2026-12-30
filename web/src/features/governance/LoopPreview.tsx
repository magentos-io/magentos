/**
 * A dry run of the selection: which loop a sample task would get in a
 * repository, and why. The answer is the server's (`GET /v1/loops/preview`),
 * by the rules alone: analytics is not asked and nothing is written.
 */
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { api, describeError } from "@/api/client";
import { Input } from "@/components/ui/input";
import { CARD, H2 } from "@/components/ui/layout";
import type { LoopPin } from "@/gen/LoopPin";
import type { ScopeRef } from "@/gen/ScopeRef";

export function LoopPreview({ scope }: { scope: ScopeRef }) {
  const [repository, setRepository] = useState(
    scope.scope === "repository" ? (scope.id ?? "") : "",
  );
  const [tags, setTags] = useState("");
  const [size, setSize] = useState(0);
  const ready = /^[0-9a-f-]{36}$/i.test(repository);
  const preview = useQuery({
    queryKey: ["loop-preview", repository, tags, size],
    queryFn: ({ signal }) =>
      api.get<LoopPin>(
        "/v1/loops/preview",
        { repository, tags: tags || undefined, description_chars: size },
        signal,
      ),
    enabled: ready,
    retry: false,
  });
  return (
    <section className={CARD}>
      <h2 className={H2}>Which loop would a task get?</h2>
      <div className="flex flex-wrap gap-2 text-xs">
        <Input
          aria-label="Repository id"
          placeholder="Repository id"
          value={repository}
          onChange={(event) => setRepository(event.target.value.trim())}
        />
        <Input
          aria-label="Tags"
          placeholder="Tags, comma-separated"
          value={tags}
          onChange={(event) => setTags(event.target.value)}
        />
        <Input
          type="number"
          min={0}
          aria-label="Description length"
          value={size}
          onChange={(event) => setSize(Number(event.target.value))}
        />
      </div>
      {preview.isError && (
        <p className="m-0 text-xs text-[#b4232a]">{describeError(preview.error)}</p>
      )}
      {preview.data && (
        <p className="m-0 text-sm" role="status" aria-label="Preview result">
          <strong>{preview.data.name}</strong>
          {preview.data.reasons?.length ? ` — ${preview.data.reasons.join("; ")}` : ""}
        </p>
      )}
    </section>
  );
}
