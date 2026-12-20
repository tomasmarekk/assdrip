"""Use the editor's wardrobe API for both new outfits and existing assets."""
from pathlib import Path
import unreal

assets = unreal.EditorAssetLibrary
registry = unreal.AssetRegistryHelpers.get_asset_registry()


def package(obj):
    return obj.get_path_name().split(".")[0]


def selected_outfits(collection):
    # Display names can repeat across package folders. Compare native keys
    # including the asset path and variation, even when two labels match.
    return [entry.selection.selected_item
            for entry in collection.default_instance.get_slot_selection_data()
            if str(entry.selection.slot_name) == "Outfits"]


def dress(source, target, items, chosen):
    if assets.does_asset_exist(target):
        raise RuntimeError("The character destination already exists")
    character = assets.duplicate_asset(source, target)
    if not character or package(character) != target:
        raise RuntimeError("Failed to duplicate the working character")
    collection = character.internal_collection
    before = selected_outfits(collection)
    keys = []
    for item in items:
        if not collection.get_item_keys_for_wardrobe_item(item):
            collection.try_add_item_from_wardrobe_item("Outfits", item)
        matches = collection.get_item_keys_for_wardrobe_item(item)
        if len(matches) != 1:
            raise RuntimeError("Could not register " + item.get_name() + " in Outfits")
        keys.append(matches[0])
    if chosen is not None:
        collection.default_instance.set_single_slot_selection("Outfits", keys[chosen])
    expected = before if chosen is None else [keys[chosen]]
    if selected_outfits(collection) != expected:
        raise RuntimeError("The selected default outfit was not retained")
    if not assets.save_loaded_asset(character, only_if_is_dirty=False):
        raise RuntimeError("Failed to save the dressed character")
    return package(character)
