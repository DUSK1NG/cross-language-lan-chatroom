import asyncio
import base64
import json
import os
import re
import ssl
import struct
import tempfile
from pathlib import Path
from uuid import uuid4

from astrbot.api import logger
from astrbot.api.event import AstrMessageEvent, MessageChain, filter
import astrbot.api.message_components as message_components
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
BOT_PERSONA_PROMPT_MAX_BYTES = 48 * 1024
ONLINE_CHUNK_BYTES = 40 * 1024
MAX_ONLINE_IMAGE_BYTES = 4 * 1024 * 1024
MAX_ONLINE_FILE_BYTES = 32 * 1024 * 1024
USER_CODE = re.compile(r"[A-Za-z0-9]{3,16}")
MENTION_TOKEN = re.compile(r"@([A-Za-z0-9_\-\u4e00-\u9fff]{1,32})")
LOBBY = "lobby"
ONLINE_BOT_PERSONA_SYNC = "online-bot-persona-sync-v1"
BOT_PLATFORM = "bot-platform-v1"
MIN_PERSONA_SYNC_INTERVAL = 60
PERSONA_RESPONSES = ("error", "bot_persona_index", "bot_persona_fetch")
MEDIA_RESPONSES = ("error", "dm_image_get", "dm_file_get", "dm_file_init", "dm_file_chunk", "dm_file_commit")
MANAGED_PERSONA_START = "<!-- lanchat-persona:start -->"
MANAGED_PERSONA_END = "<!-- lanchat-persona:end -->"
REPLY_PAUSE_SECONDS = 0.55
RECONNECT_BASE_SECONDS = 2.0
RECONNECT_MAX_SECONDS = 60.0
TEXT_FILE_EXTENSIONS = {
    ".txt", ".md", ".markdown", ".json", ".yaml", ".yml", ".toml", ".csv",
    ".py", ".js", ".ts", ".tsx", ".rs", ".java", ".go", ".c", ".cpp", ".h", ".log", ".xml", ".html", ".css",
}
STRUCTURED_REPLY = re.compile(r"(?m)^[ \t]*(?:[-+*][ \t]+|\d+[.)、][ \t]+|[#>|]|[：:][ \t]*$)")
REPLY_TOKENS = re.compile(
    r"(?P<protected>\x60[^\x60\n]+\x60|\[[^\]\n]+\]\((?:[^()\n]|\([^()\n]*\))*\)"
    r"|https?://[^\s<>。！？；，、」』]+(?<![.!?,;:])"
    r"|(?i:\b(?:mr|mrs|ms|dr|vs|e\.g|i\.e)\.)|\b(?:[A-Za-z]\.){2,})"
    r"|(?P<boundary>[。！？!?]+[”’」』）)\]]*|…{2,}[”’」』）)\]]*|\.+(?=\s|$)|[；;])"
)


def _component_class(name: str):
    return getattr(message_components, name, None)


def namespaced_persona_id(owner: str, persona_id: str) -> str:
    """Namespaces synced persona IDs per owner so they never collide with AstrBot built-ins or other users."""
    clean_owner = re.sub(r"[^a-z0-9_-]", "", owner.strip().lower()) or "user"
    prefix = f"lanchat__{clean_owner}__"
    if persona_id.startswith(prefix):
        return persona_id
    return f"{prefix}{persona_id}"


def sanitize_filename(name: str) -> str:
    cleaned = re.sub(r'[<>:"/\\|?*\x00-\x1f]', "_", (name or "").strip()).strip(". ")
    return cleaned[:128] or "attachment.bin"


def apply_managed_persona_prompt(system_prompt: str, new_prompt: str) -> str:
    """Applies a synced persona cleanly via managed markers without brittle AstrBot version string guessing."""
    base = system_prompt or ""
    pattern = re.compile(
        re.escape(MANAGED_PERSONA_START) + r"[\s\S]*?" + re.escape(MANAGED_PERSONA_END) + r"\n?",
        re.MULTILINE,
    )
    cleaned = pattern.sub("", base).rstrip()
    prompt_text = (new_prompt or "").strip()
    if not prompt_text:
        return cleaned
    block = f"{MANAGED_PERSONA_START}\n{prompt_text}\n{MANAGED_PERSONA_END}\n"
    if not cleaned:
        return block
    return f"{cleaned}\n\n{block}"


