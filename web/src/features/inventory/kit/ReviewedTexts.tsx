/**
 * The workspace of a kind whose items are reviewed texts: each is written as a
 * draft, scanned, approved as exactly that text, then assigned where agents
 * should receive it (skills, instructions). The kind hands an adapter that says
 * how its items are read, named, sent, and assigned; everything an operator
 * sees and does is laid out here, the same for every such kind.
 *
 * Without an item open the page shows the overview, one card per item. With
 * one open, the list moves to the left and the item fills the rest: its
 * lifecycle with the one action that moves it on, then its panels.
 */
import { type QueryClient, useQueryClient } from "@tanstack/react-query";
import { Plus, Trash2 } from "lucide-react";
import { type ReactNode, useState } from "react";
import { describeError } from "@/api/client";
import { Button } from "@/components/ui/button";
import { CodeEditor } from "@/components/ui/code-editor";
import { Empty } from "@/components/ui/empty";
import { Input } from "@/components/ui/input";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { NEW_ITEM, scanMarks, stageOf } from "@/domain/inventory";
import { blocksApproval } from "@/domain/skills";
import { type AssignmentSource, AssignmentTree } from "./AssignmentTree";
import {
  CardGrid,
  CollectionEmpty,
  CollectionToolbar,
  ItemCard,
  ItemList,
  ItemRow,
  SplitView,
  useCollection,
} from "./Collection";
import { Lifecycle } from "./Lifecycle";
import type { InventoryView } from "./module";
import { ConfirmDelete, Failure, ItemHeader, PendingBar, ScanFindings, StatusBadge } from "./parts";

export type ReviewedText = {
  id: string;
  name: string;
  description: string;
  body: string;
  version: number;
  content_hash: string;
  status: "draft" | "approved";
  updated_at: string;
};

export type Access = { blocked: string } | { blocked: null; organization: string };

/** A panel of the open item beyond its text and its assignments, such as its usage. */
export type ExtraPanel = { id: string; label: string; content: ReactNode };

export type ReviewedTextAdapter<T extends ReviewedText> = {
  /** `skill`, `instruction`: in labels and sentences. */
  noun: string;
  /** `skills`, `instructions`. */
  plural: string;
  useAccess: () => Access;
  useItems: (organization: string | null) => { items: readonly T[] | undefined; isError: boolean };
  useScan: (id: string) => {
    findings: readonly { severity: string; message: string; line: number | null }[];
    pending: boolean;
  };
  useAssignments: (item: T) => AssignmentSource;
  /** The name as the list shows it, such as `## security` for a block. */
  title: (item: T) => ReactNode;
  /** Where it came from, for the header: `written here`, `from owner/repo at abc1234`. */
  origin?: (item: T) => string;
  /** Lines under a card of the overview, such as what analytics saw. */
  cardFooter?: (item: T) => ReactNode;
  /** Whether people edit the description here (a skill's is in its front matter). */
  editsDescription: boolean;
  /** What an approved text means for agents. */
  approvedNote: string;
  /** What deleting it does. */
  deleteConsequence: string;
  /** The form of a new draft; it calls `onCreated` with the draft's id. */
  Create: (props: { organization: string; onCreated: (id: string) => void }) => ReactNode;
  extraPanels?: (item: T) => ExtraPanel[];
  save: (item: T, change: { body: string; description: string }) => Promise<unknown>;
  approve: (item: T) => Promise<unknown>;
  remove: (item: T) => Promise<unknown>;
  /** Refreshes what a change to `item` touched. */
  refresh: (client: QueryClient, organization: string, item: T) => Promise<void>;
};

