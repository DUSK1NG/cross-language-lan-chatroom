import asyncio
import json
import re
import ssl
import struct
from uuid import uuid4

from astrbot.api import logger
from astrbot.api.event import AstrMessageEvent, MessageChain, filter
from astrbot.api.message_components import Plain
from astrbot.api.platform import (
    AstrBotMessage,
    MessageMember,
    MessageType,
    Platform,
    PlatformMetadata,
    register_platform_adapter,
)
from astrbot.api.provider import ProviderRequest
from astrbot.api.star import Star
from astrbot.core.platform.message_session import MessageSession

# AstrBot constructs platform adapters without a Context, so the plugin instance
# (which receives one) hands the persona manager to the adapter through this module.
persona_manager = None

MAX_FRAME_BYTES = 65536
USER_CODE = re.compile(r"[A-Za-z0-9]{3,16}")
LOBBY = "lobby"
ONLINE_BOT_PERSONA_SYNC = "online-bot-persona-sync-v1"
MIN_PERSONA_SYNC_INTERVAL = 60
PERSONA_RESPONSES = ("error", "bot_persona_index", "bot_persona_fetch")
PERSONA_HEADING = "\n# Persona Instructions\n\n"
REPLY_PAUSE_SECONDS = 0.55
STRUCTURED_REPLY = re.compile(r"(?m)^[ \t]*(?:[-+*][ \t]+|\d+[.)、][ \t]+|[#>|]|[：:][ \t]*$)")
REPLY_TOKENS = re.compile(
    r"(?P<protected>\x60[^\x60\n]+\x60|\[[^\]\n]+\]\((?:[^()\n]|\([^()\n]*\))*\)"
    r"|https?://[^\s<>。！？；，、」』]+(?<![.!?,;:])"
    r"|(?i:\b(?:mr|mrs|ms|dr|vs|e\.g|i\.e)\.)|\b(?:[A-Za-z]\.){2,})"
    r"|(?P<boundary>[。！？!?]+[”’」』）)\]]*|…{2,}[”’」』）)\]]*|\.+(?=\s|$)|[；;])"
)


async def read_frame(reader: asyncio.StreamReader) -> dict:
    size, = struct.unpack(">I", await reader.readexactly(4))
    if not 1 <= size <= MAX_FRAME_BYTES:
        raise ValueError(f"LAN Chat frame length {size} is outside 1–{MAX_FRAME_BYTES}")
    data = json.loads((await reader.readexactly(size)).decode("utf-8"))
    if not isinstance(data, dict) or not isinstance(data.get("type"), str):
        raise ValueError("LAN Chat frame must be a JSON object with a string type")
    return data


async def write_frame(writer: asyncio.StreamWriter, message: dict) -> None:
    payload = json.dumps(message, ensure_ascii=False).encode("utf-8")
    if len(payload) > MAX_FRAME_BYTES:
        raise ValueError(f"LAN Chat frame exceeds {MAX_FRAME_BYTES} bytes")
    writer.write(struct.pack(">I", len(payload)) + payload)
    await writer.drain()


def split_reply_prose(content: str):
    for paragraph in re.split(r"\n[ \t]*\n", content):
        paragraph = paragraph.strip()
        if not paragraph:
            continue
        if STRUCTURED_REPLY.search(paragraph):
            yield paragraph
            continue
        start = 0
        for token in REPLY_TOKENS.finditer(paragraph):
            boundary = token.group("boundary")
            if boundary is None or (boundary in "；;" and token.end() - start < 44):
                continue
            if part := paragraph[start:token.end()].strip():
                yield part
            start = token.end()
        if tail := paragraph[start:].strip():
            yield tail


def split_private_reply(content: str):
    boundaries = re.finditer(
        r"(?m)^ {0,3}(?P<fence>`{3,}|~{3,})[^\n]*\n[\s\S]*?"
        r"(?:^ {0,3}(?P=fence)[ \t]*\r?$|\Z)"
        r"|^[ \t]*(?P<separator>\[\[LAN_CHAT_BREAK\]\])[ \t]*\r?$",
        content,
    )
    start = 0
    for boundary in boundaries:
        yield from split_reply_prose(content[start:boundary.start()])
        if boundary.group("fence") is not None:
            yield boundary.group().strip()
        start = boundary.end()
    yield from split_reply_prose(content[start:])


class LanChatEvent(AstrMessageEvent):
    def __init__(
        self, message: AstrBotMessage, platform: "LanChatPlatform", persona_id: str = ""
    ):
        super().__init__(message.message_str, message, platform.meta(), message.session_id)
        self.platform = platform
        self.persona_id = persona_id

    async def send(self, message: MessageChain):
        await self.platform.send_by_session(self.session, message)
        await super().send(message)


