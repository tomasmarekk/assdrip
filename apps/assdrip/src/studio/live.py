"""One private Unreal process for the lifetime of the body editor."""
import base64
import json
import re
import struct
import time
import traceback
from pathlib import Path
import unreal
import assdrip_bodies as bodies

ROOT = Path(unreal.Paths.convert_relative_path_to_full(unreal.Paths.project_dir())).resolve()
SUB = unreal.get_editor_subsystem(unreal.MetaHumanCharacterEditorSubsystem)


def open_preset(name):
    if name not in bodies.presets():
        raise ValueError("This preset is no longer installed.")
    dest = "/Game/AssDripLab/Preview/P_" + name.replace("-", "_")
    avatar = unreal.EditorAssetLibrary.duplicate_asset(bodies.PRESETS + name, dest)
    if not avatar or not avatar.get_path_name().startswith("/Game/AssDripLab/Preview/"):
        raise ValueError("Could not copy the MetaHuman for preview.")
    return avatar


def sample(avatar, defaults, values):
    items = {str(c.name): c.copy() for c in defaults}
    for key, value in values.items():
        constraint = items[key]
        constraint.is_active = True
        constraint.target_measurement = float(value)
    if values:
        SUB.set_body_constraints(avatar, list(items.values()))
    current = {str(c.name): float(c.target_measurement) for c in SUB.get_body_constraints(avatar)}
    fields = [[str(c.name), float(c.target_measurement), float(c.min_measurement), float(c.max_measurement), current[str(c.name)]] for c in defaults]
    raw = unreal.AssDripCapture.preview_body(avatar)
    if not raw:
        raise ValueError("The editor could not evaluate this preset.")
    return {"fields": fields}, base64.b64decode(raw)


def main():
    if not re.fullmatch("Studio_[a-f0-9]{12}", ROOT.name) or Path(__file__).resolve().parent != ROOT:
        raise RuntimeError("Expected an isolated studio")
    copies = {}
    deadline = time.monotonic() + 180
    active = None
    defaults = []
    last = None
    while not (ROOT / "close").exists() and time.monotonic() < deadline:
        path = ROOT / "preview.json"
        if not path.exists():
            time.sleep(0.012)
            continue
        try:
            request = json.loads(path.read_bytes())
            path.unlink()
            name = request["preset"]
            values = request["measurements"]
            if name != last or not values:
                if active:
                    SUB.remove_object_to_edit(active)
                    active = None
                if name not in copies:
                    copies[name] = open_preset(name)
                avatar = copies[name]
                if not SUB.try_add_object_to_edit(avatar):
                    raise ValueError("Could not open body editing.")
                active = avatar
                defaults = SUB.get_body_constraints(active)
                last = name
            info, raw = sample(active, defaults, values)
        except Exception as exc:
            unreal.log_warning(traceback.format_exc())
            info, raw = {"error": str(exc)}, b""
            last = None
        header = json.dumps(info, allow_nan=False).encode()
        tmp = ROOT / "response.tmp"
        tmp.write_bytes(struct.pack("<I", len(header)) + header + raw)
        tmp.replace(ROOT / "preview.bin")
        deadline = time.monotonic() + 180
    if active:
        SUB.remove_object_to_edit(active)


main()
