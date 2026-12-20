"""FBX exchange for a reference body. Runs inside the data-only index copy."""
import traceback


def export_fbx(asset, filename):
    target = project / filename
    task = unreal.AssetExportTask()
    task.object = asset
    task.filename = str(target)
    task.automated = True
    task.prompt = False
    task.replace_identical = False
    options = unreal.FbxExportOption()
    for key in ("ascii", "level_of_detail", "force_front_x_axis", "export_morph_targets",
                "export_preview_mesh", "collision"):
        options.set_editor_property(key, False)
    task.options = options
    if not unreal.Exporter.run_asset_export_task(task) or not target.is_file():
        raise ValueError("Unreal could not export " + asset.get_path_name())


def read_reference(selection):
    types = {row["path"]: row["kind"] for row in rows}
    body, motion = selection["body"], selection.get("motion")
    if types.get(body) != "SkeletalMesh":
        raise ValueError("Refresh the body selection.")
    mesh = unreal.load_asset(body)
    skeleton = mesh.get_editor_property("skeleton")
    if not skeleton or not skeleton.get_path_name().startswith("/Game/"):
        raise ValueError("Select a body with its own project skeleton.")
    info = dict(mesh=mesh.get_path_name(), skeleton=skeleton.get_path_name())
    export_fbx(mesh, "reference.fbx")
    if motion:
        if types.get(motion) != "AnimSequence":
            raise ValueError("Refresh the motion selection.")
        clip = unreal.load_asset(motion)
        if clip.get_editor_property("skeleton") != skeleton:
            raise ValueError("Use an animation with the same skeleton as the body.")
        export_fbx(clip, "motion.fbx")
        info["motion"] = motion
    return info


if (project / "reference.request").is_file():
    try:
        info = read_reference(json.loads((project / "reference.request").read_bytes()))
    except Exception as error:
        info = dict(error=str(error))
        unreal.log_warning(traceback.format_exc())
    with (project / "reference.json").open("x", encoding="utf-8") as file:
        json.dump(info, file)
