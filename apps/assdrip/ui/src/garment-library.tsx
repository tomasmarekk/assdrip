import { PanelHeading } from "./panels";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Button, Input, Spinner, Select } from "@assdrip/ui";
import {
  Archive,
  BookmarkPlus,
  Check,
  RefreshCw,
  SlidersHorizontal,
  Eye,
  Ellipsis,
  Save,
  EyeOff,
  ArchiveRestore,
  TriangleAlert,
  Info,
  ListFilter,
  Heart,
  Rows3,
  Folder,
  Plus,
  Search,
  Shirt,
  X,
} from "lucide-react";
import { Tool } from "./controls";
import { LayerThumb } from "./layers";
import type { Action, Piece, Profile } from "./api";
import type { Viewport } from "./viewport";
import {
  browse,
  suggestedCategory,
  categories,
  type Card,
  type Filter,
} from "./garment-list";

type Props = {
  item?: Piece;
  view?: Viewport;
  profile?: Profile;
  initialSave?: boolean;
  busy: boolean;
  close: () => void;
  add: () => void;
  run: (a: Action) => Promise<boolean | undefined>;
};

function Preview({ card }: { card: Card }) {
  const box = useRef<HTMLSpanElement>(null);
  const [url, set] = useState<string>();
  useEffect(() => {
    if (!box.current || !card.thumbnail) return;
    let active = true,
      image: string | undefined;
    const watch = new IntersectionObserver(
      ([entry]) => {
        if (!entry.isIntersecting) return;
        watch.disconnect();
        void invoke<ArrayBuffer>("garment_thumbnail", { key: card.key })
          .then((data) => {
            if (!active) return;
            image = URL.createObjectURL(
              new Blob([data], { type: "image/png" }),
            );
            set(image);
          })
          .catch(() => {
            /* The layer is still usable if its thumbnail was lost. */
          });
      },
      { rootMargin: "80px" },
    );
    watch.observe(box.current);
    return () => {
      active = false;
      watch.disconnect();
      if (image) URL.revokeObjectURL(image);
    };
  }, [card.key, card.thumbnail]);
  return (
    <span className="closetPreview" ref={box}>
      {url ? <img alt="" src={url} /> : <Shirt />}
    </span>
  );
}

function preferences(key: string) {
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
    if (Array.isArray(stored))
      return new Set<string>(stored.filter((x) => typeof x === "string"));
  } catch {
    /* Storage can be disabled. The library still opens. */
  }
  return new Set<string>();
}
function useList(name: string) {
  const key = "assdrip.garments." + name;
  const [list, set] = useState(() => preferences(key));
  const toggle = (id: string) => {
    const entries = new Set(list);
    if (!entries.delete(id)) entries.add(id);
    set(entries);
    try {
      localStorage.setItem(key, JSON.stringify([...entries]));
    } catch {
      /* Session only */
    }
  };
  return [list, toggle] as const;
}

function Category({
  value,
  change,
  filter = false,
  disabled,
}: {
  value: string;
  change: (value: string) => void;
  filter?: boolean;
  disabled?: boolean;
}) {
  return (
    <Select
      isDisabled={disabled}
      aria-label={filter ? "Filter by category" : "Garment category"}
      items={[
        ...(filter
          ? [{ id: "all", label: "All categories", icon: <ListFilter /> }]
          : []),
        ...categories.map((id) => ({
          id,
          label: id,
          icon: filter ? <ListFilter /> : <Shirt />,
        })),
      ]}
      value={value || "all"}
      onChange={(v) => change(v === "all" ? "" : (v ?? ""))}
    />
  );
}

function LibraryPanel({
  icon,
  subtitle,
  children,
  footer,
  options,
}: {
  icon: ReactNode;
  subtitle: string;
  children: ReactNode;
  footer: ReactNode;
  options: ReactNode;
}) {
  const [expanded, expand] = useState(false);
  return (
    <aside className="right garmentLibrary dock">
      <PanelHeading
        icon={icon}
        title="My garments"
        subtitle={"Library  /  " + subtitle}
      >
        <Tool
          label="Library options"
          active={expanded}
          onPress={() => expand(!expanded)}
        >
          <Ellipsis />
        </Tool>
      </PanelHeading>
      <div className="panelScroll libraryBrowse">
        {expanded && options}
        {children}
      </div>
      <div className="panelFooter">{footer}</div>
    </aside>
  );
}

