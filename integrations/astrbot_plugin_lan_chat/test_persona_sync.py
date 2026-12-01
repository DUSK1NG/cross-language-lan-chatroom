import asyncio
import importlib.util
import json
import sys
import types
import unittest
from pathlib import Path
from types import SimpleNamespace


def load_plugin():
    def module(name, **attributes):
        sys.modules[name] = types.ModuleType(name)
        sys.modules[name].__dict__.update(attributes)

    class Platform:
        def __init__(self, config, event_queue):
            self.config = config

    class Star:
        def __init__(self, context, config=None):
            self.context = context

    for name in (
        "astrbot", "astrbot.api", "astrbot.api.event", "astrbot.api.message_components",
        "astrbot.api.platform", "astrbot.api.provider", "astrbot.api.star", "astrbot.core",
        "astrbot.core.platform", "astrbot.core.platform.message_session",
    ):
        module(name)
    sys.modules["astrbot.api"].logger = SimpleNamespace(
        error=lambda *_: None, exception=lambda *_: None, info=lambda *_: None, warning=lambda *_: None
    )
    sys.modules["astrbot.api.event"].AstrMessageEvent = type("AstrMessageEvent", (), {})
    sys.modules["astrbot.api.event"].MessageChain = object
    sys.modules["astrbot.api.event"].filter = SimpleNamespace(on_llm_request=lambda: lambda fn: fn)
    sys.modules["astrbot.api.provider"].ProviderRequest = object
    sys.modules["astrbot.api.message_components"].Plain = object
    platform = sys.modules["astrbot.api.platform"]
    platform.AstrBotMessage = platform.MessageMember = platform.MessageType = object
    platform.PlatformMetadata = object
    platform.Platform = Platform
    platform.register_platform_adapter = lambda *_args, **_kwargs: lambda cls: cls
    sys.modules["astrbot.api.star"].Star = Star
    sys.modules["astrbot.core.platform.message_session"].MessageSession = object

    path = Path(__file__).with_name("main.py")
    spec = importlib.util.spec_from_file_location("lan_chat_astrbot_main", path)
    plugin = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(plugin)
    return plugin


class FakePersonaManager:
    def __init__(self):
        self.folders = []
        self.personas = [
            SimpleNamespace(persona_id="default", folder_id=None),
            SimpleNamespace(persona_id="管理员人格", folder_id=None),
        ]
        self.calls = []

    async def get_all_folders(self):
        return self.folders

    async def create_folder(self, name):
        folder = SimpleNamespace(name=name, folder_id=f"folder-{len(self.folders)}")
        self.folders.append(folder)
        return folder

    async def get_all_personas(self):
        return self.personas

    async def create_persona(self, persona_id, system_prompt, custom_error_message=None, folder_id=None):
        self.personas.append(SimpleNamespace(persona_id=persona_id, folder_id=folder_id))
        self.calls.append(("create", persona_id, system_prompt, custom_error_message, folder_id))

    async def update_persona(self, persona_id, system_prompt=None, custom_error_message=None):
        self.calls.append(("update", persona_id, system_prompt, custom_error_message))


class PersonaSyncTest(unittest.IsolatedAsyncioTestCase):
    async def test_writes_only_when_revision_changes_and_only_to_its_own_folder(self):
        plugin = load_plugin()
        manager = FakePersonaManager()
        plugin.persona_manager = manager
        platform = plugin.LanChatPlatform(
            {
                "id": "lan", "host": "h", "tls_name": "t", "username": "bot", "user_code": "botaa",
                "online": True, "password": "pass12345", "allowed_user_codes": ["alice"],
            },
            {},
            asyncio.Queue(),
        )
        revision = 1
        fetched = []

        async def server(_writer, message):
            if message["type"] == "bot_persona_index":
                return {"type": "bot_persona_index", "content": json.dumps(
                    [{"persona_id": persona_id, "revision": revision}
                     for persona_id in ("助手", "default", "管理员人格")])}
            persona_id = json.loads(message["content"])["persona_id"]
            fetched.append(persona_id)
            return {"type": "bot_persona_fetch", "revision": revision, "content": json.dumps({
                "persona_id": persona_id, "bot_user_code": "botaa",
                "system_prompt": f"提示词{revision}", "custom_error_message": "",
            })}

        platform.persona_request = server
        await platform.sync_owner_personas(None, "alice")
        await platform.sync_owner_personas(None, "alice")
        revision = 2
        await platform.sync_owner_personas(None, "alice")

        self.assertEqual(fetched.count("助手"), 2)
        self.assertEqual([folder.name for folder in manager.folders], ["LAN Chat alice"])
        self.assertEqual(manager.calls, [
            ("create", "助手", "提示词1", None, "folder-0"),
            ("update", "助手", "提示词2", None),
        ])
        self.assertNotIn(("alice", "default"), platform.persona_revisions)
        self.assertNotIn(("alice", "管理员人格"), platform.persona_revisions)


if __name__ == "__main__":
    unittest.main()
