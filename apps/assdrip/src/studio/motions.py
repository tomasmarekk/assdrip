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
TEMPLATES = BASE + "TemplateAnimations"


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
    # Expression loops also ship a separate, full body performance. Use
    # only the body track, never the paired face rig or a facial pose.
    for path in sequences(TEMPLATES):
        relative = path.removeprefix(TEMPLATES + "/").split("/")
        if len(relative) != 3 or "_b_" not in relative[-1]:
            continue
        group, take, _ = relative
        if group == "Expression_Loops" and re.fullmatch("[A-Za-z0-9_]{1,29}", take):
            result[path] = "Expression_" + take
        elif group == "Technical_Loops" and take == "FaceROM":
            result[path] = "Face_ROM_Body"
    return result


def project_label(path):
    name = re.sub("[^A-Za-z0-9_]", "_", path.split("/")[-1])[:25]
    return "Game_" + name + "_" + hashlib.sha256(path.encode()).hexdigest()[:8]


def check_pose(path, profile, mesh):
    """Match the first-pose checks in capture_sequence without writing a clip."""
    sequence = unreal.load_asset(path)
    if not isinstance(sequence, unreal.AnimSequence):
        return "missing"
    opt = unreal.AnimPoseEvaluationOptions()
    opt.optional_skeletal_mesh = mesh
    opt.should_retarget = True
    opt.extract_root_motion = False
    opt.incorporate_root_motion_into_pose = True
    ext = unreal.AnimPoseExtensions
    pose = ext.get_anim_pose_at_time(sequence, 0.0, opt)
    if not ext.is_valid(pose):
        return "invalid"
    names = [str(n) for n in ext.get_bone_names(pose)]
    unique = set(names)
    if len(names) != len(unique):
        return "invalid"
    for bone in profile["bone_table"]:
        if bone["name"] not in unique:
            return "mismatch"
        ref = bridge._matrix(ext.get_ref_bone_pose(pose, bone["name"], unreal.AnimPoseSpaces.WORLD))
        if max(abs(x - y) for x, y in zip(ref, bone["bind_component"])) > 1.e-5:
            return "mismatch"
    return "compatible"


def browse(capture, choices, existing, stock):
    # A project may contain thousands of sequences. Avoid loading the entire
    # game into memory. Unchecked entries are validated on explicit import.
    probe = stock or len(choices) <= 64
    if probe:
        _, profile, _, mesh = bridge._current_source(capture)
    rows = []
    for path, label in choices.items():
        state = "unchecked"
        if label in existing:
            state = "existing"
        elif probe:
            try:
                state = check_pose(path, profile, mesh)
            except Exception as exc:
                unreal.log_warning(f"AssDrip could not sample {label}: {exc}")
        rows.append(dict(path=path, name=label if stock else path.split("/")[-1], status=state))
    return rows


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
        choices = {p: project_label(p) for p in sequences("/Game")}
    paths = req["paths"]
    if not set(paths).issubset(choices):
        raise RuntimeError("Refresh the motion list")
    if req["browse"] or (not req["stock"] and not paths):
        result["available"] = list(choices)
        result["sequences"] = browse(capture, choices, req["existing"], req["stock"])
        paths = []
    elif req["stock"] and not paths:
        paths = list(choices)
    for index, path in enumerate(paths):
        label = choices[path]
        if label in req["existing"]:
            continue
        # On Windows the polling reader can hold a sharing lock on the
        # progress file. A missed progress tick must not abort the capture.
        try:
            bridge._write(SCRIPT.with_suffix(".progress"), dict(index=index, label=label))
        except PermissionError as exc:
            unreal.log_warning(f"AssDrip could not update motion progress: {exc}")
        try:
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