function Property({ label, value }: { label: string; value: string }) {
  return (
    <div className="row between summaryProperty">
      <small>{label}</small>
      <span title={value}>{value}</span>
    </div>
  );
}

function SaveCopy({
  item,
  view,
  busy,
  run,
  saved,
  close,
  profile,
}: Props & { item: Piece; saved: () => void }) {
  const [name, rename] = useState(item.name);
  const [category, choose] = useState<string>(suggestedCategory(item.name));
  const [waiting, wait] = useState(false);
  const pending = useRef(false);
  const save = async () => {
    if (!item.visible || pending.current || busy || !name.trim()) return;
    pending.current = true;
    wait(true);
    try {
      const data = await view?.thumbnail(item.id);
      const preview = data
        ? Array.from(atob(data.slice(data.indexOf(",") + 1)), (c) =>
            c.charCodeAt(0),
          )
        : null;
      const ok = await run({
        type: "saveToLibrary",
        layer: {
          id: item.id,
          revision: item.revision,
          name: name.trim(),
          category,
          preview,
        },
      });
      if (ok) {
        saved();
      }
    } finally {
      wait(false);
      pending.current = false;
    }
  };
  const locked = busy || waiting;
  const back = item.visible ? "Cancel" : "Back to inspector";
  return (
    <LibraryPanel
      subtitle="Save copy"
      icon={item.visible ? <Save /> : <EyeOff />}
      options={
        <Button
          variant="secondary"
          size="sm"
          isDisabled={locked}
          onPress={() => rename(item.name)}
        >
          Reset name
        </Button>
      }
      footer={
        <>
          <Button
            isDisabled={locked || !item.visible || !name.trim()}
            onPress={() => void save()}
          >
            {locked && <Spinner />}Save to library
          </Button>
          <Button variant="ghost" size="sm" isDisabled={locked} onPress={close}>
            {back}
          </Button>
        </>
      }
    >
      <div className="dialogItem row" data-hidden={!item.visible || undefined}>
        <span className="closetPreview">
          <LayerThumb piece={item} view={view} ready={!busy} />
        </span>
        <div className="grow">
          <strong title={item.name}>{item.name}</strong>
          <small>
            {item.visible
              ? "Selected layer  ·  " +
                new Intl.NumberFormat("en", { notation: "compact" }).format(
                  item.faces,
                )
              : "Hidden"}
          </small>
        </div>
        {item.visible && <Check />}
      </div>
      {item.visible ? (
        <>
          <h3>Name in library</h3>
          <Input
            aria-label="Name in library"
            value={name}
            onChange={rename}
            isDisabled={locked}
            placeholder="Garment name"
            maxLength={128}
            endContent={
              name && (
                <Tool
                  disabled={locked}
                  label="Clear name"
                  onPress={() => rename("")}
                >
                  <X />
                </Tool>
              )
            }
          />
          <h3>Garment category</h3>
          <Category value={category} change={choose} disabled={locked} />
          <Property label="Reference" value={profile?.name ?? "None"} />
          <Property label="Original mesh" value="Included" />
          <Property
            label="Fit and movement"
            value={item.weighted ? "Included" : "No weights"}
          />
          <div className="infoBox">
            <Info />
            Your open project and other layers stay unchanged.
          </div>
        </>
      ) : (
        <>
          <div className="infoBox caution">
            <TriangleAlert />
            Show this layer to save a copy.
          </div>
          <Button
            size="sm"
            variant="secondary"
            isDisabled={locked}
            onPress={() =>
              void run({ type: "show", id: item.id, visible: true })
            }
          >
            <Eye /> Show layer
          </Button>
        </>
      )}
    </LibraryPanel>
  );
}

