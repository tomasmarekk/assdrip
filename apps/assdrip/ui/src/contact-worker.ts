import { bodyContacts, skinGuard } from "./movement.ts";
import { samplePose, cadence, fieldBudget } from "./playback.ts";
import { contactLookup } from "./contact-lookup.ts";
import type { ContactClip } from "./contact-frames.ts";

self.onmessage = (event: MessageEvent<ContactClip>) => {
  const { body, cloth, indices, names, keys, frames, fps } = event.data;
  const guard = skinGuard(cloth.verts, cloth.table, indices, undefined, names);
  const { steps, count } = cadence(fps, frames);
  if (guard?.field && guard.field.data.byteLength * count <= fieldBudget) {
    const contacts = bodyContacts(body.verts, body.table);
    const pose = new Float32Array(keys.length / frames);
    // No render vertices in the worker. Use every physical contact
    // and transfer only the scattered displacement per grid node.
    const hidden = new Uint32Array();
    // Send the clip samples first. Then refine in-between poses for
    // rapid joint motion if there is room for the second pass.
    const refine =
      fps * steps < 60 &&
      guard.field.data.byteLength * (2 * count - 1) <= fieldBudget;
    for (let pass = 0; pass <= Number(refine); pass++) {
      for (let i = pass; i <= 2 * (count - 1); i += 2) {
        samplePose(pose, keys, i / (2 * steps));
        contacts.poseBody(pose);
        guard.advance(pose, contacts, undefined, 0.007, false, hidden);
        const data = guard.field.data.slice();
        if (i === 0 && cloth.verts.length <= 12 * 1024 * 1024) {
          // Build this once alongside the solver, never clone a second copy
          // of the render lookup. Larger scans use the live path.
          const lookup = contactLookup(cloth.verts, guard.field);
          self.postMessage(
            { i, data, lookup },
            { transfer: [data.buffer, lookup.buffer] },
          );
        } else self.postMessage({ i, data }, { transfer: [data.buffer] });
      }
    }
  }
  self.postMessage(null);
};
