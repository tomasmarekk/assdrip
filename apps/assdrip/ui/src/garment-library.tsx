import { PanelHeading } from "./panels";
import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Button, Input, Spinner, Select } from "@assdrip/ui";
import {
  Archive,
  BookmarkPlus,
  Check,
  Heart,
  Library,
  Plus,
  Search,
  Shirt,
  SlidersHorizontal,
  X,
} from "lucide-react";
import { Tool } from "./controls";
import { LayerThumb } from "./layers";
import type { Action, Piece } from "./api";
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
  profile?: string;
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
      {card.fabric && <span>Cloth</span>}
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
}: {
  value: string;
  change: (value: string) => void;
  filter?: boolean;
}) {
  return (
    <Select
      aria-label={filter ? "Filter by category" : "Garment category"}
      items={[
        ...(filter ? [{ id: "all", label: "All categories" }] : []),
        ...categories.map((id) => ({ id, label: id })),
      ]}
      value={value || "all"}
      onChange={(v) => change(v === "all" ? "" : (v ?? ""))}
    />
  );
}

export function SaveCopy({
  initialOpen = false,
  close,
  item,
  view,
  busy,
  run,
  saved,
}: Pick<Props, "run" | "view" | "busy"> & {
  item: Piece;
  saved: () => void;
  initialOpen?: boolean;
  close?: () => void;
}) {
  const [name, rename] = useState(item.name);
  const [category, choose] = useState<string>(suggestedCategory(item.name));
  const [expanded, expand] = useState(initialOpen),
    [waiting, wait] = useState(false);
  const pending = useRef(false);
  const save = async () => {
    if (pending.current || busy || !name.trim()) return;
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
        expand(false);
        saved();
      }
    } finally {
      wait(false);
      pending.current = false;
    }
  };
  return (
    <div className="saveLayer">
      <div className="row">
        <LayerThumb piece={item} view={view} ready={!busy} />
        <div className="grow">
          <small>Selected layer</small>
          <strong title={item.name}>{item.name}</strong>
        </div>
        {expanded ? (
          <Tool
            label="Cancel library copy"
            disabled={busy || waiting}
            onPress={() => (close ? close() : expand(false))}
          >
            <X />
          </Tool>
        ) : (
          <Button
            size="sm"
            isDisabled={busy || !item.visible}
            variant="secondary"
            onPress={() => expand(true)}
          >
            <BookmarkPlus />
            Save copy
          </Button>
        )}
      </div>
      {!item.visible && <small>Show this layer to save a copy.</small>}
      {expanded && (
        <>
          <Input
            aria-label="Name in library"
            value={name}
            onChange={rename}
            isDisabled={busy || waiting}
            placeholder="Garment name"
            maxLength={128}
          />

          <div className="row between">
            <Category value={category} change={choose} />
            <Button
              size="sm"
              onPress={() => void save()}
              isDisabled={!name.trim() || busy || waiting}
            >
              {busy || waiting ? <Spinner /> : <Check />}
              Save to library
            </Button>
          </div>
          <small>
            {item.weighted
              ? "Keeps the fit, weights and cloth settings in a local copy."
              : "Keeps a local copy of the original mesh and materials for guided fitting."}{" "}
            Your project stays unchanged.
          </small>
        </>
      )}
    </div>
  );
}

