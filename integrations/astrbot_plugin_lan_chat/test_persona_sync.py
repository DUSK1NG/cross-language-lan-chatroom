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
        "astrbot.api.platform", "astrbot.api.star", "astrbot.core",
        "astrbot.core.platform", "astrbot.core.platform.message_session",
    ):
        module(name)
    sys.modules["astrbot.api"].logger = SimpleNamespace(
        error=lambda *_: None, exception=lambda *_: None, info=lambda *_: None, warning=lambda *_: None
    )
    sys.modules["astrbot.api.event"].AstrMessageEvent = type("AstrMessageEvent", (), {})
    sys.modules["astrbot.api.event"].MessageChain = object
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
        self.personas = []
        self.calls = []

    async def get_all_personas(self):
        return [SimpleNamespace(persona_id=persona_id) for persona_id in self.personas]

    async def create_persona(self, persona_id, system_prompt, custom_error_message=None):
        self.personas.append(persona_id)
        self.calls.append(("create", persona_id, system_prompt, custom_error_message))

    async def update_persona(self, persona_id, system_prompt=None, custom_error_message=None):
        self.calls.append(("update", persona_id, system_prompt, custom_error_message))


class PersonaSyncTest(unittest.IsolatedAsyncioTestCase):
    async def test_writes_only_when_revision_changes(self):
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
        fetches = 0

        async def server(_writer, message):
            nonlocal fetches
            if message["type"] == "bot_persona_index":
                return {"type": "bot_persona_index", "content": json.dumps(
                    [{"persona_id": "助手", "revision": revision}])}
            fetches += 1
            return {"type": "bot_persona_fetch", "revision": revision, "content": json.dumps({
                "persona_id": "助手", "bot_user_code": "botaa",
                "system_prompt": f"提示词{revision}", "custom_error_message": "",
            })}

        platform.persona_request = server
        await platform.sync_owner_personas(None, "alice")
        await platform.sync_owner_personas(None, "alice")
        revision = 2
        await platform.sync_owner_personas(None, "alice")

        self.assertEqual(fetches, 2)
        self.assertEqual(manager.calls, [
            ("create", "助手", "提示词1", None),
            ("update", "助手", "提示词2", None),
        ])


if __name__ == "__main__":
    unittest.main()
