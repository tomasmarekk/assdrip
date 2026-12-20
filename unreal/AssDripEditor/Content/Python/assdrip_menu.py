"""AssDrip tools for the intended Unreal Editor project copy."""
from pathlib import Path
import re

import unreal
import assdrip_bridge as bridge
import assdrip_bodies as bodies

_owner = "AssDripEditor"
_tick = None
_active = None


def _notice(message):
    unreal.EditorDialog.show_message("AssDrip", str(message), unreal.AppMsgType.OK)


def _confirm(action):
    folder = unreal.Paths.convert_relative_path_to_full(unreal.Paths.project_dir())
    question = action + "\n\nUse this test project?\n" + folder
    return unreal.EditorDialog.show_message("AssDrip", question, unreal.AppMsgType.YES_NO) == unreal.AppReturnType.YES


def _selected(kind):
    items = unreal.EditorUtilityLibrary.get_selected_assets()
    if len(items) != 1 or not isinstance(items[0], kind):
        raise ValueError("Select exactly one " + kind.__name__ + " in the Content Browser.")
    return items[0]


def _begin_clip(capture, path, slug):
    global _tick
    if _tick is not None:
        raise RuntimeError("An animation capture is already running")
    steps = bridge.capture_sequence(capture, path, slug)

    def advance(_delta):
        global _tick
        message = None
        try:
            for _ in range(4):
                value = next(steps)
                if isinstance(value, str):
                    message = "Add this clip to the same body in AssDrip.\n\n" + value
                    break
        except Exception as exc:
            message = "Animation capture failed. " + str(exc)
        if message is not None:
            unreal.unregister_slate_post_tick_callback(_tick)
            _tick = None
            steps.close()
            _notice(message)
    _tick = unreal.register_slate_post_tick_callback(advance)


def _pending():
    root = bridge._saved() / "jobs"
    if not root.is_dir():
        return []
    return sorted(p.name for p in root.iterdir()
                  if re.fullmatch("[0-9a-f]{32}", p.name) and (p/"manifest.json").is_file()
                  and not (p/"result.json").exists())


def run(action, value=""):
    global _active
    try:
        if action == "check":
            report = bridge.probe()
            _notice(report["engine_build"] + "\n\n" + "\n".join(report["details"]))
        elif action in ("preset", "custom"):
            source = _selected(unreal.MetaHumanCharacter) if action == "custom" else None
            name = source.get_name() if source else value
            if _confirm("Make a new Full Body copy of " + name + " under /Game/AssDripLab/Profiles."):
                file = bodies.prepare_character(source) if source else bodies.prepare_preset(name)
                _active = Path(file).parent.name
                _notice("In AssDrip, open this profile using " +
                        ("Import My MetaHuman" if source else "Add preset") +
                        ".\n\n" + file + "\n\nSelect an Anim Sequence and capture it for this body from the same menu.")
        elif action == "clip":
            if _active is None:
                raise ValueError("Capture a body in this editor session first.")
            sequence = _selected(unreal.AnimSequence)
            slug = re.sub("[^A-Za-z0-9_]", "_", sequence.get_name())
            if not re.match("[a-zA-Z]", slug):
                slug = "Clip_" + slug
            _begin_clip(_active, sequence.get_path_name(), slug[:40])
        elif action == "job":
            import assdrip_trial
            pending = _pending()
            if not pending:
                raise ValueError("No pending AssDrip test jobs in this project.")
            if len(pending) > 1:
                raise ValueError("Multiple jobs are pending. Use the Python command shown in your AssDrip job report.")
            request = bridge._saved() / "jobs" / pending[0]
            job = assdrip_trial.decode(assdrip_trial._read(request, "manifest.json", 16 << 20))
            slug = assdrip_trial._slug(job["garment_slug"])
            if _confirm("Build " + slug + " with UE-generated weights under /Game/AssDrip/Builds?"):
                result = assdrip_trial.load_assdrip_job(pending[0])
                _notice("Open this UE result in AssDrip for status and outstanding checks.\n\n" + result)
    except Exception as exc:
        _notice(str(exc))


def install():
    menus = unreal.ToolMenus.get()
    tools = menus.extend_menu("LevelEditor.MainMenu.Tools")
    panel = tools.add_sub_menu(_owner, "AssDrip", "AssDrip", "AssDrip")
    catalog = panel.add_sub_menu(_owner, "Bodies", "Creator", "Body Presets")

    def add(target, label, action, value=""):
        entry = unreal.ToolMenuEntry(name="AssDrip_" + action + value,
                                     type=unreal.MultiBlockType.MENU_ENTRY)
        entry.set_label(label)
        entry.set_string_command(unreal.ToolMenuStringCommandType.PYTHON, "",
                                 f"import assdrip_menu; assdrip_menu.run({action!r}, {value!r})")
        target.add_menu_entry("Actions", entry)
    for name in bodies.presets():
        add(catalog, name, "preset", name)
    add(panel, "Check project settings", "check")
    add(panel, "Capture selected MetaHuman", "custom")
    add(panel, "Capture animation for last body", "clip")
    add(panel, "Build pending test job", "job")
    menus.refresh_all_widgets()


def defer_install():
    def on_ready(_delta):
        if unreal.AssetRegistryHelpers.get_asset_registry().is_loading_assets():
            return
        unreal.unregister_slate_post_tick_callback(handle)
        install()

    handle = unreal.register_slate_post_tick_callback(on_ready)
