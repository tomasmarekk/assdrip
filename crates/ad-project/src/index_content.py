"""Run in the throwaway inventory project, with no imported code or configuration."""
from pathlib import Path
import json
import unreal

project = Path(unreal.Paths.convert_relative_path_to_full(unreal.Paths.project_dir())).resolve()
if not (project / "AssDripIndex.uproject").is_file() or not (project / "index.request").is_file():
    raise RuntimeError("Expected a private AssDrip inventory directory")

registry = unreal.AssetRegistryHelpers.get_asset_registry()
registry.scan_paths_synchronous(["/Game"], True)
assets = registry.get_assets_by_path("/Game", recursive=True)
rows = []
thumbnail = getattr(getattr(unreal, "AssDripCapture", None), "package_thumbnail", None)
remaining = 64 << 20
for item in assets:
    path = str(item.package_name)
    if not path.startswith("/Game/"):
        continue
    # In 5.0 asset_class is a Name. In newer engines use the class path.
    kind = str(item.asset_class_path.asset_name if hasattr(item, "asset_class_path") else item.asset_class)
    if kind in {"MetaHumanCharacter", "MetaHumanWardrobeItem", "MetaHumanCharacterPalette",
                "MetaHumanCollection", "ChaosClothAsset", "ChaosOutfitAsset", "ClothingAssetCommon",
                "SkeletalMesh", "StaticMesh", "Blueprint", "AnimSequence", "GroomAsset"}:
        row = dict(kind=kind, path=path, name=str(item.asset_name))
        if thumbnail and kind != "AnimSequence" and remaining > 0:
            image = thumbnail(item)
            if image and len(image) <= min(remaining, 80 << 10):
                row["thumbnail"] = image
                remaining -= len(image)
        rows.append(row)
with (project / "index.json").open("x", encoding="utf-8") as file:
    json.dump(dict(engine=unreal.SystemLibrary.get_engine_version(),
                   count=len(assets), assets=sorted(rows, key=lambda a: a["path"])), file)

if (project / "collect.json").is_file():
    selected = json.loads((project / "collect.json").read_bytes())
    available = {r["path"] for r in rows if r["kind"] == "MetaHumanWardrobeItem"}
    if not selected or not set(selected).issubset(available):
        raise ValueError("The selected wardrobe changed. Scan the project again.")
    with (project / "packages.json").open("x", encoding="utf-8") as file:
        json.dump(dependencies(selected), file)