def parse_quote_prefix(content: str) -> tuple[str | None, str]:
    """Splits stored '> Author: quoted\\nreply' format into (quoted_text, reply_body)."""
    lines = content.split("\n")
    if len(lines) < 2 or not lines[0].startswith("> "):
        return None, content
    end = 0
    while end < len(lines) and lines[end].startswith("> "):
        end += 1
    if end >= len(lines):
        return None, content
    quoted = "\n".join(line[2:] for line in lines[:end]).strip()
    body = "\n".join(lines[end:])
    return quoted, body


def build_inbound_components(
    text: str,
    reply_to_id: str = "",
    image_path: str | None = None,
    file_path: str | None = None,
    file_name: str = "",
    file_text_preview: str = "",
    multimodal_enabled: bool = True,
) -> tuple[list, str]:
    """Maps LAN Chat text/mentions/replies/images/files to standard AstrBot components (Plain/At/Reply/Image/File)."""
    components: list = []
    text_parts: list[str] = []

    ReplyCls = _component_class("Reply")
    AtCls = _component_class("At")
    ImageCls = _component_class("Image")
    FileCls = _component_class("File")

    quoted, body = parse_quote_prefix(text)
    if reply_to_id or quoted:
        if ReplyCls is not None:
            try:
                components.append(ReplyCls(id=reply_to_id or "quoted", text=quoted or ""))
            except TypeError:
                components.append(ReplyCls(id=reply_to_id or "quoted"))
        elif quoted:
            text_parts.append(f"[引用: {quoted}]")

    if body:
        cursor = 0
        for match in MENTION_TOKEN.finditer(body):
            prefix = body[cursor:match.start()]
            if prefix:
                components.append(Plain(text=prefix))
            target = match.group(1)
            if AtCls is not None:
                try:
                    components.append(AtCls(qq=target, name=target))
                except TypeError:
                    components.append(AtCls(qq=target))
            else:
                components.append(Plain(text=match.group(0)))
            cursor = match.end()
        tail = body[cursor:]
        if tail:
            components.append(Plain(text=tail))
        text_parts.append(body)

    if image_path:
        if multimodal_enabled and ImageCls is not None:
            if hasattr(ImageCls, "fromFileSystem"):
                components.append(ImageCls.fromFileSystem(image_path))
            else:
                components.append(ImageCls(file=image_path))
        else:
            fallback = "[用户发送了一张图片，当前模型未启用看图能力]"
            components.append(Plain(text=fallback))
            text_parts.append(fallback)

    if file_path or file_name:
        safe_name = sanitize_filename(file_name or (Path(file_path).name if file_path else "attachment.bin"))
        if file_path and FileCls is not None:
            try:
                components.append(FileCls(name=safe_name, file=file_path))
            except TypeError:
                components.append(FileCls(file=file_path))
        if file_text_preview:
            snippet = f"[文件 {safe_name} 内容预览]\n{file_text_preview}"
            components.append(Plain(text=snippet))
            text_parts.append(snippet)
        elif not file_path or FileCls is None or not multimodal_enabled:
            fallback = f"[用户发送了文件: {safe_name}]"
            components.append(Plain(text=fallback))
            text_parts.append(fallback)

    if not components:
        components.append(Plain(text=text))
    combined_str = "\n".join(part for part in text_parts if part).strip() or text
    return components, combined_str


