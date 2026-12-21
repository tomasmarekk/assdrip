import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Button, Input, Spinner, TextField } from "@heroui/react";
import {
  Archive,
  ArchiveRestore,
  BookmarkPlus,
  Check,
  ChevronDown,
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
    <label className="categoryPicker">
      <select
        aria-label={filter ? "Filter by category" : "Garment category"}
        value={value}
        onChange={(e) => change(e.target.value)}
      >
        {filter && <option value="">All categories</option>}
        {categories.map((c) => (
          <option key={c}>{c}</option>
        ))}
      </select>
      <ChevronDown />
    </label>
  );
}

function SaveCopy({
  item,
  view,
  busy,
  run,
  saved,
}: Pick<Props, "run" | "view" | "busy"> & { item: Piece; saved: () => void }) {
  const [name, rename] = useState(item.name);
  const [category, choose] = useState<string>(suggestedCategory(item.name));
  const [expanded, expand] = useState(false),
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
            onPress={() => expand(false)}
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
          <TextField
            aria-label="Name in library"
            value={name}
            onChange={rename}
            isDisabled={busy || waiting}
          >
            <Input placeholder="Garment name" maxLength={128} />
          </TextField>
          <div className="row between">
            <Category value={category} change={choose} />
            <Button
              size="sm"
              onPress={() => void save()}
              isDisabled={!name.trim() || busy || waiting}
            >
              {busy || waiting ? (
                <Spinner className="taskSpinner" size="sm" />
              ) : (
                <Check />
              )}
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
  return (
    <aside className="right garmentLibrary">
      <div className="row between inspectorTitle">
        <h2>
          <Library />
          My garments
        </h2>
        <Tool label="Import garment from disk" disabled={busy} onPress={add}>
          <Plus />
        </Tool>
        <Tool label="Back to inspector" onPress={close}>
          <X />
        </Tool>
      </div>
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
      <div className="libraryBrowse">
        <TextField aria-label="Search garments" value={query} onChange={search}>
          <div className="librarySearch">
            <Search />
            <Input placeholder="Search garments or characters" />
            {query && (
              <Tool label="Clear search" onPress={() => search("")}>
                <X />
              </Tool>
            )}
          </div>
        </TextField>
        <div className="row between">
          <div className="row narrow">
            {(["All", "Favorites", "Archive"] as const).map((f) => (
              <Button
                key={f}
                size="sm"
                isIconOnly={f === "Archive"}
                aria-label={f}
                aria-pressed={filter === f}
                variant={filter === f ? "secondary" : "ghost"}
                onPress={() => tab(f)}
              >
                {f === "Archive" ? (
                  <Archive />
                ) : f === "Favorites" ? (
                  <>
                    <Heart />
                    Favorites
                  </>
                ) : (
                  "All"
                )}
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
          <Spinner className="taskSpinner" />
        ) : !cards.length ? (
          <div className="libraryEmpty">
            <Shirt />
            {library.cards.length === 0 ? (
              <>
                <strong>Build your garment library</strong>
                <small>
                  {item
                    ? "Save the selected layer above. You can try it on another character without finding its source file."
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
                  variant="tertiary"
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
              {cards.slice(0, page).map((c) => {
                const hidden = archived.has(c.key);
                const action = hidden
                  ? "Restore"
                  : !c.fitted
                    ? "Set up"
                    : !profile
                      ? "Choose a body"
                      : c.body === profile
                        ? "Wear"
                        : "Fit & wear";
                const toggle = () => archive(c.key);
                const disabled = busy || (!hidden && c.fitted && !profile);
                return (
                  <div key={c.key} className="libraryCard">
                    <button
                      type="button"
                      className="tryOn"
                      aria-label={action + " " + c.name}
                      title={
                        hidden
                          ? "Return to My garments"
                          : c.fitted
                            ? "Add a fitted copy as a new outer layer"
                            : "Choose body area and fit"
                      }
                      disabled={disabled}
                      onClick={() => (hidden ? toggle() : go(c))}
                    >
                      <Preview card={c} />
                      <strong title={c.name}>{c.name}</strong>
                      <small>
                        {c.category}
                        {c.character ? " · " + c.character : ""}
                      </small>
                      <span className="wear">
                        {hidden ? <ArchiveRestore /> : <Plus />}
                        {action}
                      </span>
                    </button>
                    <div className="favorite">
                      <Tool
                        label={
                          (favorites.has(c.key) ? "Unfavorite " : "Favorite ") +
                          c.name
                        }
                        active={favorites.has(c.key)}
                        onPress={() => favorite(c.key)}
                      >
                        <Heart
                          fill={favorites.has(c.key) ? "currentColor" : "none"}
                        />
                      </Tool>
                    </div>
                    <div className="cardTools">
                      {!hidden && c.fitted && (
                        <Tool
                          label={"Fit from original mesh · " + c.name}
                          disabled={busy}
                          onPress={() => go(c, true)}
                        >
                          <SlidersHorizontal />
                        </Tool>
                      )}
                      {!hidden && (
                        <Tool label={"Archive " + c.name} onPress={toggle}>
                          <Archive />
                        </Tool>
                      )}
                    </div>
                  </div>
                );
              })}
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
            <small>
              {filter === "Archive"
                ? "Restore a copy to use it again."
                : "Select a card to add a new outer layer. Use the sliders to start again from the original mesh."}
            </small>
          </>
        )}
        {!!library?.unavailable && (
          <small>{library.unavailable} unavailable library entries</small>
        )}
      </div>
    </aside>
  );
}
