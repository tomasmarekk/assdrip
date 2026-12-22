// Use the built editor with the real renderer and a synthetic Rust IPC boundary.
// No installed engine, user profile, file picker or private assets are involved.
export function installBridge(scenario) {
  const callbacks = [],
    listeners = new Map();
  let maximized = false;
  const emit = (event) =>
    callbacks[listeners.get(event)]({ event, id: 1, payload: {} });
  window.calls = [];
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
    Object.assign(state, scenario);
    state.pieces = scenario.pieces.map((piece, i) => ({
      ...pieces[i],
      ...piece,
    }));
  }
  window.__TAURI_INTERNALS__ = {
    metadata: {
      currentWindow: { label: "main" },
      currentWebview: { label: "main" },
    },
    transformCallback: (fn) => callbacks.push(fn) - 1,
    invoke: async (key, args) => {
      window.calls.push(key);
      switch (key) {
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
        case "progress":
          return { stage: "", count: 0 };
        case "dispatch":
          if (args.action.type === "beginBrush")
            state.brushing = args.action.id;
          if (args.action.type === "endBrush") state.brushing = null;
          if (args.action.type === "save") state.dirty = false;
          return structuredClone(state);
        case "dress_preview":
          return new Float32Array([-0.3, 0, 0, 0.3, 0, 0, 0, 1.8, 0]).buffer;
        case "layer_preview": {
          const data = new Uint32Array(args.pieces.length * 10);
          for (let i = 0; i < data.length; i += 10) data[i] = 3;
          return data.buffer;
        }
        case "scene_data": {
          if (args.id === "animation") {
            const data = new Float32Array(state.clip.frames * 16);
            for (let i = 0; i < data.length; i += 16)
              for (let j = 0; j < 16; j += 5) data[i + j] = 1;
            return data.buffer;
          }
          // Version 2, three vertices, one triangle, no weights.
          const data = new Uint32Array(6 + 3 * 12 + 3);
          data.set([2, 3, 3, 0, 1, 3]);
          const v = new Float32Array(data.buffer, 24, 36);
          for (const [i, x, y] of [
            [0, -0.3, 0],
            [1, 0.3, 0],
            [2, 0, 1.8],
          ])
            v.set([x, y, 0, 0, 0, 1, 0, 0, 0, 0, i, 0], i * 12);
          data.set([0, 1, 2], 42);
          return data.buffer;
        }
        default:
          throw Error("Unexpected IPC " + key);
      }
    },
  };
}