def extract_text_preview(raw_bytes: bytes, file_name: str, max_chars: int = 4000) -> str:
    ext = Path(file_name).suffix.lower()
    if ext not in TEXT_FILE_EXTENSIONS:
        return ""
    try:
        decoded = raw_bytes[: max_chars * 4].decode("utf-8")
    except UnicodeDecodeError:
        return ""
    if len(decoded) > max_chars:
        return decoded[:max_chars] + "\n...（文件内容已截断）"
    return decoded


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
        self,
        message: AstrBotMessage,
        platform: "LanChatPlatform",
        persona_id: str = "",
        owner_code: str = "",
    ):
        super().__init__(message.message_str, message, platform.meta(), message.session_id)
        self.platform = platform
        self.persona_id = persona_id
        self.owner_code = owner_code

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
        "multimodal_enabled": True,
        "bot_api_url": "",
        "bot_token": "",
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
        self.multimodal_enabled = bool(platform_config.get("multimodal_enabled", True))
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
        self.command_pending: dict[str, asyncio.Future] = {}
        self.reply_locks: dict[str, asyncio.Lock] = {code: asyncio.Lock() for code in self.allowed_user_codes}
        self._media_dir = Path(tempfile.mkdtemp(prefix="lanchat-astrbot-media-"))

    def meta(self) -> PlatformMetadata:
        return PlatformMetadata(
            name="lan_chat", description="LAN Chat", id=self.config["id"],
            support_streaming_message=False,
        )

    def _lock_for(self, session_key: str) -> asyncio.Lock:
        key = session_key.casefold()
        lock = self.reply_locks.get(key)
        if lock is None:
            lock = asyncio.Lock()
            self.reply_locks[key] = lock
        return lock

    async def run(self):
        tls = ssl.create_default_context(cafile=self.config.get("certificate") or None)
        attempt = 0
        while True:
            delay = RECONNECT_BASE_SECONDS
            try:
                await self.run_connection(tls)
                attempt = 0
            except* (ConnectionError, TimeoutError, OSError, asyncio.IncompleteReadError) as exc_group:
                # Reconnect automatically on BOTH LAN and Online modes with capped exponential backoff!
                delay = min(RECONNECT_BASE_SECONDS * (2 ** min(attempt, 5)), RECONNECT_MAX_SECONDS)
                attempt += 1
                mode = "online" if self.online else "lan"
                logger.warning(
                    f"LAN Chat ({mode}) connection lost ({exc_group.exceptions[0]}), retrying in {delay:.1f}s"
                )
            await asyncio.sleep(delay)

    async def run_connection(self, tls: ssl.SSLContext):
        reader, writer = await asyncio.open_connection(
            self.config["host"], self.config["port"], ssl=tls, server_hostname=self.config["tls_name"]
        )
        try:
            login = {"type": "login", "username": self.config["username"], "user_code": self.user_code}
            if self.online:
                caps = [BOT_PLATFORM]
                if self.persona_sync_interval:
                    caps.append(ONLINE_BOT_PERSONA_SYNC)
                login = {
                    "type": "account_login",
                    "username": self.config["username"],
                    "account_password": self.config["password"],
                    "capabilities": caps,
                }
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
                    cmd_id = data.get("command_id")
                    if cmd_id and cmd_id in self.command_pending:
                        fut = self.command_pending.pop(cmd_id)
                        if not fut.done():
                            fut.set_result(data)
                        continue
                    pending = self.persona_pending.get(data.get("message_id"))
                    if pending is not None and data["type"] in PERSONA_RESPONSES:
                        pending.set_result(data)
                        continue
                    if self.online and data["type"] == "dm_backlog_end":
                        await write_frame(writer, {"type": "dm_ack_batch", "message_id": data["message_id"]})
                        continue
                    accepted = await self.receive_async(writer, data)
                    if self.online and accepted and data["type"] == "private_chat":
                        await write_frame(writer, {
                            "type": "dm_received", "message_id": data["message_id"],
                            "target_user_code": data["user_code"],
                        })
        finally:
            self.writer = None
            for pending_map in (self.persona_pending, self.command_pending):
                for fut in list(pending_map.values()):
                    if not fut.done():
                        fut.set_exception(ConnectionError("LAN Chat connection closed"))
                pending_map.clear()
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
            self.persona_pending.pop(message_id, None)

    async def command_request(self, writer: asyncio.StreamWriter, message: dict, timeout_secs: float = 15.0) -> dict:
        command_id = uuid4().hex
        future = asyncio.get_running_loop().create_future()
        self.command_pending[command_id] = future
        try:
            await write_frame(writer, dict(message, command_id=command_id))
            return await asyncio.wait_for(future, timeout=timeout_secs)
        finally:
            self.command_pending.pop(command_id, None)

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
        raw_id = persona["persona_id"]
        prompt = persona["system_prompt"]
        if len(prompt.encode("utf-8")) > BOT_PERSONA_PROMPT_MAX_BYTES:
            raise ValueError(f"Persona prompt exceeds {BOT_PERSONA_PROMPT_MAX_BYTES} bytes")
        scoped_id = namespaced_persona_id(owner, raw_id)
        error_message = persona["custom_error_message"] or None
        folder_name = f"LAN Chat {owner}"
        folder = next(
            (folder for folder in await persona_manager.get_all_folders() if folder.name == folder_name), None
        )
        if folder is None:
            folder = await persona_manager.create_folder(folder_name)
        existing = next(
            (existing for existing in await persona_manager.get_all_personas() if existing.persona_id == scoped_id),
            None,
        )
        if existing is None:
            await persona_manager.create_persona(
                scoped_id,
                prompt,
                custom_error_message=error_message,
                folder_id=folder.folder_id,
            )
        elif existing.folder_id == folder.folder_id:
            await persona_manager.update_persona(
                scoped_id,
                system_prompt=prompt,
                custom_error_message=error_message,
            )
        else:
            raise RuntimeError(f"AstrBot persona {scoped_id} is not managed by LAN Chat for {owner}")

    async def download_inbound_image(self, writer: asyncio.StreamWriter, data: dict) -> str | None:
        size = int(data.get("image_size") or 0)
        if size <= 0 or size > MAX_ONLINE_IMAGE_BYTES or not self.online:
            return None
        chunks: list[bytes] = []
        index = 0
        received = 0
        while received < size:
            req = {
                "type": "dm_image_get",
                "message_id": data["message_id"],
                "target_user_code": data["user_code"],
                "chunk_index": index,
            }
            if data.get("group_id"):
                req["group_id"] = data["group_id"]
            reply = await self.command_request(writer, req)
            if reply.get("type") == "error":
                logger.warning(f"LAN Chat: image download failed: {reply.get('content')}")
                return None
            part = base64.b64decode(reply.get("image_data", ""))
            if not part:
                break
            chunks.append(part)
            received += len(part)
            index += 1
        raw = b"".join(chunks)
        if not raw:
            return None
        ext = ".png" if raw.startswith(b"\x89PNG\r\n\x1a\n") else ".jpg"
        dest = self._media_dir / f"img-{uuid4().hex}{ext}"
        dest.write_bytes(raw)
        return str(dest)

    async def download_inbound_file(self, writer: asyncio.StreamWriter, data: dict) -> tuple[str | None, str]:
        attachment_id = data.get("attachment_id") or ""
        file_name = sanitize_filename(data.get("file_name") or "")
        size = int(data.get("logical_size") or 0)
        if not attachment_id or size < 0 or size > MAX_ONLINE_FILE_BYTES or not self.online:
            return None, ""
        chunks: list[bytes] = []
        index = 0
        received = 0
        while received < size or (size == 0 and index == 0):
            reply = await self.command_request(writer, {
                "type": "dm_file_get",
                "attachment_id": attachment_id,
                "chunk_index": index,
            })
            if reply.get("type") == "error":
                logger.warning(f"LAN Chat: file download failed: {reply.get('content')}")
                return None, ""
            part = base64.b64decode(reply.get("file_data", ""))
            chunks.append(part)
            received += len(part)
            index += 1
            if not part or received >= size:
                break
        raw = b"".join(chunks)
        dest = self._media_dir / f"{uuid4().hex}-{file_name}"
        dest.write_bytes(raw)
        return str(dest), extract_text_preview(raw, file_name)

    async def receive_async(self, writer: asyncio.StreamWriter, data: dict) -> bool:
        image_path = None
        file_path = None
        file_preview = ""
        if self.online and not data.get("crypto"):
            if int(data.get("image_size") or 0) > 0:
                image_path = await self.download_inbound_image(writer, data)
            elif data.get("attachment_id"):
                file_path, file_preview = await self.download_inbound_file(writer, data)
        return self.receive(data, image_path=image_path, file_path=file_path, file_text_preview=file_preview)

    def receive(
        self,
        data: dict,
        image_path: str | None = None,
        file_path: str | None = None,
        file_text_preview: str = "",
    ) -> bool:
        kind = data["type"]
        if kind == "error":
            logger.error(f"LAN Chat: {data['content']}")
            return False
        private_types = ("private_chat", "offline_message") if self.online else ("private_chat",)
        group = (kind == "chat" and not self.online) or (kind == "group_message" and self.online)
        if (not group and kind not in private_types) or data.get("crypto"):
            return False
        has_media = bool(image_path or file_path or data.get("image_size") or data.get("attachment_id"))
        for field in ("user_code", "username", "message_id"):
            if not isinstance(data.get(field), str) or not data[field]:
                raise ValueError(f"LAN Chat {kind}.{field} must be a nonempty string")
        message_text = data.get("content") or ""
        if not isinstance(message_text, str) or (not message_text and not has_media):
            raise ValueError(f"LAN Chat {kind}.content must be a nonempty string")
        sender = data["user_code"]
        if not USER_CODE.fullmatch(sender):
            raise ValueError("LAN Chat message contains an invalid user_code")
        if sender.casefold() == self.user_code.casefold():
            return False
        if self.online and not group and sender.casefold() not in self.allowed_user_codes:
            return False
        if group and not self.online and (data.get("room") != LOBBY or not message_text.startswith("/")):
            return False
        if not group and str(data.get("target_user_code")).casefold() != self.user_code.casefold():
            return False

        components, combined_str = build_inbound_components(
            message_text,
            reply_to_id=data.get("reply_to_message_id") or "",
            image_path=image_path,
            file_path=file_path,
            file_name=data.get("file_name") or "",
            file_text_preview=file_text_preview,
            multimodal_enabled=self.multimodal_enabled,
        )

        message = AstrBotMessage()
        message.type = MessageType.GROUP_MESSAGE if group else MessageType.FRIEND_MESSAGE
        if group:
            message.group_id = data.get("group_id") or LOBBY
        message.session_id = (data.get("group_id") or LOBBY) if group else sender.lower()
        message.self_id = self.user_code
        message.message_id = data["message_id"]
        message.sender = MessageMember(user_id=sender.lower(), nickname=data["username"])
        message.message_str = combined_str
        message.message = components
        message.raw_message = data
        raw_persona = data.get("bot_persona_id") if self.online else None
        scoped_persona = (
            namespaced_persona_id(sender.lower(), raw_persona)
            if isinstance(raw_persona, str) and raw_persona.strip()
            else ""
        )
        self.commit_event(
            LanChatEvent(message, self, scoped_persona, owner_code=sender.lower())
        )
        return True

    async def _upload_online_image(
        self, writer: asyncio.StreamWriter, target: str, is_group: bool, image_bytes: bytes
    ) -> None:
        if not image_bytes or len(image_bytes) > MAX_ONLINE_IMAGE_BYTES:
            raise ValueError("LAN Chat image exceeds 4 MiB limit")
        msg_id = str(uuid4())
        offset = 0
        index = 0
        while offset < len(image_bytes):
            chunk = image_bytes[offset:offset + ONLINE_CHUNK_BYTES]
            frame = {
                "type": "dm_image_chunk",
                "message_id": msg_id,
                "image_size": len(image_bytes),
                "chunk_index": index,
                "image_data": base64.b64encode(chunk).decode("ascii"),
            }
            if is_group:
                frame["group_id"] = target
            else:
                frame["target_user_code"] = target
            await write_frame(writer, frame)
            offset += len(chunk)
            index += 1

    async def _upload_online_file(
        self, writer: asyncio.StreamWriter, target: str, is_group: bool, file_name: str, raw: bytes
    ) -> None:
        if len(raw) > MAX_ONLINE_FILE_BYTES:
            raise ValueError("LAN Chat file exceeds 32 MiB limit")
        safe_name = sanitize_filename(file_name)
        init_req = {
            "type": "dm_file_init",
            "file_name": safe_name,
            "logical_size": len(raw),
        }
        if is_group:
            init_req["group_id"] = target
        else:
            init_req["target_user_code"] = target
        init_reply = await self.command_request(writer, init_req)
        if init_reply.get("type") == "error":
            raise RuntimeError(f"File upload init failed: {init_reply.get('content')}")
        attachment_id = init_reply["attachment_id"]
        offset = 0
        index = 0
        while offset < len(raw) or (len(raw) == 0 and index == 0):
            chunk = raw[offset:offset + ONLINE_CHUNK_BYTES]
            chunk_reply = await self.command_request(writer, {
                "type": "dm_file_chunk",
                "attachment_id": attachment_id,
                "chunk_index": index,
                "file_data": base64.b64encode(chunk).decode("ascii"),
            })
            if chunk_reply.get("type") == "error":
                raise RuntimeError(f"File upload chunk failed: {chunk_reply.get('content')}")
            offset += len(chunk)
            index += 1
            if offset >= len(raw):
                break
        commit_reply = await self.command_request(writer, {
            "type": "dm_file_commit",
            "attachment_id": attachment_id,
        })
        if commit_reply.get("type") == "error":
            raise RuntimeError(f"File upload commit failed: {commit_reply.get('content')}")

    @staticmethod
    def _read_component_bytes(part) -> bytes | None:
        for attr in ("file", "path", "url"):
            val = getattr(part, attr, None)
            if isinstance(val, str) and val:
                if val.startswith("base64://"):
                    return base64.b64decode(val[len("base64://"):])
                candidate = Path(val.removeprefix("file:///"))
                if candidate.is_file():
                    return candidate.read_bytes()
        return None

    async def send_by_session(self, session: MessageSession, message_chain: MessageChain):
        is_group = session.message_type == MessageType.GROUP_MESSAGE
        if self.online and not is_group and session.session_id.casefold() not in self.allowed_user_codes:
            raise PermissionError("Online LAN Chat replies require an allowed private session")
        writer = self.writer
        if writer is None or writer.is_closing():
            raise ConnectionError("LAN Chat is disconnected")

        AtCls = _component_class("At")
        ReplyCls = _component_class("Reply")
        ImageCls = _component_class("Image")
        FileCls = _component_class("File")

        text_chunks: list[str] = []
        reply_to_id = ""
        outbound_images: list[bytes] = []
        outbound_files: list[tuple[str, bytes]] = []

        for part in message_chain.chain:
            if isinstance(part, Plain):
                text_chunks.append(getattr(part, "text", ""))
            elif AtCls is not None and isinstance(part, AtCls):
                label = getattr(part, "name", "") or getattr(part, "qq", "")
                if label:
                    text_chunks.append(f"@{label} ")
            elif ReplyCls is not None and isinstance(part, ReplyCls):
                rid = getattr(part, "id", "")
                if rid:
                    reply_to_id = str(rid)
                quoted = getattr(part, "text", "")
                if quoted:
                    text_chunks.insert(0, f"> {quoted}\n")
            elif ImageCls is not None and isinstance(part, ImageCls):
                raw = self._read_component_bytes(part)
                if raw is not None and self.online:
                    outbound_images.append(raw)
                else:
                    text_chunks.append("[图片]")
            elif FileCls is not None and isinstance(part, FileCls):
                raw = self._read_component_bytes(part)
                name = sanitize_filename(getattr(part, "name", "") or getattr(part, "file", "file.bin"))
                if raw is not None and self.online:
                    outbound_files.append((name, raw))
                else:
                    text_chunks.append(f"[文件: {name}]")
            else:
                # Gently degrade any other custom plugin component to readable text instead of raising.
                fallback = getattr(part, "text", None) or str(part)
                if fallback:
                    text_chunks.append(fallback)

        content = "".join(text_chunks)
        if not content.strip() and not outbound_images and not outbound_files:
            return

        if is_group:
            if self.online:
                base_message = {"type": "group_send", "group_id": session.session_id}
            else:
                if session.session_id != LOBBY:
                    raise ValueError(f"LAN Chat group session must be {LOBBY}")
                base_message = {"type": "chat", "room": LOBBY}
        else:
            if not USER_CODE.fullmatch(session.session_id):
                raise ValueError("LAN Chat private session must be a user code")
            base_message = {"type": "private_chat", "target_user_code": session.session_id}

        if reply_to_id:
            base_message["reply_to_message_id"] = reply_to_id

        if content.strip():
            if self.online and not is_group:
                async with self._lock_for(session.session_id):
                    for index, part in enumerate(split_private_reply(content)):
                        if index:
                            await asyncio.sleep(REPLY_PAUSE_SECONDS)
                        if self.writer is not writer or writer.is_closing():
                            raise ConnectionError("LAN Chat disconnected while sending a split reply")
                        await write_frame(writer, dict(base_message, content=part, message_id=str(uuid4())))
            else:
                await write_frame(writer, dict(base_message, content=content, message_id=str(uuid4())))

        for image_bytes in outbound_images:
            await self._upload_online_image(writer, session.session_id, is_group, image_bytes)

        for file_name, file_bytes in outbound_files:
            await self._upload_online_file(writer, session.session_id, is_group, file_name, file_bytes)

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
        if selected is None and event.owner_code:
            # Backward compatibility if an older unsynced raw ID was stored.
            raw_id = event.persona_id.removeprefix(f"lanchat__{event.owner_code}__")
            selected = personas.get_persona_v3_by_id(raw_id)
        if selected is None:
            logger.warning("LAN Chat: saved AstrBot persona was not found; using the current persona")
            return

        new_prompt = selected.get("prompt") or ""
        req.system_prompt = apply_managed_persona_prompt(req.system_prompt or "", new_prompt)
        event.set_extra("_trace_persona_id", event.persona_id)
        custom_error = (selected.get("custom_error_message") or "").strip()
        event.set_extra("persona_custom_error_message", custom_error or None)