@register_platform_adapter(
    "lan_chat",
    "LAN Chat TLS room",
    default_config_tmpl={
        "host": "",
        "port": 8888,
        "tls_name": "",
        "certificate": "",
        "username": "",
        "user_code": "",
        "online": False,
        "password": "",
        "allowed_user_codes": [],
        "persona_sync_interval": 300,
    },
)
class LanChatPlatform(Platform):
    def __init__(self, platform_config: dict, platform_settings: dict, event_queue: asyncio.Queue):
        super().__init__(platform_config, event_queue)
        for field in ("host", "tls_name", "username", "user_code"):
            value = platform_config.get(field)
            if not isinstance(value, str) or not value.strip():
                raise ValueError(f"Configure LAN Chat {field} in AstrBot before enabling this adapter")
        self.writer: asyncio.StreamWriter | None = None
        self.user_code = platform_config["user_code"]
        if not USER_CODE.fullmatch(self.user_code):
            raise ValueError("LAN Chat user_code must be 3–16 ASCII letters or digits")
        self.online = platform_config.get("online", False)
        if not isinstance(self.online, bool):
            raise ValueError("LAN Chat online must be a boolean")
        self.allowed_user_codes: set[str] = set()
        if self.online:
            password = platform_config.get("password")
            if not isinstance(password, str) or not password.strip() or not 8 <= len(password.encode()) <= 72:
                raise ValueError("Online LAN Chat password must be 8–72 UTF-8 bytes")
            allowed = platform_config.get("allowed_user_codes")
            if not isinstance(allowed, list) or not allowed or any(
                not isinstance(code, str) or not USER_CODE.fullmatch(code) for code in allowed
            ):
                raise ValueError("Online LAN Chat requires a nonempty allowed_user_codes list")
            self.allowed_user_codes = {code.casefold() for code in allowed}
        interval = platform_config.get("persona_sync_interval", 300)
        if isinstance(interval, bool) or not isinstance(interval, int) or (
            interval != 0 and interval < MIN_PERSONA_SYNC_INTERVAL
        ):
            raise ValueError(
                f"LAN Chat persona_sync_interval must be 0 or at least {MIN_PERSONA_SYNC_INTERVAL} seconds"
            )
        self.persona_sync_interval = interval if self.online else 0
        self.persona_revisions: dict[tuple[str, str], int] = {}
        self.persona_pending: dict[str, asyncio.Future] = {}
        self.reply_locks = {code: asyncio.Lock() for code in self.allowed_user_codes}

    def meta(self) -> PlatformMetadata:
        return PlatformMetadata(
            name="lan_chat", description="LAN Chat", id=self.config["id"],
            support_streaming_message=False,
        )

    async def run(self):
        tls = ssl.create_default_context(cafile=self.config["certificate"] or None)
        while True:
            try:
                await self.run_connection(tls)
            except* (ConnectionError, TimeoutError, asyncio.IncompleteReadError):
                if not self.online:
                    raise
                logger.warning("LAN Chat connection lost, reconnecting")
            await asyncio.sleep(5)

    async def run_connection(self, tls: ssl.SSLContext):
        reader, writer = await asyncio.open_connection(
            self.config["host"], self.config["port"], ssl=tls, server_hostname=self.config["tls_name"]
        )
        try:
            login = {"type": "login", "username": self.config["username"], "user_code": self.user_code}
            if self.online:
                login = {
                    "type": "account_login",
                    "username": self.config["username"],
                    "account_password": self.config["password"],
                }
                if self.persona_sync_interval:
                    login["capabilities"] = [ONLINE_BOT_PERSONA_SYNC]
            await write_frame(writer, login)
            response = await read_frame(reader)
            if not self.online and response["type"] == "login_pending":
                logger.info(f"LAN Chat: {self.user_code} is awaiting room owner approval")
                response = await read_frame(reader)
            if response["type"] != "login_ok":
                raise RuntimeError(f"LAN Chat login failed: {response.get('content', response['type'])}")
            if self.online and response["user_code"].casefold() != self.user_code.casefold():
                raise RuntimeError("Online LAN Chat login returned a different bot user code")
            persona_sync = bool(self.persona_sync_interval)
            if persona_sync and ONLINE_BOT_PERSONA_SYNC not in response.get("capabilities", []):
                logger.error("LAN Chat: server does not support persona sync, it is disabled for this connection")
                persona_sync = False
            self.writer = writer
            logger.info(f"LAN Chat: connected as {self.config['username']}#{self.user_code}")
            async with asyncio.TaskGroup() as tasks:
                tasks.create_task(self.keep_alive(writer))
                if persona_sync:
                    tasks.create_task(self.sync_personas(writer))
                while True:
                    data = await read_frame(reader)
                    pending = self.persona_pending.get(data.get("message_id"))
                    if pending is not None and data["type"] in PERSONA_RESPONSES:
                        pending.set_result(data)
                        continue
                    if self.online and data["type"] == "dm_backlog_end":
                        await write_frame(writer, {"type": "dm_ack_batch", "message_id": data["message_id"]})
                        continue
                    accepted = self.receive(data)
                    if self.online and accepted and data["type"] == "private_chat":
                        await write_frame(writer, {
                            "type": "dm_received", "message_id": data["message_id"],
                            "target_user_code": data["user_code"],
                        })
        finally:
            self.writer = None
            writer.close()
            await writer.wait_closed()

    async def keep_alive(self, writer: asyncio.StreamWriter):
        while True:
            await asyncio.sleep(240)
            await write_frame(writer, {"type": "dm_contacts" if self.online else "users_request"})

    async def sync_personas(self, writer: asyncio.StreamWriter):
        while True:
            for owner in sorted(self.allowed_user_codes):
                await self.sync_owner_personas(writer, owner)
            await asyncio.sleep(self.persona_sync_interval)

    async def persona_request(self, writer: asyncio.StreamWriter, message: dict) -> dict:
        message_id = uuid4().hex
        future = asyncio.get_running_loop().create_future()
        self.persona_pending[message_id] = future
        try:
            await write_frame(writer, dict(message, message_id=message_id))
            return await future
        finally:
            del self.persona_pending[message_id]

    async def sync_owner_personas(self, writer: asyncio.StreamWriter, owner: str):
        index = await self.persona_request(
            writer, {"type": "bot_persona_index", "target_user_code": owner}
        )
        if index["type"] == "error":
            logger.error(f"LAN Chat: persona index from {owner} failed: {index['content']}")
            return
        for entry in json.loads(index["content"]):
            persona_id = entry["persona_id"]
            if self.persona_revisions.get((owner, persona_id)) == entry["revision"]:
                continue
            fetched = await self.persona_request(writer, {
                "type": "bot_persona_fetch",
                "target_user_code": owner,
                "content": json.dumps({"persona_id": persona_id}, ensure_ascii=False),
            })
            if fetched["type"] == "error":
                logger.error(f"LAN Chat: persona {persona_id} from {owner} failed: {fetched['content']}")
                continue
            try:
                await self.write_persona(owner, json.loads(fetched["content"]))
            except Exception:
                logger.exception(f"LAN Chat: writing persona {persona_id} from {owner} failed")
                continue
            self.persona_revisions[(owner, persona_id)] = fetched["revision"]

    async def write_persona(self, owner: str, persona: dict):
        if persona_manager is None:
            raise RuntimeError("AstrBot persona manager is unavailable: the LAN Chat plugin is not loaded")
        persona_id = persona["persona_id"]
        error_message = persona["custom_error_message"] or None
        folder_name = f"LAN Chat {owner}"
        folder = next(
            (folder for folder in await persona_manager.get_all_folders() if folder.name == folder_name), None
        )
        if folder is None:
            folder = await persona_manager.create_folder(folder_name)
        existing = next(
            (existing for existing in await persona_manager.get_all_personas() if existing.persona_id == persona_id),
            None,
        )
        if existing is None:
            await persona_manager.create_persona(
                persona_id,
                persona["system_prompt"],
                custom_error_message=error_message,
                folder_id=folder.folder_id,
            )
        elif existing.folder_id == folder.folder_id:
            await persona_manager.update_persona(
                persona_id,
                system_prompt=persona["system_prompt"],
                custom_error_message=error_message,
            )
        else:
            raise RuntimeError(f"AstrBot persona {persona_id} is not managed by LAN Chat for {owner}")

    def receive(self, data: dict) -> bool:
        kind = data["type"]
        if kind == "error":
            logger.error(f"LAN Chat: {data['content']}")
            return False
        private_types = ("private_chat", "offline_message") if self.online else ("private_chat",)
        group = kind == "chat" and not self.online
        if (not group and kind not in private_types) or data.get("crypto"):
            return False
        fields = ("user_code", "username", "message_id", "content")
        for field in fields:
            if not isinstance(data.get(field), str) or not data[field]:
                raise ValueError(f"LAN Chat {kind}.{field} must be a nonempty string")
        sender = data["user_code"]
        if not USER_CODE.fullmatch(sender):
            raise ValueError("LAN Chat message contains an invalid user_code")
        if sender.casefold() == self.user_code.casefold():
            return False
        if self.online and sender.casefold() not in self.allowed_user_codes:
            return False
        message_text = data["content"]
        if group and (data.get("room") != LOBBY or not message_text.startswith("/")):
            return False
        if not group and str(data.get("target_user_code")).casefold() != self.user_code.casefold():
            return False

        message = AstrBotMessage()
        message.type = MessageType.GROUP_MESSAGE if group else MessageType.FRIEND_MESSAGE
        if group:
            message.group_id = LOBBY
        message.session_id = LOBBY if group else sender.lower()
        message.self_id = self.user_code
        message.message_id = data["message_id"]
        message.sender = MessageMember(user_id=sender.lower(), nickname=data["username"])
        message.message_str = message_text
        message.message = [Plain(text=message_text)]
        message.raw_message = data
        persona_id = data.get("bot_persona_id") if self.online else None
        self.commit_event(
            LanChatEvent(message, self, persona_id if isinstance(persona_id, str) else "")
        )
        return True

    async def send_by_session(self, session: MessageSession, message_chain: MessageChain):
        if self.online and (
            session.message_type != MessageType.FRIEND_MESSAGE
            or session.session_id.casefold() not in self.allowed_user_codes
        ):
            raise PermissionError("Online LAN Chat replies require an allowed private session")
        writer = self.writer
        if writer is None or writer.is_closing():
            raise ConnectionError("LAN Chat is disconnected")
        if any(not isinstance(part, Plain) for part in message_chain.chain):
            raise ValueError("LAN Chat adapter supports text messages only")
        content = "".join(part.text for part in message_chain.chain)
        if not content.strip():
            return
        if session.message_type == MessageType.GROUP_MESSAGE:
            if session.session_id != LOBBY:
                raise ValueError(f"LAN Chat group session must be {LOBBY}")
            message = {"type": "chat", "room": LOBBY}
        else:
            if not USER_CODE.fullmatch(session.session_id):
                raise ValueError("LAN Chat private session must be a user code")
            message = {"type": "private_chat", "target_user_code": session.session_id}
        if self.online:
            async with self.reply_locks[session.session_id.casefold()]:
                for index, part in enumerate(split_private_reply(content)):
                    if index:
                        await asyncio.sleep(REPLY_PAUSE_SECONDS)
                    if self.writer is not writer or writer.is_closing():
                        raise ConnectionError("LAN Chat disconnected while sending a split reply")
                    await write_frame(writer, dict(message, content=part, message_id=uuid4().hex))
        else:
            await write_frame(writer, dict(message, content=content, message_id=uuid4().hex))
        await super().send_by_session(session, message_chain)


