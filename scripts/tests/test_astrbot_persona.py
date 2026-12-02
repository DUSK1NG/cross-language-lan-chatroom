import importlib.util
import sys
import types
import unittest
from pathlib import Path
from unittest.mock import Mock, patch


class Event:
    def __init__(self, *_):
        self.extras = {}

    def get_extra(self, key):
        return self.extras.get(key)

    def set_extra(self, key, value):
        self.extras[key] = value


class Star:
    def __init__(self, context, config=None):
        self.context = context


class Platform:
    def __init__(self, config, events):
        self.config = config
        self.events = events

    def commit_event(self, event):
        self.events.append(event)


def load_adapter():
    def decorator(*args, **kwargs):
        return lambda obj: obj

    namespace = types.SimpleNamespace
    modules = {
        "astrbot": types.ModuleType("astrbot"),
        "astrbot.api": namespace(logger=Mock()),
        "astrbot.api.event": namespace(
            AstrMessageEvent=Event, MessageChain=object,
            filter=namespace(on_llm_request=decorator),
        ),
        "astrbot.api.message_components": namespace(Plain=namespace),
        "astrbot.api.platform": namespace(
            AstrBotMessage=namespace, MessageMember=namespace,
            MessageType=namespace(FRIEND_MESSAGE="friend", GROUP_MESSAGE="group"),
            Platform=Platform, PlatformMetadata=namespace,
            register_platform_adapter=decorator,
        ),
        "astrbot.api.provider": namespace(ProviderRequest=namespace),
        "astrbot.api.star": namespace(Star=Star),
        "astrbot.core.platform.message_session": namespace(MessageSession=object),
    }
    path = Path(__file__).resolve().parents[2] / "integrations/astrbot_plugin_lan_chat/main.py"
    spec = importlib.util.spec_from_file_location("lanchat_adapter_under_test", path)
    module = importlib.util.module_from_spec(spec)
    with patch.dict(sys.modules, modules):
        spec.loader.exec_module(module)
    return module


class PersonaTests(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.adapter = load_adapter()
        self.personas = {
            "default": {"prompt": "original persona"},
            "工作助手": {"prompt": "answer in short sentences", "custom_error_message": "请重试"},
            "another": {"prompt": "answer with examples"},
        }
        context = types.SimpleNamespace(
            persona_manager=types.SimpleNamespace(get_persona_v3_by_id=self.personas.get),
        )
        self.plugin = self.adapter.LanChatPlugin(context)

    async def request(self, overrides=None, online=True, persona_section=None):
        events = []
        platform = self.adapter.LanChatPlatform({
            "id": "lanchat", "host": "example.invalid", "tls_name": "example.invalid",
            "user_code": "BOT001", "username": "Bot", "online": online,
            "allowed_user_codes": ["Alice"], "password": "test-fixture",
        }, {}, events)
        accepted = platform.receive({
            "type": "private_chat", "target_user_code": "BOT001", "user_code": "Alice",
            "username": "Alice", "message_id": "dm1", "content": "hello", **(overrides or {}),
        })
        self.assertTrue(accepted)
        event, = events
        event.set_extra("_trace_persona_id", "default")
        event.set_extra("persona_custom_error_message", "default error")
        if persona_section is None:
            persona_section = "\n# Persona Instructions\n\noriginal persona\n"
        req = types.SimpleNamespace(
            prompt="hello", system_prompt=f"safety{persona_section}policy",
        )
        await self.plugin.apply_online_persona(event, req)
        return event, req

    async def test_online_private_message_applies_saved_persona(self):
        for kind in ("private_chat", "offline_message"):
            with self.subTest(kind=kind):
                event, req = await self.request({"type": kind, "bot_persona_id": "工作助手"})
                self.assertEqual(req.prompt, "hello")
                self.assertEqual(
                    req.system_prompt,
                    "safety\n# Persona Instructions\n\nanswer in short sentences\npolicy",
                )
                self.assertEqual(event.get_extra("persona_custom_error_message"), "请重试")

    async def test_tagged_persona_section_is_replaced_in_place(self):
        _, req = await self.request(
            {"bot_persona_id": "工作助手"},
            persona_section="\n<persona_instructions>\noriginal persona\n</persona_instructions>\n",
        )
        self.assertEqual(
            req.system_prompt,
            "safety\n<persona_instructions>\nanswer in short sentences\n</persona_instructions>\npolicy",
        )

    async def test_persona_changes_only_this_request(self):
        _, req = await self.request({"bot_persona_id": "工作助手"})
        self.assertIn("answer in short sentences", req.system_prompt)
        event, req = await self.request({"bot_persona_id": "another"})
        self.assertIn("answer with examples", req.system_prompt)
        self.assertNotIn("answer in short sentences", req.system_prompt)
        self.assertIsNone(event.get_extra("persona_custom_error_message"))

    async def test_unset_unknown_or_lan_persona_leaves_default_intact(self):
        for selection, online in [({}, True), ({"bot_persona_id": "missing"}, True),
                                  ({"bot_persona_id": "工作助手"}, False)]:
            with self.subTest(selection=selection, online=online):
                event, req = await self.request(selection, online=online)
                self.assertIn("original persona", req.system_prompt)
                self.assertEqual(event.get_extra("persona_custom_error_message"), "default error")


if __name__ == "__main__":
    unittest.main()