export function GarmentLibrary({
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
  const [stamp, refresh] = useState(0);
  const [favorites, favorite] = useList("favorites");
  const [archived, archive] = useList("archived");
  const [page, show] = useState(18);
  useEffect(() => {
    let active = true;
    warn("");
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
  }, [stamp]);
  useEffect(() => show(18), [query, filter, category]);
  const cards = browse(library?.cards ?? [], {
    query,
    filter,
    category,
    favorites,
    archived,
  });
  const reset = () => {
    search("");
    tab("All");
    choose("");
  };
  const go = (card: Card, source = false) =>
    void run({ type: "tryOn", key: card.key, source: source || !card.fitted });
  const [picked, pick] = useState("");
  const selected =
    cards.slice(0, page).find((c) => c.key === picked) ?? cards[0];
  const hidden = !!selected && archived.has(selected.key);
  const action = hidden
    ? "Restore"
    : !selected?.fitted
      ? "Set up"
      : !profile
        ? "Choose a body"
        : selected.body === profile
          ? "Wear"
          : "Fit & wear";
  return (
    <aside className="right garmentLibrary dock">
      <PanelHeading
        icon={<Library />}
        title="My garments"
        subtitle={"Library  /  " + cards.length + " garments"}
      >
        <Tool label="Import garment from disk" disabled={busy} onPress={add}>
          <Plus />
        </Tool>
      </PanelHeading>
      <div className="panelScroll libraryBrowse">
        <Input
          aria-label="Search garments"
          value={query}
          onChange={search}
          placeholder="Search garments or characters"
          startContent={<Search />}
          endContent={
            query && (
              <Tool label="Clear search" onPress={() => search("")}>
                <X />
              </Tool>
            )
          }
        />
        <div className="stack">
          <div className="segments">
            {(["All", "Favorites", "Archive"] as const).map((f) => (
              <Button
                key={f}
                size="sm"

                aria-label={f}
                aria-pressed={filter === f}
                variant={filter === f ? "secondary" : "ghost"}
                onPress={() => tab(f)}
              >
                {f}
              </Button>
            ))}
          </div>
          <Category value={category} change={choose} filter />
        </div>
        {fault ? (
          <div className="libraryEmpty">
            <small>{fault}</small>
            <Button onPress={() => refresh((s) => s + 1)} size="sm">
              Try again
            </Button>
          </div>
        ) : !library ? (
          <Spinner />
        ) : !cards.length ? (
          <div className="libraryEmpty">
            <Shirt />
            {library.cards.length === 0 ? (
              <>
                <strong>Build your garment library</strong>
                <small>
                  {item
                    ? "Save the selected layer below. You can try it on another character without finding its source file."
                    : "Import a garment and save a copy here to use across projects."}
                </small>
                <Button
                  variant="secondary"
                  size="sm"
                  isDisabled={busy}
                  onPress={add}
                >
                  <Plus />
                  Import garment
                </Button>
              </>
            ) : (
              <>
                <strong>
                  {query || category
                    ? "No matching garments"
                    : filter === "Favorites"
                      ? "No favorites yet"
                      : filter === "Archive"
                        ? "Your archive is empty"
                        : "All garments are archived"}
                </strong>
                <Button
                  size="sm"
                  variant="secondary"
                  onPress={() => {
                    reset();
                    if (!category && !query && filter === "All") tab("Archive");
                  }}
                >
                  {!query && !category && filter === "All"
                    ? "View archive"
                    : "Show all garments"}
                </Button>
              </>
            )}
          </div>
        ) : (
          <>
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
                  <strong>{c.name}</strong>
                </button>
              ))}
            </div>
            {cards.length > page && (
              <Button
                size="sm"
                variant="secondary"
                onPress={() => show(page + 18)}
              >
                Show more ({cards.length - page})
              </Button>
            )}
            {selected && (
              <>
                <div className="librarySelection row">
                  <Preview key={selected.key} card={selected} />
                  <div className="grow">
                    <strong>{selected.name}</strong>
                    <small>
                      {selected.character || selected.category} ·{" "}
                      {selected.fitted ? "Fitted" : "Source"}
                      {selected.fabric ? " · Cloth" : ""}
                    </small>
                  </div>
                  <Tool
                    label={
                      (favorites.has(selected.key)
                        ? "Unfavorite "
                        : "Favorite ") + selected.name
                    }
                    onPress={() => favorite(selected.key)}
                  >
                    <Heart
                      fill={
                        favorites.has(selected.key) ? "currentColor" : "none"
                      }
                    />
                  </Tool>
                </div>
                {!hidden && (
                  <div className="row equal">
                    <Button
                      size="sm"
                      variant="secondary"
                      onPress={() => archive(selected.key)}
                    >
                      <Archive />
                      Archive
                    </Button>
                    {selected.fitted && (
                      <Button
                        size="sm"
                        variant="secondary"
                        isDisabled={busy}
                        onPress={() => go(selected, true)}
                      >
                        <SlidersHorizontal />
                        Fit original
                      </Button>
                    )}
                  </div>
                )}
              </>
            )}
          </>
        )}
        {!!library?.unavailable && (
          <small>{library.unavailable} unavailable library entries</small>
        )}
        {item && (
          <SaveCopy
            key={item.id}
            {...{ view, item, busy, run }}
            saved={() => {
              reset();
              refresh((s) => s + 1);
            }}
          />
        )}
      </div>
      <div className="panelFooter">
        {selected && (
          <Button
            isDisabled={busy || (!hidden && selected.fitted && !profile)}
            onPress={() => (hidden ? archive(selected.key) : go(selected))}
          >
            {action}
          </Button>
        )}
        <Button variant="ghost" size="sm" onPress={close}>
          Back to inspector
        </Button>
      </div>
    </aside>
  );
}
