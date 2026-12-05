import asyncio
import base64
import importlib.util
import json
import sys
import tempfile
import types
import unittest
from pathlib import Path
from types import SimpleNamespace


class FakePlain:
    def __init__(self, text=""):
        self.text = text


class FakeAt:
    def __init__(self, qq="", name=""):
        self.qq = qq
        self.name = name


class FakeReply:
    def __init__(self, id="", text=""):
        self.id = id
        self.text = text


class FakeImage:
    def __init__(self, file=""):
        self.file = file

    @classmethod
    def fromFileSystem(cls, path):
        return cls(file=path)


class FakeFile:
    def __init__(self, name="", file=""):
        self.name = name
        self.file = file


def load_plugin():
    def module(name, **attributes):
        sys.modules[name] = types.ModuleType(name)
        sys.modules[name].__dict__.update(attributes)

    class Platform:
        def __init__(self, config, event_queue):
            self.config = config
            self.committed = []

        def commit_event(self, event):
            self.committed.append(event)

        async def send_by_session(self, session, message_chain):
            pass

    class Star:
        def __init__(self, context, config=None):
            self.context = context

    class AstrMessageEvent:
        def __init__(self, message_str, message_obj, meta, session_id):
            self.message_str = message_str
            self.message_obj = message_obj
            self.meta = meta
            self.session_id = session_id
            self._extras = {}

        def set_extra(self, key, value):
            self._extras[key] = value

        def get_extra(self, key, default=None):
            return self._extras.get(key, default)

    class AstrBotMessage:
        pass

    class MessageMember:
        def __init__(self, user_id="", nickname=""):
            self.user_id = user_id
            self.nickname = nickname

    class PlatformMetadata:
        def __init__(self, **kwargs):
            self.__dict__.update(kwargs)

    for name in (
        "astrbot", "astrbot.api", "astrbot.api.event", "astrbot.api.message_components",
        "astrbot.api.platform", "astrbot.api.provider", "astrbot.api.star", "astrbot.core",
        "astrbot.core.platform", "astrbot.core.platform.message_session",
    ):
        module(name)
    sys.modules["astrbot.api"].logger = SimpleNamespace(
        error=lambda *_: None, exception=lambda *_: None, info=lambda *_: None, warning=lambda *_: None
    )
    sys.modules["astrbot.api.event"].AstrMessageEvent = AstrMessageEvent
    sys.modules["astrbot.api.event"].MessageChain = object
    sys.modules["astrbot.api.event"].filter = SimpleNamespace(on_llm_request=lambda: lambda fn: fn)
    sys.modules["astrbot.api.provider"].ProviderRequest = object
    mc = sys.modules["astrbot.api.message_components"]
    mc.Plain = FakePlain
    mc.At = FakeAt
    mc.Reply = FakeReply
    mc.Image = FakeImage
    mc.File = FakeFile
    platform = sys.modules["astrbot.api.platform"]
    platform.AstrBotMessage = AstrBotMessage
    platform.MessageMember = MessageMember
    platform.MessageType = SimpleNamespace(FRIEND_MESSAGE="friend", GROUP_MESSAGE="group")
    platform.PlatformMetadata = PlatformMetadata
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
        self.v3_map = {}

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
        self.v3_map[persona_id] = {"prompt": system_prompt, "custom_error_message": custom_error_message or ""}
        self.calls.append(("create", persona_id, system_prompt, custom_error_message, folder_id))

    async def update_persona(self, persona_id, system_prompt=None, custom_error_message=None):
        self.v3_map[persona_id] = {"prompt": system_prompt or "", "custom_error_message": custom_error_message or ""}
        self.calls.append(("update", persona_id, system_prompt, custom_error_message))

    def get_persona_v3_by_id(self, persona_id):
        return self.v3_map.get(persona_id)


class FakeWriter:
    def __init__(self):
        self.frames = []

    def is_closing(self):
        return False

    def write(self, data):
        self.frames.append(json.loads(data[4:].decode("utf-8")))

    async def drain(self):
        pass