class LanChatPlugin(Star):
    def __init__(self, context, config=None):
        super().__init__(context, config)
        global persona_manager
        persona_manager = context.persona_manager

    @filter.on_llm_request()
    async def apply_online_persona(self, event: AstrMessageEvent, req: ProviderRequest) -> None:
        if not isinstance(event, LanChatEvent) or not event.persona_id:
            return
        personas = self.context.persona_manager
        selected = personas.get_persona_v3_by_id(event.persona_id)
        if selected is None:
            logger.warning("LAN Chat: saved AstrBot persona was not found; using the current persona")
            return

        # The native runner has already added its persona section. Replace just
        # that section, preserving safety, workspace and tool instructions.
        current = personas.get_persona_v3_by_id(event.get_extra("_trace_persona_id"))
        system_prompt = req.system_prompt or ""
        new_prompt = selected.get("prompt") or ""
        old_prompt = current.get("prompt") if current else None
        for start, end in (
            (PERSONA_HEADING, "\n"),  # AstrBot 4.29
            ("\n<persona_instructions>\n", "\n</persona_instructions>\n"),  # AstrBot 4.30
        ):
            if old_prompt and (section := f"{start}{old_prompt}{end}") in system_prompt:
                replacement = f"{start}{new_prompt}{end}" if new_prompt else ""
                system_prompt = system_prompt.replace(section, replacement, 1)
                break
        else:
            if new_prompt:
                system_prompt += f"{PERSONA_HEADING}{new_prompt}\n"
        req.system_prompt = system_prompt
        event.set_extra("_trace_persona_id", event.persona_id)
        custom_error = (selected.get("custom_error_message") or "").strip()
        event.set_extra("persona_custom_error_message", custom_error or None)