export function ReviewedTextsWorkspace<T extends ReviewedText>({
  adapter,
  view,
}: {
  adapter: ReviewedTextAdapter<T>;
  view: InventoryView;
}) {
  const access = adapter.useAccess();
  const organization = access.blocked === null ? access.organization : null;
  const { items, isError } = adapter.useItems(organization);
  const list = items ?? [];
  const collection = useCollection(list);
  if (access.blocked !== null) return <Empty>{access.blocked}</Empty>;

  const create = () => view.open(NEW_ITEM);
  const empty = (
    <CollectionEmpty
      isError={isError}
      loaded={items !== undefined}
      total={list.length}
      shown={collection.shown.length}
      noun={adapter.plural}
      firstTime={`No ${adapter.plural} yet.`}
    />
  );

  if (view.selected === null) {
    return (
      <div className="flex flex-col gap-4">
        <CollectionToolbar
          state={collection}
          noun={adapter.plural}
          onCreate={create}
          createLabel={`New ${adapter.noun}`}
        />
        {empty}
        <CardGrid>
          {collection.shown.map((item) => (
            <ItemCard
              key={item.id}
              title={adapter.title(item)}
              badge={<StatusBadge status={item.status} />}
              description={item.description}
              onOpen={() => view.open(item.id)}
              footer={
                <>
                  <span>
                    v{item.version}
                    {adapter.origin ? ` · ${adapter.origin(item)}` : ""} · updated{" "}
                    {new Date(item.updated_at).toLocaleDateString()}
                  </span>
                  {adapter.cardFooter?.(item)}
                </>
              }
            />
          ))}
        </CardGrid>
      </div>
    );
  }

  const current = list.find((item) => item.id === view.selected) ?? null;
  return (
    <SplitView
      aside={
        <>
          <Button variant={view.selected === NEW_ITEM ? "primary" : "outline"} onClick={create}>
            <Plus aria-hidden />
            {`New ${adapter.noun}`}
          </Button>
          <CollectionToolbar state={collection} noun={adapter.plural} compact />
          {empty}
          <ItemList label={adapter.plural}>
            {collection.shown.map((item) => (
              <ItemRow
                key={item.id}
                title={item.name}
                subtitle={item.description}
                badge={<StatusBadge status={item.status} />}
                selected={item.id === view.selected}
                onOpen={() => view.open(item.id)}
              />
            ))}
          </ItemList>
        </>
      }
    >
      {view.selected === NEW_ITEM ? (
        <>
          <ItemHeader
            title={`New ${adapter.noun}`}
            meta="It starts as a draft: no agent receives it until you approve it and assign it."
          />
          <adapter.Create
            organization={access.organization}
            onCreated={(id) => view.open(id, "text")}
          />
        </>
      ) : current ? (
        <Detail
          key={current.id}
          adapter={adapter}
          item={current}
          organization={access.organization}
          view={view}
        />
      ) : items === undefined ? (
        <Empty>Loading…</Empty>
      ) : (
        <Empty>
          This {adapter.noun} is no longer here.{" "}
          <Button variant="link" onClick={() => view.open(null)}>
            Back to all {adapter.plural}
          </Button>
        </Empty>
      )}
    </SplitView>
  );
}

