"""Local editor-only capture. Invoke explicitly in the intended Unreal project."""
import hashlib
import json
import math
import os
from pathlib import Path
import re
import struct
import uuid

import unreal


def _saved():
    return Path(unreal.Paths.convert_relative_path_to_full(unreal.Paths.project_saved_dir())) / "AssDrip"


def _write(path, data):
    tmp = path.with_suffix("." + uuid.uuid4().hex + ".tmp")
    with tmp.open("xb") as f:
        f.write(json.dumps(data, ensure_ascii=False, sort_keys=True, allow_nan=False,
                           separators=(",", ":")).encode("utf-8"))
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, path)


def _identity():
    folder = _saved()
    folder.mkdir(exist_ok=True, parents=True)
    file = folder / "pairing.json"
    location = os.path.normcase(str(folder.resolve()))
    if file.exists():
        record = json.loads(file.read_bytes())
        if record["root"] != location:
            raise RuntimeError("Project moved or cloned. Pair a new project before capturing.")
    else:
        record = {"project_id": uuid.uuid4().hex, "root": location}
        _write(file, record)
    return record["project_id"]


def _ref(path):
    data = path.read_bytes()
    return dict(path=path.name, bytes=len(data), sha256=hashlib.sha256(data).hexdigest())


def missing_render_settings():
    """Report runtime values. Project configuration belongs to the project owner."""
    settings = ("r.GPUSkin.Support16BitBoneIndex",
                "r.GPUSkin.UnlimitedBoneInfluences", "r.SkinCache.CompileShaders")
    missing = [k for k in settings if unreal.SystemLibrary.get_console_variable_int_value(k) != 1]
    if not unreal.AssDripCapture.is_shader_model6_active():
        missing.append("D3D12 Shader Model 6")
    return missing


def probe():
    build = unreal.SystemLibrary.get_engine_version()
    version = re.match(r"^(5\.9\.\d+)-\d+", build)
    if not version:
        raise RuntimeError("Expected UE 5.9 with changelist")
    symbols = {
        "profile": ["AssDripCapture.capture_body", "MetaHumanCharacterExportBlueprintLibrary.export_geometry"],
        "clip": ["AnimPoseExtensions.get_anim_pose_at_time", "AnimPoseExtensions.get_bone_pose"],
        "wardrobe": ["MetaHumanWardrobeItem"],
        "mask": ["HiddenFaceMapTexture", "MetaHumanOutfitEditorPipeline",
                 "GeometryScript_AssetUtils.copy_mesh_from_skeletal_mesh", "DynamicMesh.get_triangle_u_vs"],
        "dataflow": ["DataflowScriptingSubsystem"],
        "parametric_wi": ["MetaHumanOutfitEditorPipeline", "ChaosOutfitAsset", "ChaosClothAsset"],
        "assembly": ["MetaHumanCharacterEditorSubsystem.can_build_meta_human"],
    }
    caps = dict.fromkeys(("fixed_mesh", "fixed_wi", "mask", "verification", "packaging"), "unknown")
    details = []
    for key, names in symbols.items():
        missing = []
        for name in names:
            value = unreal
            for part in name.split("."):
                value = getattr(value, part, None)
            if value is None:
                missing.append(name)
        caps[key] = "unknown" if missing else "available"
        details.append(key + (" missing Python symbols " + ", ".join(missing)
                              if missing else " symbols found, no end-to-end verification"))
    if hasattr(getattr(unreal, "AssDripCapture", None), "is_shader_model6_active"):
        missing = missing_render_settings()
        if missing:
            warning = "Check project settings and restart the editor. Missing " + ", ".join(missing)
            unreal.log_warning(warning)
            details.append(warning)
        else:
            details.append("Active SM6, skin cache, 16-bit indices and unlimited bone influences")
    report = dict(format="assdrip.probe/1", project_id=_identity(), engine=version.group(1),
                  engine_build=build, adapter_major=1, adapter_version="1.3.0",
                  capabilities=caps, details=details)
    _write(_saved() / "probe.json", report)
    return report


def capture_body(mesh_path, max_influences=8):
    """Read an exported Full Body LOD0. Never edit the source or its skeleton."""
    if max_influences not in (4, 8, 12):
        raise ValueError("Invalid garment influence budget")
    mesh = unreal.load_asset(mesh_path)
    if not isinstance(mesh, unreal.SkeletalMesh):
        raise ValueError("Select the exported Full Body Skeletal Mesh")
    report = probe()
    capture_id = uuid.uuid4().hex
    error = unreal.AssDripCapture.capture_body(mesh, capture_id)
    if error:
        raise RuntimeError(error)
    folder = _saved() / "Captures" / capture_id
    raw = json.loads((folder / "native.json").read_bytes())
    # Keep diagnostics local. They aren't part of the versioned profile.
    recovered = raw.pop("recovered_corners", 0)
    if recovered:
        unreal.log_warning("AssDrip recovered %d corner frames while reading LOD0." % recovered)
    profile = dict(format="assdrip.profile/1", origin="ue", profile_id=capture_id,
                   engine=report["engine"], engine_build=report["engine_build"],
                   to_d=[0.01, 0, 0, 0, 0, 0, 0.01, 0, 0, 0.01, 0, 0, 0, 0, 0, 1],
                   source_lod=0, mask_uv=0, max_garment_influences=max_influences,
                   mesh=_ref(folder / "body.admesh"), **raw)
    _write(folder / "profile.json", profile)
    _write(folder / "capture.json",
           dict(project_id=report["project_id"], profile=_ref(folder / "profile.json"),
                index_map=_ref(folder / "indices.bin")))
    return str(folder / "profile.json")