class PersonaSyncAndAdapterTest(unittest.IsolatedAsyncioTestCase):
    async def test_namespaced_personas_avoid_collisions_and_support_48kib_prompts(self):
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
        long_prompt = "P" * (40 * 1024)  # 40 KiB > old 16 KiB limit, within 48 KiB limit

        async def server(_writer, message):
            if message["type"] == "bot_persona_index":
                return {"type": "bot_persona_index", "content": json.dumps(
                    [{"persona_id": pid, "revision": revision} for pid in ("default", "管理员人格", "助手")])}
            pid = json.loads(message["content"])["persona_id"]
            return {"type": "bot_persona_fetch", "revision": revision, "content": json.dumps({
                "persona_id": pid, "bot_user_code": "botaa",
                "system_prompt": long_prompt if pid == "助手" else f"提示词{revision}",
                "custom_error_message": "",
            })}

        platform.persona_request = server
        await platform.sync_owner_personas(None, "alice")
        await platform.sync_owner_personas(None, "alice")
        revision = 2
        await platform.sync_owner_personas(None, "alice")

        # Namespacing prevents collision with AstrBot's built-in "default" and "管理员人格"!
        created_ids = [call[1] for call in manager.calls if call[0] == "create"]
        self.assertEqual(
            created_ids,
            ["lanchat__alice__default", "lanchat__alice__管理员人格", "lanchat__alice__助手"],
        )
        # Updating applies cleanly to the exact namespaced ID.
        updated_ids = [call[1] for call in manager.calls if call[0] == "update"]
        self.assertEqual(
            updated_ids,
            ["lanchat__alice__default", "lanchat__alice__管理员人格", "lanchat__alice__助手"],
        )
        # Managed persona hook updates prompt idempotently without brittle AstrBot 4.29/4.30 version guessing.
        ctx = SimpleNamespace(persona_manager=manager)
        star = plugin.LanChatPlugin(ctx)
        msg = sys.modules["astrbot.api.platform"].AstrBotMessage()
        msg.message_str = "hi"
        msg.session_id = "alice"
        ev = plugin.LanChatEvent(msg, platform, "lanchat__alice__default", owner_code="alice")
        req = SimpleNamespace(system_prompt="Safety rules.\nTool rules.")
        await star.apply_online_persona(ev, req)
        await star.apply_online_persona(ev, req)
        self.assertIn("Safety rules.\nTool rules.", req.system_prompt)
        self.assertEqual(req.system_prompt.count(plugin.MANAGED_PERSONA_START), 1)
        self.assertIn("提示词2", req.system_prompt)

    async def test_maps_all_five_components_inbound_and_outbound_with_multimodal_degradation(self):
        plugin = load_plugin()
        platform = plugin.LanChatPlatform(
            {
                "id": "lan", "host": "h", "tls_name": "t", "username": "bot", "user_code": "botaa",
                "online": True, "password": "pass12345", "allowed_user_codes": ["alice"],
                "multimodal_enabled": True,
            },
            {},
            asyncio.Queue(),
        )

        # Inbound with Reply + At + Plain + Image + File preview
        with tempfile.TemporaryDirectory() as tmp:
            img = Path(tmp) / "pic.png"
            img.write_bytes(b"\x89PNG\r\n\x1a\n1234")
            doc = Path(tmp) / "notes.md"
            doc.write_text("# 标题\n正文内容", encoding="utf-8")

            accepted = platform.receive(
                {
                    "type": "private_chat",
                    "user_code": "alice",
                    "username": "Alice",
                    "target_user_code": "botaa",
                    "message_id": "m-in-1",
                    "reply_to_message_id": "m-orig-0",
                    "content": "> Bob: 原文\n@botaa 请帮我分析图和文档",
                    "file_name": "notes.md",
                },
                image_path=str(img),
                file_path=str(doc),
                file_text_preview="# 标题\n正文内容",
            )
            self.assertTrue(accepted)
            ev = platform.committed[-1]
            chain = ev.message_obj.message
            self.assertTrue(any(isinstance(c, FakeReply) and c.id == "m-orig-0" for c in chain))
            self.assertTrue(any(isinstance(c, FakeAt) and c.qq == "botaa" for c in chain))
            self.assertTrue(any(isinstance(c, FakePlain) and "分析图和文档" in c.text for c in chain))
            self.assertTrue(any(isinstance(c, FakeImage) for c in chain))
            self.assertTrue(any(isinstance(c, FakeFile) and c.name == "notes.md" for c in chain))

            # Non-multimodal degradation converts image cleanly to readable Plain fallback
            platform.multimodal_enabled = False
            platform.receive(
                {
                    "type": "private_chat",
                    "user_code": "alice",
                    "username": "Alice",
                    "target_user_code": "botaa",
                    "message_id": "m-in-2",
                    "content": "看看这张图",
                },
                image_path=str(img),
            )
            degraded = platform.committed[-1].message_obj.message
            self.assertFalse(any(isinstance(c, FakeImage) for c in degraded))
            self.assertTrue(any(isinstance(c, FakePlain) and "未启用看图" in c.text for c in degraded))

            # Outbound: Plain + At + Reply + Image + File all map cleanly and carry UUID message_ids
            writer = FakeWriter()
            platform.writer = writer
            plugin.REPLY_PAUSE_SECONDS = 0

            async def fake_cmd(_writer, req, timeout_secs=15.0):
                if req["type"] == "dm_file_init":
                    return {"type": "dm_file_init", "attachment_id": "att-1"}
                return {"type": req["type"], "attachment_id": "att-1"}

            platform.command_request = fake_cmd
            session = SimpleNamespace(
                message_type=sys.modules["astrbot.api.platform"].MessageType.FRIEND_MESSAGE,
                session_id="alice",
            )
            out_chain = SimpleNamespace(chain=[
                FakeReply(id="m-in-1"),
                FakeAt(qq="alice", name="Alice"),
                FakePlain("收到，附图和文件。"),
                FakeImage(file=str(img)),
                FakeFile(name="notes.md", file=str(doc)),
            ])
            await platform.send_by_session(session, out_chain)

            text_frames = [f for f in writer.frames if f["type"] == "private_chat"]
            img_frames = [f for f in writer.frames if f["type"] == "dm_image_chunk"]
            self.assertEqual(len(text_frames), 1)
            self.assertEqual(text_frames[0]["reply_to_message_id"], "m-in-1")
            self.assertIn("@Alice", text_frames[0]["content"])
            self.assertEqual(len(img_frames), 1)
            self.assertEqual(base64.b64decode(img_frames[0]["image_data"]), b"\x89PNG\r\n\x1a\n1234")

    async def test_lan_mode_reconnects_automatically_instead_of_crashing(self):
        plugin = load_plugin()
        plugin.RECONNECT_BASE_SECONDS = 0.001
        platform = plugin.LanChatPlatform(
            {
                "id": "lan-local", "host": "127.0.0.1", "tls_name": "localhost",
                "username": "bot", "user_code": "botlan", "online": False,
            },
            {},
            asyncio.Queue(),
        )
        attempts = 0

        class StopTest(BaseException):
            pass

        async def flaky_connect(_tls):
            nonlocal attempts
            attempts += 1
            if attempts < 3:
                raise ConnectionError("lan host restarted")
            raise StopTest()

        platform.run_connection = flaky_connect
        with self.assertRaises(StopTest):
            await platform.run()
        self.assertEqual(attempts, 3)

    async def test_outgoing_bot_messages_carry_unique_uuid_message_ids(self):
        from uuid import UUID

        plugin = load_plugin()
        platform = plugin.LanChatPlatform(
            {
                "id": "lan", "host": "h", "tls_name": "t", "username": "bot", "user_code": "botaa",
                "online": True, "password": "pass12345", "allowed_user_codes": ["alice"],
            },
            {},
            asyncio.Queue(),
        )
        writer = FakeWriter()
        platform.writer = writer
        session = SimpleNamespace(
            message_type=sys.modules["astrbot.api.platform"].MessageType.FRIEND_MESSAGE,
            session_id="alice",
        )
        chain = SimpleNamespace(chain=[FakePlain("第一句。\n\n第二句。")])
        plugin.REPLY_PAUSE_SECONDS = 0
        await platform.send_by_session(session, chain)
        self.assertEqual(len(writer.frames), 2)
        ids = [frame["message_id"] for frame in writer.frames]
        self.assertEqual(len(set(ids)), 2)
        for msg_id in ids:
            self.assertEqual(str(UUID(msg_id)), msg_id)


if __name__ == "__main__":
    unittest.main()