function Detail<T extends ReviewedText>({
  adapter,
  item,
  organization,
  view,
}: {
  adapter: ReviewedTextAdapter<T>;
  item: T;
  organization: string;
  view: InventoryView;
}) {
  const client = useQueryClient();
  const scan = adapter.useScan(item.id);
  const assignments = adapter.useAssignments(item);
  const [text, setText] = useState(item.body);
  const [description, setDescription] = useState(item.description);
  // The saved text moves under the editor after a save: start again from it.
  const [base, setBase] = useState({ body: item.body, description: item.description });
  if (base.body !== item.body || base.description !== item.description) {
    setBase({ body: item.body, description: item.description });
    setText(item.body);
    setDescription(item.description);
  }
  const [failure, setFailure] = useState<string | null>(null);
  const [busy, setBusy] = useState<"save" | "approve" | null>(null);
  const [confirming, setConfirming] = useState(false);

  const bodyChanged = text !== item.body;
  const changed = bodyChanged || description !== item.description;
  const blocked = blocksApproval(scan.findings);
  const stage = stageOf(item, assignments.held.length);
  const panel = view.panel ?? "text";

  async function run(kind: "save" | "approve" | null, call: () => Promise<unknown>) {
    setFailure(null);
    setBusy(kind);
    try {
      await call();
      await adapter.refresh(client, organization, item);
    } catch (error) {
      setFailure(describeError(error));
    } finally {
      setBusy(null);
    }
  }

  const approve = (
    <Button
      variant="primary"
      disabled={changed || blocked || scan.pending}
      loading={busy === "approve"}
      onClick={() => run("approve", () => adapter.approve(item))}
    >
      Approve this text
    </Button>
  );
  const assign = (
    <Button variant="primary" onClick={() => view.showPanel("assignments")}>
      Choose where it goes
    </Button>
  );

  const caption =
    stage === "draft"
      ? `Draft: no agent receives it yet, even when assigned. ${
          changed
            ? "Save your edit first: you approve the text that is saved."
            : blocked
              ? "The scan found something that blocks approval: change the text."
              : "Read the text and the scan, then approve."
        }`
      : stage === "approved"
        ? `Approved: ${adapter.approvedNote} Assign it to the places whose agents should receive it.`
        : `Approved: ${adapter.approvedNote} Editing the text makes a new draft, which no agent receives until it is approved again.`;

  const extra = adapter.extraPanels?.(item) ?? [];
  const panels = [
    { id: "text", label: "Text" },
    { id: "assignments", label: `Assignments · ${assignments.held.length}` },
    ...extra,
  ];

  return (
    <>
      <ItemHeader
        title={adapter.title(item)}
        badges={<StatusBadge status={item.status} />}
        meta={[
          `Version ${item.version}`,
          adapter.origin?.(item),
          `updated ${new Date(item.updated_at).toLocaleDateString()}`,
        ]
          .filter(Boolean)
          .join(" · ")}
        actions={
          <Button
            size="sm"
            variant="ghost"
            aria-label={`Delete ${item.name}`}
            onClick={() => setConfirming(true)}
          >
            <Trash2 aria-hidden />
            Delete
          </Button>
        }
      />
      <Lifecycle
        stage={stage}
        steps={[
          `Version ${item.version}`,
          item.status === "approved" ? "this text" : "not yet",
          assignments.held.length === 0
            ? "nowhere yet"
            : `${assignments.held.length} ${assignments.held.length === 1 ? "place" : "places"}`,
        ]}
        caption={caption}
        // While an edit is unsaved, the bar under the editor is the one action.
        action={
          changed
            ? undefined
            : stage === "draft"
              ? approve
              : stage === "approved"
                ? assign
                : undefined
        }
      />
      <Failure>{failure}</Failure>
      <Tabs value={panel} onValueChange={view.showPanel}>
        <TabsList aria-label={`Parts of the ${adapter.noun}`} className="border-b border-border">
          {panels.map((option) => (
            <TabsTrigger key={option.id} value={option.id}>
              {option.label}
            </TabsTrigger>
          ))}
        </TabsList>
        <TabsContent value="text" className="flex flex-col gap-4 pt-4">
          {adapter.editsDescription && (
            <label className="flex flex-col gap-1 text-xs font-medium">
              Description
              <Input
                aria-label={`Description of the ${adapter.noun}`}
                placeholder="What it is for, for people"
                value={description}
                onChange={(event) => setDescription(event.target.value)}
              />
            </label>
          )}
          <CodeEditor
            label={`Text of the ${adapter.noun}`}
            language="markdown"
            className="min-h-72"
            value={text}
            onChange={setText}
            marks={scanMarks(scan.findings)}
          />
          <ScanFindings findings={scan.findings} pending={scan.pending} />
          {changed && (
            <PendingBar
              message={
                bodyChanged
                  ? `Saving makes version ${item.version + 1}, a draft again.`
                  : "The description changed."
              }
              saveLabel={bodyChanged ? "Save as a new version" : "Save"}
              busy={busy === "save"}
              onSave={() => run("save", () => adapter.save(item, { body: text, description }))}
              onDiscard={() => {
                setText(item.body);
                setDescription(item.description);
              }}
            />
          )}
        </TabsContent>
        <TabsContent value="assignments" className="pt-4">
          <AssignmentTree source={assignments} draft={item.status === "draft"} />
        </TabsContent>
        {extra.map((option) => (
          <TabsContent key={option.id} value={option.id} className="pt-4">
            {option.content}
          </TabsContent>
        ))}
      </Tabs>
      <ConfirmDelete
        open={confirming}
        onOpenChange={setConfirming}
        name={item.name}
        consequence={adapter.deleteConsequence}
        onConfirm={() =>
          run(null, async () => {
            await adapter.remove(item);
            view.open(null);
          })
        }
      />
    </>
  );
}