def _matrix(transform):
    m = transform.to_matrix()
    # Row-vector UE -> column-vector D, for a verified +Y-facing export only.
    return (m.x_plane.x, m.z_plane.x, m.y_plane.x, m.w_plane.x * .01,
            m.x_plane.z, m.z_plane.z, m.y_plane.z, m.w_plane.z * .01,
            m.x_plane.y, m.z_plane.y, m.y_plane.y, m.w_plane.y * .01)


def _current_source(capture_id):
    if not re.fullmatch("[0-9a-f]{32}", capture_id):
        raise ValueError("Invalid capture id")
    folder = _saved() / "Captures" / capture_id
    receipt = json.loads((folder / "capture.json").read_bytes())
    profile = json.loads((folder / "profile.json").read_bytes())
    current = probe()
    if (receipt["project_id"] != current["project_id"] or
            receipt["profile"] != _ref(folder / "profile.json") or
            profile["engine_build"] != current["engine_build"] or
            profile["profile_id"] != capture_id or profile["origin"] != "ue" or
            not profile["source_mesh"].startswith("/Game/")):
        raise RuntimeError("Capture no longer matches the paired project")
    mesh = unreal.load_asset(profile["source_mesh"])
    if not isinstance(mesh, unreal.SkeletalMesh):
        raise RuntimeError("Source mesh no longer available")
    # Repeat the native read. A name match alone is insufficient.
    check_id = uuid.uuid4().hex
    error = unreal.AssDripCapture.capture_body(mesh, check_id)
    if error:
        raise RuntimeError(error)
    check = _saved() / "Captures" / check_id
    raw = json.loads((check / "native.json").read_bytes())
    if (profile["mesh"] != _ref(check / "body.admesh") or
            receipt["index_map"] != _ref(check / "indices.bin") or
            any(profile[k] != raw[k] for k in ("bone_table", "source_mesh", "source_skeleton"))):
        raise RuntimeError("Stale profile. Capture a new body revision.")
    return folder, profile, receipt, mesh


def capture_sequence(capture_id, sequence_path, clip_id, fps=30):
    """Advance this iterator once per editor tick. Yields progress and finally the clip path."""
    if not re.fullmatch("[A-Za-z][A-Za-z0-9_]{0,39}", clip_id) or not isinstance(fps, int) or not 1 <= fps <= 240:
        raise ValueError("Choose a clip identifier and a rate between 1 and 240 Hz")
    folder, profile, receipt, mesh = _current_source(capture_id)
    seq = unreal.load_asset(sequence_path)
    if not isinstance(seq, unreal.AnimSequence):
        raise ValueError("Expected an AnimSequence")
    ext = unreal.AnimPoseExtensions
    space = unreal.AnimPoseSpaces.WORLD
    opt = unreal.AnimPoseEvaluationOptions()
    opt.optional_skeletal_mesh = mesh
    opt.should_retarget = True
    opt.extract_root_motion = False
    opt.incorporate_root_motion_into_pose = True
    names = [b["name"] for b in profile["bone_table"]]
    frames = math.floor(seq.get_editor_property("sequence_length") * fps + 1.e-4) + 1
    if not 1 <= frames <= 36000 or 24 + 48 * frames * len(names) > 2147483647:
        raise ValueError("Clip exceeds the v1 limit")
    base = folder / "clips"
    base.mkdir(exist_ok=True)
    target = base / uuid.uuid4().hex
    stage = target.with_suffix(".partial")
    stage.mkdir()
    poses = stage / "motion.adclip"
    with poses.open("xb") as out:
        out.write(struct.pack("<4s5I", b"ADC1", frames, len(names), fps, 1, 0))
        for i in range(frames):
            pose = ext.get_anim_pose_at_time(seq, i / fps, opt)
            if not ext.is_valid(pose):
                raise RuntimeError(f"Invalid frame {i}")
            if i == 0:
                actual = [str(n) for n in ext.get_bone_names(pose)]
                if len(actual) != len(set(actual)) or not set(names).issubset(actual):
                    raise RuntimeError("Incomplete pose bone map")
                for bone in profile["bone_table"]:
                    ref = _matrix(ext.get_ref_bone_pose(pose, bone["name"], space))
                    if max(abs(x - y) for x, y in zip(ref, bone["bind_component"])) > 1.e-5:
                        raise RuntimeError("Reference mismatch at " + bone["name"])
            for name in names:
                values = _matrix(ext.get_bone_pose(pose, name, space))
                if not all(map(math.isfinite, values)):
                    raise RuntimeError(f"Invalid pose at frame {i}, bone {name}")
                out.write(struct.pack("<12f", *values))
            yield i
        out.flush()
        os.fsync(out.fileno())
    _write(stage / "motion.json", dict(
        format="assdrip.clip/1", clip_id=clip_id, profile_sha256=receipt["profile"]["sha256"],
        poses=_ref(poses), source="ue_sequence", root="kept", frames=frames,
        rate_num=fps, rate_den=1, bones=len(names)))
    _write(stage / "source.json", dict(sequence=sequence_path, capture_id=capture_id))
    stage.rename(target)
    yield str(target / "motion.json")