function Summary({
  card,
  active,
  select,
  archived,
  favorite,
  toggle,
}: {
  card: Card;
  active: boolean;
  select?: () => void;
  archived: boolean;
  favorite: boolean;
  toggle: () => void;
}) {
  const description = archived
    ? [card.character, card.category]
    : card.fitted
      ? [card.character, "Weighted", card.fabric ? "Cloth" : ""]
      : ["Imported", "No weights"];
  const info = (
    <>
      <Preview card={card} />
      <span className="grow">
        <strong title={card.name}>{card.name}</strong>
        <small>{description.filter(Boolean).join("  ·  ")}</small>
      </span>
    </>
  );
  return (
    <div className="dialogItem row" data-selected={active}>
      {select ? (
        <button
          className="row grow"
          type="button"
          aria-pressed={active}
          onClick={select}
        >
          {info}
        </button>
      ) : (
        info
      )}
      <Tool
        label={
          (archived ? "Restore " : favorite ? "Unfavorite " : "Favorite ") +
          card.name
        }
        onPress={toggle}
      >
        {archived ? <ArchiveRestore /> : <Heart data-favorite={favorite} />}
      </Tool>
    </div>
  );
}

type Checks = { surface: boolean; skeleton: boolean };
function Refit({
  profile,
  card,
  busy,
  go,
  close,
  summary,
}: {
  profile?: Profile;
  card: Card;
  busy: boolean;
  go: (card: Card, source?: boolean) => void;
  close: () => void;
  summary: ReactNode;
}) {
  const [checks, show] = useState<Checks | null>();
  const [attempt, retry] = useState(0);
  useEffect(() => {
    if (!card.fitted || !profile) return;
    let live = true;
    show(undefined);
    void invoke<Checks>("garment_refit", {
      key: card.key,
      target: profile.hash,
    })
      .then((result) => {
        if (live) show(result);
      })
      .catch(() => {
        if (live) show(null);
      });
    return () => {
      live = false;
    };
  }, [card.key, card.fitted, profile?.hash, attempt]);
  const reuse = card.fitted && !!profile;
  const match = !!checks?.surface && checks.skeleton;
  const check = (name: string, pass: boolean) => (
    <div className="row summaryRow" data-match={pass}>
      {pass ? <Check /> : <TriangleAlert />}
      <span className="grow">{name}</span>
      <small>{pass ? "Matches" : "Different"}</small>
    </div>
  );
  const original = (
    <Button
      variant="secondary"
      size="sm"
      isDisabled={busy}
      onPress={() => go(card, true)}
    >
      <SlidersHorizontal />
      Fit from original mesh
    </Button>
  );
  return (
    <LibraryPanel
      icon={<Shirt />}
      subtitle={reuse ? "Reuse fit" : "New fit"}
      options={
        <Button variant="secondary" size="sm" isDisabled={busy} onPress={close}>
          Back to library
        </Button>
      }
      footer={
        <>
          <Button
            isDisabled={busy || (reuse && checks === undefined)}
            onPress={() => go(card, !match)}
          >
            {match || (reuse && checks === undefined)
              ? "Fit & wear"
              : "Fit from original mesh"}
          </Button>
          <Button variant="ghost" size="sm" isDisabled={busy} onPress={close}>
            Cancel
          </Button>
        </>
      }
    >
      {summary}
      {reuse ? (
        <>
          <Property label="New body" value={profile.name} />
          {checks === undefined ? (
            <div className="row">
              <Spinner />
              Checking body and skeleton…
            </div>
          ) : checks === null ? (
            <>
              <div className="infoBox caution">
                <TriangleAlert />
                Could not verify the saved fit. Try again or fit the original
                mesh.
              </div>
              <Button
                variant="secondary"
                size="sm"
                onPress={() => retry(attempt + 1)}
              >
                <RefreshCw /> Try again
              </Button>
            </>
          ) : (
            <>
              {check("Surface topology", checks.surface)}
              {check("Skeleton order", checks.skeleton)}
              {match ? (
                <>
                  <p>
                    Review the shoulders, hips and trim in motion. The saved
                    library version is kept.
                  </p>
                  {original}
                </>
              ) : (
                <div className="infoBox caution">
                  <TriangleAlert />
                  The saved fit is incompatible. Start from the original mesh.
                </div>
              )}
            </>
          )}
        </>
      ) : (
        <>
          <div className="infoBox caution">
            <TriangleAlert />
            This piece needs a new fit. Review its original mesh and select a
            body area.
          </div>
          <Property label="Target body" value={profile?.name ?? "None"} />
        </>
      )}
    </LibraryPanel>
  );
}
export function GarmentLibrary({
  initialSave = false,
  item,
  view,
  profile,
  busy,
  close,
  add,
  run,
}: Props) {
  const [library, set] = useState<{ cards: Card[]; unavailable: number }>();
  const [fault, warn] = useState("");
  const [query, search] = useState(""),
    [filter, tab] = useState<Filter>("All");
  const [category, choose] = useState("");
  const [saving, save] = useState(initialSave ? item?.id : undefined);
  const [stamp, refresh] = useState(0);
  const [favorites, favorite] = useList("favorites");
  const [archived, archive] = useList("archived");
  const [page, show] = useState(18);
  const skipList = initialSave && !!saving;
  useEffect(() => {
    if (skipList) return;
    let active = true;
    warn("");
    set(undefined);
    void invoke<{ cards: Card[]; unavailable: number }>("garment_library")
      .then((list) => {
        if (active) set(list);
      })
      .catch((e) => {
        if (active) warn(String(e));
      });
    return () => {
      active = false;
    };
  }, [stamp, skipList]);
  useEffect(() => {
    if (saving && item?.id !== saving) save(undefined);
  }, [saving, item?.id]);
  useEffect(() => show(18), [query, filter, category]);
  const cards = browse(library?.cards ?? [], {
    query,
    filter,
    category,
    favorites,
    archived,
  });
  const [picked, pick] = useState("");
  const [review, check] = useState<Card>();
  const reset = () => {
    search("");
    tab("All");
    choose("");
    pick("");
  };
  const selected =
    cards.slice(0, page).find((c) => c.key === picked) ?? cards[0];
  const archivedView = filter === "Archive";
  const go = async (card: Card, source = false) => {
    if (
      await run({
        type: "tryOn",
        key: card.key,
        source: source || !card.fitted,
      })
    )
      close();
  };
  const summary = (c: Card, select?: () => void) => (
    <Summary
      key={c.key}
      card={c}
      active={selected?.key === c.key}
      select={select}
      archived={archivedView}
      favorite={favorites.has(c.key)}
      toggle={() => (archivedView ? archive(c.key) : favorite(c.key))}
    />
  );
  if (item && saving === item.id)
    return (
      <SaveCopy
        key={item.id}
        {...{ item, view, profile, busy, run, add }}
        close={() => (initialSave ? close() : save(undefined))}
        saved={() => {
          if (initialSave) return close();
          save(undefined);
          reset();
          refresh((s) => s + 1);
        }}
      />
    );
  if (review)
    return (
      <Refit
        key={profile?.hash}
        {...{ profile, busy, go }}
        card={review}
        summary={summary(review)}
        close={() => check(undefined)}
      />
    );
  const empty = !library?.cards.length;
  const filtered = !!query || !!category;
  const title = fault
    ? "Offline"
    : empty
      ? "This device"
      : filter !== "All"
        ? filter
        : filtered
          ? cards.length + (cards.length === 1 ? " match" : " matches")
          : cards.length + (cards.length === 1 ? " garment" : " garments");
  const icon = fault ? (
    <Folder />
  ) : archivedView ? (
    <Archive />
  ) : filter === "Favorites" ? (
    <Heart />
  ) : filtered ? (
    <Search />
  ) : (
    <Rows3 />
  );
  const action = archivedView
    ? "Restore"
    : !selected?.fitted
      ? "Set up"
      : !profile
        ? "Choose a body"
        : selected.body === profile.hash
          ? "Wear"
          : "Fit & wear";
  const fromDisk = (
    <Button variant="secondary" size="sm" isDisabled={busy} onPress={add}>
      <Plus />
      Import garment
    </Button>
  );
  const archiveAll = !filtered && filter === "All" && !empty;
  return (
    <LibraryPanel
      subtitle={title}
      icon={icon}
      options={
        <>
          {item && (
            <Button
              size="sm"
              variant="secondary"
              isDisabled={busy}
              onPress={() => save(item.id)}
            >
              <BookmarkPlus />
              Save copy
            </Button>
          )}
          {!empty && fromDisk}
        </>
      }
      footer={
        <>
          {selected && (
            <Button
              isDisabled={
                busy || (!archivedView && selected.fitted && !profile)
              }
              onPress={() => {
                if (archivedView) archive(selected.key);
                else if (!selected.fitted || selected.body !== profile?.hash)
                  check(selected);
                else void go(selected);
              }}
            >
              {action}
            </Button>
          )}
          {selected ? (
            <Button variant="ghost" size="sm" onPress={close}>
              Back to inspector
            </Button>
          ) : (
            <Button onPress={close}>Back to inspector</Button>
          )}
        </>
      }
    >
      {fault ? (
        <>
          <div className="infoBox libraryFault" role="alert" title={fault}>
            <TriangleAlert />
            <span>
              <strong>Library unavailable</strong>The local library could not be
              read. Check the drive and try again.
            </span>
          </div>
          <Button
            variant="secondary"
            size="sm"
            onPress={() => refresh((s) => s + 1)}
          >
            <RefreshCw /> Try again
          </Button>
        </>
      ) : (
        <>
          <Input
            aria-label="Search garments"
            value={query}
            onChange={search}
            placeholder={
              archivedView ? "Search archive" : "Search garments or characters"
            }
            startContent={<Search />}
            endContent={
              query && (
                <Tool label="Clear search" onPress={() => search("")}>
                  <X />
                </Tool>
              )
            }
          />
          <div className="segments">
            {(["All", "Favorites", "Archive"] as const).map((f) => (
              <Button
                key={f}
                size="sm"
                aria-pressed={filter === f}
                variant={filter === f ? "secondary" : "ghost"}
                onPress={() => tab(f)}
              >
                {f}
              </Button>
            ))}
          </div>
          <Category value={category} change={choose} filter />
          {!library ? (
            <Spinner />
          ) : empty ? (
            <>
              <h3>Build your garment library</h3>
              <p>
                Import a garment and save a copy here to use across wardrobes.
              </p>
              {fromDisk}
            </>
          ) : !cards.length ? (
            <>
              <h3>
                {filtered
                  ? "No matching garments"
                  : archiveAll
                    ? "All garments are archived"
                    : archivedView
                      ? "Your archive is empty"
                      : "No favorites yet"}
              </h3>
              <p>
                {filtered
                  ? "Try the reference character or change the garment category."
                  : archiveAll
                    ? "Restore a garment to bring it back to All."
                    : archivedView
                      ? "Use Archive to move garments here."
                      : "Select the heart on a garment to add it here."}
              </p>
              <Button
                size="sm"
                variant="secondary"
                onPress={() => {
                  reset();
                  if (archiveAll) tab("Archive");
                }}
              >
                {filtered && <X />}
                {filtered
                  ? "Clear search and filters"
                  : archiveAll
                    ? "View archive"
                    : "Show all garments"}
              </Button>
            </>
          ) : (
            <>
              {filter === "All" ? (
                <div className="libraryCards">
                  {cards.slice(0, page).map((c) => (
                    <button
                      type="button"
                      className="libraryCard"
                      key={c.key}
                      title={c.name + " · " + c.category}
                      aria-pressed={selected?.key === c.key}
                      onClick={() => pick(c.key)}
                    >
                      <Preview card={c} />
                      <span>
                        {c.name.replace(/^(?:WI|\d+)_/i, "") || c.name}
                      </span>
                    </button>
                  ))}
                </div>
              ) : (
                cards.slice(0, page).map((c) => summary(c, () => pick(c.key)))
              )}
              {cards.length > page && (
                <Button
                  size="sm"
                  variant="secondary"
                  onPress={() => show(page + 18)}
                >
                  Show more ({cards.length - page})
                </Button>
              )}
              {selected && filter === "All" && summary(selected)}
              {archivedView ? (
                <p>
                  Archived garments stay on this device. Restore them to make
                  them available in All.
                </p>
              ) : (
                selected && (
                  <div className="row equal libraryActions">
                    <Button
                      size="sm"
                      variant="secondary"
                      onPress={() => archive(selected.key)}
                    >
                      Archive
                    </Button>
                    {selected.fitted && (
                      <Button
                        size="sm"
                        variant="secondary"
                        isDisabled={busy}
                        onPress={() => void go(selected, true)}
                      >
                        Fit original
                      </Button>
                    )}
                  </div>
                )
              )}
            </>
          )}
          {!!library?.unavailable && (
            <small>{library.unavailable} unavailable library entries</small>
          )}
        </>
      )}
    </LibraryPanel>
  );
}
