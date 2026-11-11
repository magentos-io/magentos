/**
 * Set and remove tags, `safe` operations of the catalog (magentos-ops): they
 * run at once, and the toast offers undo, which runs the inverse operation.
 *
 * Each attempt gets its own idempotency key, so a retry cannot act twice.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { toast } from "sonner";
import { api, describeError } from "@/api/client";
import { newIdempotencyKey } from "@/api/idempotency";
import { keys, useTags } from "@/api/queries";
import { Input } from "@/components/ui/input";
import { Tag } from "@/components/ui/tag";
import { TAG_REMOVE, TAG_SET } from "@/gen/ops";
import type { ResourceKind } from "@/gen/ResourceKind";
import type { TagResponse } from "@/gen/TagResponse";
import { useWorkspace } from "@/workspace/context";

/** Safe: tags are set at once; the toast offers undo, the inverse operation. */
export function TagEditor({ resource, id }: { resource: ResourceKind; id: string }) {
  const { offers } = useWorkspace();
  const queryClient = useQueryClient();
  const tags = useTags(resource, id);
  const [draft, setDraft] = useState("");
  const canWrite = offers(TAG_SET);
  const refresh = () => queryClient.invalidateQueries({ queryKey: keys.tags(resource, id) });

  const put = (tagKey: string, value: string) =>
    api.put<TagResponse>(
      `/v1/tags/${resource}/${id}/${encodeURIComponent(tagKey)}`,
      { value },
      newIdempotencyKey(TAG_SET.id),
    );
  const remove = (tagKey: string) =>
    api.delete(
      `/v1/tags/${resource}/${id}/${encodeURIComponent(tagKey)}`,
      newIdempotencyKey(TAG_REMOVE.id),
    );

  const set = useMutation({
    mutationFn: ({ tagKey, value }: { tagKey: string; value: string }) => put(tagKey, value),
    onSuccess: (_, { tagKey, value }) => {
      setDraft("");
      void refresh();
      const previous = tags.data?.tags.find((tag) => tag.key === tagKey);
      toast.success(`Tag ${value ? `${tagKey}=${value}` : tagKey} set`, {
        action: {
          label: "Undo",
          onClick: () =>
            void (previous ? put(tagKey, previous.value) : remove(tagKey))
              .then(refresh)
              .catch((error) => toast.error(describeError(error))),
        },
      });
    },
    onError: (error) => toast.error(describeError(error)),
  });
  const unset = useMutation({
    mutationFn: (tag: TagResponse) => remove(tag.key),
    onSuccess: (_, tag) => {
      void refresh();
      toast.success(`Tag ${tag.key} removed`, {
        action: {
          label: "Undo",
          onClick: () =>
            void put(tag.key, tag.value)
              .then(refresh)
              .catch((error) => toast.error(describeError(error))),
        },
      });
    },
    onError: (error) => toast.error(describeError(error)),
  });

  const submit = () => {
    const text = draft.trim();
    if (!text) return;
    const [tagKey = "", ...rest] = text.split("=");
    set.mutate({ tagKey: tagKey.trim(), value: rest.join("=").trim() });
  };

  return (
    <div className="flex flex-wrap items-center gap-1.5">
      {tags.data?.tags.length === 0 && !canWrite && (
        <span className="text-xs text-muted-foreground">No tags</span>
      )}
      {tags.data?.tags.map((tag) => (
        <Tag key={tag.key} className="inline-flex items-center gap-1">
          {tag.value ? `${tag.key}=${tag.value}` : tag.key}
          {offers(TAG_REMOVE) && (
            <button
              type="button"
              aria-label={`Remove tag ${tag.key}`}
              className="cursor-pointer border-0 bg-transparent p-0 text-faint hover:text-foreground"
              onClick={() => unset.mutate(tag)}
            >
              ×
            </button>
          )}
        </Tag>
      ))}
      {canWrite && (
        <form
          className="flex items-center gap-1"
          onSubmit={(event) => {
            event.preventDefault();
            submit();
          }}
        >
          <label className="sr-only" htmlFor={`tag-${id}`}>
            New tag as key=value
          </label>
          <Input
            id={`tag-${id}`}
            value={draft}
            onChange={(event) => setDraft(event.target.value)}
            placeholder="+ key=value"
            className="h-6 w-32 border-dashed px-2 text-[11px]"
          />
        </form>
      )}
    </div>
  );
}
