"""Import body motion into an existing isolated AssDrip studio, without editing assets."""
import hashlib
import json
from pathlib import Path
import re
import unreal
import assdrip_bridge as bridge

ROOT = bridge._saved().parent.parent.resolve()
SCRIPT = Path(__file__).resolve()
BASE = "/MetaHumanCharacter/Optional/Animation/"
LOOPS = BASE + "UEFNAnimPreset/Locomotion"


def sequences(folder):
    registry = unreal.AssetRegistryHelpers.get_asset_registry()
    registry.scan_paths_synchronous([folder], True)
    return sorted(str(a.package_name) for a in registry.get_assets_by_path(folder, recursive=True)
                  if str(a.asset_class_path.asset_name) == "AnimSequence"
                  and str(a.package_name).startswith(folder + "/"))


def stock():
    result = {
        BASE + "TemplateAnimations/Technical_Loops/BodyROM/mhc_body_rom_body": "Body_ROM",
        BASE + "TemplateAnimations/Technical_Loops/Idle/mhc_mh001_fmn_b_idle": "Idle",
    }
    for path in sequences(LOOPS):
        name = path.split("/")[-1].removeprefix("AS_MH_Neutral_")
        result[path] = {"Walk_Loop_F": "Walk", "Run_Loop_F": "Run",
                        "Stand_Idle_Loop": "Stand"}.get(name, name)
    return result


def main():
    if (SCRIPT.parent != ROOT or not re.fullmatch(r"motions_[0-9a-f]{32}", SCRIPT.stem)
            or not re.fullmatch("Studio_[a-f0-9]{12}", ROOT.name)):
        raise RuntimeError("Expected a managed studio")
    req = json.loads(SCRIPT.with_suffix(".request").read_bytes())
    capture = req["capture"]
    if not re.fullmatch("[0-9a-f]{32}", capture):
        raise RuntimeError("Invalid body selection")
    folder = bridge._saved() / "Captures" / capture
    if bridge._ref(folder / "profile.json")["sha256"] != req["hash"]:
        raise RuntimeError("The character changed")
    result = dict(available=[], imported=[], failed=[])
    if req["stock"]:
        choices = stock()
    else:
        entries = set(sequences("/Game"))
        if not req["paths"]:
            result["available"] = sorted(entries)
        if not set(req["paths"]).issubset(entries):
            raise RuntimeError("Refresh project motions")
        choices = {p: "Game_" + re.sub("[^A-Za-z0-9_]", "_", p.split("/")[-1])[:25] + "_"
                   + hashlib.sha256(p.encode()).hexdigest()[:8] for p in req["paths"]}
    for path, label in choices.items():
        try:
            if label in req["existing"]:
                continue
            if not re.fullmatch("[A-Za-z][A-Za-z0-9_]{0,39}", label):
                raise ValueError("Invalid sequence label")
            for value in bridge.capture_sequence(capture, path, label):
                pass
            result["imported"].append(Path(value).parent.name)
            unreal.log("AssDrip captured " + label)
        except Exception as exc:
            result["failed"].append(label + " · " + str(exc))
    with SCRIPT.with_suffix(".json").open("x", encoding="utf-8") as file:
        json.dump(result, file)


main()
