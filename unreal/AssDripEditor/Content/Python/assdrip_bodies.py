"""Create new Full Body captures on copies. No source character or Blueprint is edited."""
import re
from pathlib import Path
import uuid

import unreal
import assdrip_bridge as bridge

PRESETS = "/MetaHumanCharacter/Optional/Presets/"
WORK = "/Game/AssDripLab/Profiles/"
assets = unreal.EditorAssetLibrary


def presets():
    registry = unreal.AssetRegistryHelpers.get_asset_registry()
    found = registry.get_assets_by_path(PRESETS.rstrip("/"), recursive=False)
    return sorted(str(a.asset_name) for a in found
                  if str(a.asset_class_path.asset_name) == "MetaHumanCharacter"
                  and re.fullmatch(r"[A-Za-z0-9_-]+", str(a.asset_name)))


def prepare_preset(name):
    if name not in presets():
        raise ValueError("Select an installed MetaHuman Creator preset")
    return _prepare(unreal.load_asset(PRESETS + name), "Creator")


def prepare_character(character):
    if not isinstance(character, unreal.MetaHumanCharacter) or not character.get_path_name().startswith("/Game/"):
        raise ValueError("Select one saved MetaHuman Character in the project copy")
    return _prepare(character, "Custom")


def _save(asset, root):
    if (asset is None or not asset.get_path_name().startswith(root + "/")
            or not assets.save_loaded_asset(asset, only_if_is_dirty=False)):
        raise RuntimeError("Could not save the working asset in " + root)


def _prepare(source, origin):
    if not isinstance(source, unreal.MetaHumanCharacter):
        raise ValueError("A MetaHuman Character is required")
    sub = unreal.get_editor_subsystem(unreal.MetaHumanCharacterEditorSubsystem)
    if sub.is_object_added_for_editing(source) or source.get_outermost() in unreal.EditorLoadingAndSavingUtils.get_dirty_content_packages():
        raise RuntimeError("Save the source character and close its editor first")
    if bridge.probe()["capabilities"]["profile"] not in ("available", "proven"):
        raise RuntimeError("Full Body export is unavailable")
    name = re.sub(r"[^A-Za-z0-9_]", "_", source.get_name().removeprefix("MH_"))[:36] or "Body"
    root = WORK + "P_" + uuid.uuid4().hex[:16]
    if assets.does_directory_exist(root):
        raise RuntimeError("Working directory already exists")
    copy = assets.duplicate_asset(source.get_path_name(), root + "/MH_" + name)
    if not copy or not copy.get_path_name().startswith(root + "/"):
        raise RuntimeError("Could not create working character")
    collection = copy.internal_collection
    instance = collection.default_instance
    for slot in collection.get_slot_names():
        if str(slot) in ("Outfits", "SkeletalMesh"):
            instance.set_single_slot_selection(slot, unreal.MetaHumanPaletteItemKey())
    if any(str(d.selection.slot_name) in ("Outfits", "SkeletalMesh") for d in instance.get_slot_selection_data()):
        raise RuntimeError("Remove clothing from the working character before capture")
    _save(copy, root)
    if not sub.try_add_object_to_edit(copy):
        raise RuntimeError("Could not start the Creator editing session")
    try:
        def measures():
            return {str(k.name):float(k.target_measurement) for k in sub.get_body_constraints(copy)}
        before = measures()
        params = unreal.MetaHumanGeometryExportParams()
        params.full_body_skeletal_mesh = True
        # Keep Body alongside Full Body for an independent UV comparison.
        params.body_skeletal_mesh = True
        params.head_skeletal_mesh = False
        params.overwrite_existing_assets = False
        params.project_path = root + "/Source"
        unreal.MetaHumanCharacterExportBlueprintLibrary.export_geometry(copy, params)
        if measures() != before:
            raise RuntimeError("Body measurements changed during export")
    finally:
        if sub.is_object_added_for_editing(copy):
            sub.remove_object_to_edit(copy)
    mesh_path = root + "/Source/" + copy.get_name() + "_FullBody"
    standalone = unreal.load_asset(root + "/Source/" + copy.get_name() + "_Body")
    if isinstance(standalone, unreal.SkeletalMesh):
        _save(standalone, root)
    mesh = unreal.load_asset(mesh_path)
    if not isinstance(mesh, unreal.SkeletalMesh):
        raise RuntimeError("Full Body export is missing in " + root)
    original = mesh.get_editor_property("skeleton")
    skeleton_path = WORK + "Shared/SK_Working"
    if assets.does_asset_exist(skeleton_path):
        skeleton = unreal.load_asset(skeleton_path)
    else:
        skeleton = assets.duplicate_asset(original.get_path_name(), skeleton_path)
        _save(skeleton, WORK + "Shared")
    if not unreal.AssDripCapture.assign_working_skeleton(mesh, skeleton):
        # A custom rig can be captured independently even if it cannot share a size set.
        skeleton = assets.duplicate_asset(original.get_path_name(), root + "/SK_Working")
        _save(skeleton, root)
        if not unreal.AssDripCapture.assign_working_skeleton(mesh, skeleton):
            raise RuntimeError("Incompatible reference skeleton")
    _save(mesh, root)
    path = Path(bridge.capture_body(mesh_path))
    bridge._write(path.parent / "source.json", dict(
        origin=origin, character=source.get_path_name(), working=copy.get_path_name(),
        measurements=before, skeleton=skeleton.get_path_name()))
    return str(path)
