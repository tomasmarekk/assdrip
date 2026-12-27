"""Attach existing native Wardrobe Items to duplicates in the temporary project."""
import json
import re
import traceback


def share():
    folder = Path(unreal.Paths.convert_relative_path_to_full(unreal.Paths.project_dir())).resolve()
    if not (folder / "Share.uproject").is_file() or not re.fullmatch("Share-[0-9a-f]{32}", folder.name):
        raise RuntimeError("Expected a private wardrobe copy")
    request = json.loads((folder / "share.json").read_bytes())
    if folder.name != "Share-" + request["id"]:
        raise RuntimeError("Unexpected working directory")
    result = folder / "collection.json"
    try:
        registry.scan_paths_synchronous(["/Game"], True)
        if not hasattr(unreal, "MetaHumanWardrobeItem") or not hasattr(unreal, "MetaHumanCharacter"):
            raise RuntimeError("This editor does not support native MetaHuman Wardrobe Items.")
        items = []
        for path in request["items"]:
            item = unreal.load_asset(path)
            if not isinstance(item, unreal.MetaHumanWardrobeItem) or package(item) != path:
                raise RuntimeError("Wardrobe item unavailable. Scan again. " + path)
            items.append(item)
        characters = []
        for i, path in enumerate(request["characters"], 1):
            character = unreal.load_asset(path)
            if not isinstance(character, unreal.MetaHumanCharacter) or package(character) != path:
                raise RuntimeError("MetaHuman character unavailable. Scan again. " + path)
            label = re.sub("[^A-Za-z0-9_]", "", character.get_name())[:48] or "Character"
            target = "/Game/AssDrip/Characters/C_" + request["id"][:16] + "/MH_%d_" % i + label
            characters.append(dress(path, target, items, request["active"]))
        info = dict(characters=characters, wardrobe=request["items"], active=request["active"],
                    packages=dependencies(characters + request["items"]))
    except Exception as exc:
        unreal.log_warning(traceback.format_exc())
        info = dict(error=str(exc))
    with result.open("x", encoding="utf-8") as file:
        json.dump(info, file)


share()
