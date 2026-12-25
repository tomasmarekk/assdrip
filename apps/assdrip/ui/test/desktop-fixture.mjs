// Use the built editor with the real renderer and a synthetic Rust IPC boundary.
// No installed engine, user profile, file picker or private assets are involved.
export function installBridge(scenario) {
  const callbacks = [],
    listeners = new Map();
  let maximized = false;
  const emit = (event, payload = {}) =>
    callbacks[listeners.get(event)]({ event, id: 1, payload });
  window.calls = [];
  window.dropFile = (path) =>
    emit("tauri://drag-drop", { paths: [path], position: { x: 1, y: 1 } });
  window.actions = [];
  const stub = (window.stub = {});
  // Match the native body preview header, field list, positions and triangle.
  function preview({ measurements }) {
    const fields = [
      ["Height", 172, 140, 200],
      ["Chest", 91, 70, 120],
      ["Waist", 72, 45, 115],
      ["Hip", 96, 70, 120],
      ["Across Shoulder", 40, 30, 50],
      ["Inseam", 79, 60, 98],
      ["Fat", 0.3, 0, 1],
      ["Masculine/Feminine", 0.5, 0, 1],
      ["Muscularity", 0.4, 0, 1],
    ].map((row) => [...row, measurements[row[0]] ?? row[1]]);
    const header = new TextEncoder().encode(JSON.stringify({ fields }));
    const mesh = new Uint32Array(15);
    mesh.set([2, 3, 3]);
    new Float32Array(mesh.buffer, 12, 9).set([
      -0.3, 0, 0, 0.3, 0, 0, 0, 1.72, 0,
    ]);
    mesh.set([0, 1, 2], 12);
    const payload = new Uint8Array(4 + header.length + mesh.byteLength);
    new DataView(payload.buffer).setUint32(0, header.length, true);
    payload.set(header, 4);
    payload.set(new Uint8Array(mesh.buffer), 4 + header.length);
    return payload.buffer;
  }
  const pieces = Array.from({ length: 7 }, (_, i) => ({
    id: "piece-" + i,
    name: "Layer " + i,
    visible: true,
    revision: 0,
    fit: false,
    weighted: false,
    frozen: 0,
    faces: 1,
    placement: { translation_mm: [0, 0, 0], degrees: [0, 0, 0], scale: 1 },
    warnings: [],
    materials: [
      {
        name: "Linen",
        color: [0.4, 0.4, 0.4],
        roughness: 0.5,
        metallic: 0,
        base: null,
        normal: null,
        orm: null,
      },
    ],
  }));
  const state = {
    name: "Wardrobe with a deliberately long name",
    profile: {
      name: "Sample",
      hash: "sample",
      skin: false,
      bones: 1,
      boneNames: ["root"],
      faces: 1,
    },
    pieces,
    outfits: [{ name: "Full outfit", layers: pieces.map((_, i) => i) }],
    cards: [],
    peers: [],
    clips: [],
    saved: "sample",
    dirty: true,
    clip: null,
    message: "",
    result: null,
  };
  if (scenario) {
    const { fixture, ...values } = scenario;
    Object.assign(stub, fixture);
    Object.assign(state, values);
    state.pieces = scenario.pieces.map((piece, i) => ({
      ...pieces[i],
      ...piece,
    }));
  }
  if (stub.dense) {
    // Observe the actual draw uniform, including the fallback after a
    // pause. A failed shader link or worker load never enables the grid.
    const gl = WebGL2RenderingContext.prototype;
    const find = gl.getUniformLocation,
      set = gl.uniform1i;
    const grid = new WeakSet();
    gl.getUniformLocation = function (program, name) {
      const result = find.call(this, program, name);
      if (result && name === "useMotionGrid") grid.add(result);
      return result;
    };
    gl.uniform1i = function (location, value) {
      if (grid.has(location)) stub.usingGrid = !!value;
      return set.call(this, location, value);
    };
  }
  if (stub.noGpu) {
    const context = HTMLCanvasElement.prototype.getContext;
    HTMLCanvasElement.prototype.getContext = function (type, ...args) {
      if (stub.noGpu && type.startsWith("webgl")) return null;
      return context.call(this, type, ...args);
    };
  }
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener(event, id) {
      if (listeners.get(event) === id) listeners.delete(event);
    },
  };
  window.__TAURI_INTERNALS__ = {
    metadata: {
      currentWindow: { label: "main" },
      currentWebview: { label: "main" },
    },
    transformCallback: (fn) => callbacks.push(fn) - 1,
    invoke: async (key, args) => {
      window.calls.push(key);
      switch (key) {
        case "plugin:event|unlisten":
          return;
        case "plugin:event|listen":
          listeners.set(args.event, args.handler);
          return args.handler;
        case "plugin:window|is_maximized":
          return maximized;
        case "plugin:window|toggle_maximize":
          maximized = !maximized;
          await emit("tauri://resize");
          return;
        case "plugin:window|close":
          return emit("tauri://close-requested");
        case "plugin:window|minimize":
        case "plugin:window|start_dragging":
        case "plugin:window|destroy":
          return;
        case "garment_library":
          if (stub.libraryError) throw Error("Read error");
          return { cards: stub.garments ?? [], unavailable: 0 };
        case "garment_refit":
          if (args.target !== state.profile.hash) throw Error("Stale target");
          return structuredClone(stub.compatibility);
        case "progress":
          return stub.progress ?? { stage: "", count: 0 };
        case "pick":
          return stub[args.kind] ?? null;
        case "preview_preset":
          if (stub.previewError) throw Error(stub.previewError);
          return preview(args);
        case "close_preview":
          return;
        case "stop_task":
          stub.stopped = true;
          stub.finish?.();
          return;
        case "dispatch":
          window.actions.push(args.action);
          if (args.action.type === stub.hold)
            await new Promise((resolve) => {
              stub.finish = resolve;
            });
          if (args.action.type === "inspect" && stub.source)
            return structuredClone({ ...state, result: stub.source });
          if (args.action.type === "checkOutfit") {
            if (stub.stopped) throw Error("Check cancelled.");
            const { profile, pieces } = args.action;
            const n = pieces.length;
            return structuredClone({
              ...state,
              result: {
                profile,
                pieces,
                checks: (n * (n + 1)) / 2,
                contacts: stub.stackContacts ?? [],
              },
            });
          }
          if (args.action.type === "index" && stub.inventory)
            return structuredClone({ ...state, result: stub.inventory });
          if (args.action.type === "garments" && stub.imported)
            state.pieces.push(
              ...stub.imported.map((piece, i) => ({
                ...pieces[0],
                id: "added-" + i,
                ...piece,
              })),
            );
          if (args.action.type === "tailor") {
            if (stub.stopped) throw Error("Fit cancelled.");
            const item = state.pieces.find((p) => p.id === args.action.id);
            if (["placed", "exact"].includes(args.action.pattern?.cut))
              item.placement = structuredClone(args.action.placement);
            item.fit = true;
            item.weighted = !args.action.placementOnly;
            item.clearance = args.action.ease;
            item.revision++;
          }
          if (args.action.type === "add" && stub.offer) {
            if (stub.stopped) throw Error("Import cancelled.");
            if (!args.action.quality) return { ...state, result: stub.offer };
          }
          if (args.action.type === "browseWardrobe" && stub.other)
            return structuredClone({ ...state, result: stub.other });
          if (args.action.type === "stage" && stub.stageResult)
            return structuredClone({ ...state, result: stub.stageResult });
          if (args.action.type === "report" && stub.buildResult)
            return structuredClone({ ...state, result: stub.buildResult });
          if (args.action.type === stub.reject) throw Error(stub.reason);
          if (["place", "attachRigid"].includes(args.action.type)) {
            const item = state.pieces.find((p) => p.id === args.action.id);
            item.placement = structuredClone(args.action.placement);
            item.fit = item.weighted = args.action.type === "attachRigid";
            item.revision++;
          }
          if (
            ["publish", "exchange", "share"].includes(args.action.type) &&
            stub.collection
          ) {
            if (stub.stopped) throw Error("Cancelled");
            return structuredClone({ ...state, result: stub.collection });
          }
          if (args.action.type === "transferMissing")
            state.pieces.forEach((piece) => {
              if (piece.visible || !args.action.visible_only)
                piece.weighted = true;
            });
          if (args.action.type === "show")
            state.pieces.find((p) => p.id === args.action.id).visible =
              args.action.visible;
          if (args.action.type === "saveOutfit")
            state.outfits.push({
              name: args.action.name,
              layers: state.pieces.flatMap((p, i) => (p.visible ? [i] : [])),
            });
          if (args.action.type === "forgetOutfit")
            state.outfits = state.outfits.filter(
              (o) => o.name !== args.action.name,
            );
          if (args.action.type === "wear") {
            const outfit = state.outfits.find(
              (o) => o.name === args.action.name,
            );
            state.pieces.forEach(
              (p, i) => (p.visible = outfit.layers.includes(i)),
            );
          }
          if (["setLayering", "setMaterials"].includes(args.action.type)) {
            const piece = state.pieces.find((p) => p.id === args.action.id);
            if (args.action.type === "setLayering")
              piece.layering = args.action.settings;
            else
              for (const [index, finish] of Object.entries(
                args.action.finishes,
              ))
                Object.assign(piece.materials[index], finish);
            piece.revision++;
          }
          if (args.action.type === "setFabricResponse") {
            const piece = state.pieces.find((p) => p.id === args.action.id);
            if (piece.revision !== args.action.revision)
              throw Error("Stale fabric settings");
            piece.response = args.action.settings;
            piece.revision++;
          }
          if (args.action.type === "detail") {
            const piece = state.pieces.find((p) => p.id === args.action.id);
            piece.detail = args.action.value;
            piece.revision++;
          }
          if (args.action.type === "scan") {
            if (stub.stopped) throw Error("Cancelled");
            return { ...state, result: stub.report };
          }
          if (args.action.type === "solve")
            state.pieces.find((p) => p.id === args.action.id).revision++;
          if (args.action.type === "loadMotions") {
            if (stub.stopped) throw Error("Cancelled");
            const { stock, paths, browse } = args.action;
            return {
              ...state,
              result: browse
                ? { sequences: stock ? stub.stock : stub.project }
                : { imported: paths },
            };
          }
          if (args.action.type === "presets")
            return { ...state, result: stub.presets ?? null };

          if (args.action.type === "reviewMask") {
            if (stub.stopped) throw Error("Cancelled");
            const { id, automatic, fitted } = args.action;
            const piece = state.pieces.find((p) => p.id === id);
            return {
              ...state,
              result: {
                id,
                revision: piece.revision,
                fitted,
                frames: automatic && !fitted ? state.clip.frames : 0,
                spans: automatic || piece.masked ? stub.maskSpans : [],
              },
            };
          }
          if (stub.maskSpans && args.action.type === "history")
            state.pieces[0].revision++;
          if (args.action.type === "beginBrush")
            state.brushing = args.action.id;
          if (args.action.type === "endBrush") state.brushing = null;
          if (args.action.type === "save") state.dirty = false;
          return structuredClone(state);
        case "fit_contacts":
          stub.inspection = args.request;
          return (
            stub.fitCheck ?? {
              crossings: 0,
              inside: 0,
              uncertain: 0,
              depthMm: 0,
              marked: 0,
              triangles: [],
            }
          );
        case "blocked_openings":
          return stub.blocked ?? 0;
        case "blocked_accessory":
          return stub.accessoryFaces ?? [];
        case "detail_preview":
          return Uint32Array.of(3, 0, 1, 2).buffer;
        case "body_distances": {
          if (!stub.contact) throw Error("No live surface");
          const buffer = new ArrayBuffer(36);
          new Float32Array(buffer, 0, 4).set([0, 0, 0, 1]);
          new Uint32Array(buffer, 16, 3).set([2, 2, 2]);
          return buffer;
        }
        case "accessory_preview":
        case "dress_preview":
          stub.preview = args;
          stub.lastCut = args.pattern;
          if (stub.hold === "dress_preview")
            await new Promise((resolve) => {
              stub.finish = resolve;
            });
          return new Float32Array([-0.3, 0, 0, 0.3, 0, 0, 0, 1.8, 0]).buffer;
        case "layer_preview": {
          const data = new Uint32Array(args.pieces.length * 10);
          for (let i = 0; i < data.length; i += 10) data[i] = 3;
          return data.buffer;
        }
        case "scene_data": {
          const binary =
            stub.buffers?.[
              args.image == null ? args.id : args.id + "@" + args.image
            ];
          if (binary)
            return Uint8Array.from(atob(binary), (c) => c.charCodeAt(0)).buffer;
          if (args.image != null && stub.swatches)
            return new Uint32Array([1, 1, stub.swatches[args.image]]).buffer;
          if (stub.hold === "scene_data") {
            delete stub.hold;
            await new Promise((resolve) => {
              stub.finish = resolve;
            });
          }
          if (args.id.startsWith("mask:"))
            return new Uint16Array(stub.maskSpans.flat()).buffer;
          if (args.id === "groom")
            return new Uint8Array([65, 68, 71, 49, 0]).buffer;
          if (args.id === "animation") {
            const data = new Float32Array(state.clip.frames * 16);
            for (let i = 0; i < data.length; i += 16)
              for (let j = 0; j < 16; j += 5) data[i + j] = 1;
            return data.buffer;
          }
          if (stub.split && args.id === "piece-0") {
            const data = new Uint32Array(6 + 6 * 12 + 6);
            data.set([2, 6, 6, 0, 1, 6]);
            const points = new Float32Array(data.buffer, 24, 72);
            for (let i = 0; i < 6; i++)
              points.set(
                [
                  (i < 3 ? -1 : 1) * (i % 3 === 0 ? 0.35 : 0.6),
                  i % 3 === 2 ? 1 : 0,
                  0,
                  0,
                  0,
                  1,
                  0,
                  0,
                  0,
                  0,
                  i,
                  0,
                ],
                i * 12,
              );
            data.set([0, 1, 2, 3, 5, 4], 78);
            if (stub.split === "vertical") {
              for (let i = 0; i < 6; i++) {
                points[i * 12] = i % 3 === 0 ? -0.5 : 0.5;
                points[i * 12 + 1] = [0, 0, 0.1, 0.3, 0.3, 1][i];
              }
            }
            if (stub.split === "materials") {
              const parts = new Uint32Array(data.length + 2);
              parts.set([2, 6, 6, 0, 3, 3, 0, 3]);
              parts.set(data.subarray(6), 8);
              return parts.buffer;
            }
            return data.buffer;
          }
          if (stub.dense && args.id === "piece-0") {
            const side = 160,
              n = side * side,
              count = 6 * (side - 1) ** 2;
            const data = new Uint32Array(6 + 12 * n + count + 4);
            data.set([2, n, count, 2, 1, count]);
            const verts = new Float32Array(data.buffer, 24, 12 * n);
            let j = 6 + 12 * n;
            for (let i = 0; i < n; i++) {
              const x = i % side,
                y = Math.floor(i / side);
              verts.set(
                [
                  x * 0.004 - 0.32,
                  y * 0.004,
                  -0.003,
                  0,
                  0,
                  1,
                  0,
                  0,
                  0,
                  2,
                  i,
                  0,
                ],
                12 * i,
              );
              if (x && y) {
                data.set(
                  [i - side - 1, i - side, i, i - side - 1, i, i - 1],
                  j,
                );
                j += 6;
              }
            }
            new Float32Array(data.buffer, j * 4, 4).set([0, 0.5, 0, 0.5]);
            return data.buffer;
          }
          // Version 2. Optionally reference the same four influences on all three points.
          const weights = args.id === "body" ? [] : (stub.weights ?? []);
          const data = new Uint32Array(6 + 3 * 12 + 3 + weights.length);
          data.set([2, 3, 3, weights.length / 2, 1, 3]);
          const v = new Float32Array(data.buffer, 24, 36);
          for (const [i, x, y] of [
            [0, -0.3, 0],
            [1, 0.3, 0],
            [2, 0, 1.8],
          ])
            v.set(
              [
                x,
                y,
                weights.length
                  ? 0.02
                  : args.id === "body"
                    ? (stub.bodyDepth ?? 0)
                    : 0,
                0,
                0,
                1,
                0,
                0,
                0,
                weights.length / 2,
                i,
                0,
              ],
              i * 12,
            );
          if (stub.maskSpans && args.id === "body") {
            for (let i = 0; i < 3; i++) v.set([1.25, 0.25], i * 12 + 6);
          }
          data.set([0, 1, 2], 42);
          new Float32Array(data.buffer, 45 * 4).set(weights);
          return data.buffer;
        }
        default:
          throw Error("Unexpected IPC " + key);
      }
    },
  };
}
