use std::{fs, path::Path, time::Duration};

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use image::{ImageFormat, ImageReader};
use lan_chat_protocol::{
    MAX_ONLINE_FILE_BYTES, MAX_ONLINE_IMAGE_BYTES, Message, ONLINE_CHUNK_BYTES,
    is_legacy_generated_message_id,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use uuid::Uuid;

use super::{
    Online, OnlineLimits, files,
    io::{
        FileReadOutcome, FileWriteOutcome, Generation, PreparedFileRead, PreparedFileWrite,
        ReadSource, WriteStep, WriteWork,
    },
    private_target,
};
use crate::store::{Identity, Rejected, Store, conversation, now, user_code};

const FILE_ACCESS: Rejected = Rejected("附件不存在或你没有访问权限");
const FILE_CHUNK: Rejected = Rejected("文件分块顺序或长度无效");
const MAX_FILE_CHUNKS: i64 = (MAX_ONLINE_FILE_BYTES - 1) / ONLINE_CHUNK_BYTES + 1;
const IMAGE_REQUEST: Rejected = Rejected("图片分片的消息编号、收件人、大小或序号无效");
const IMAGE_READ: Rejected = Rejected("图片读取的会话、消息编号或序号无效");
const IMAGE_FORMAT: Rejected = Rejected("图片须为 JPEG 或 PNG，宽高不超过 4096 像素");
const UNDELIVERED_FULL: Rejected = Rejected("对方暂不可接收新的私信，请稍后再试");
const UNDELIVERED_BYTES_FULL: Rejected = Rejected("对方待接收的消息数据已达上限，请稍后再试");
const IMAGE_BUDGET_FULL: Rejected = Rejected("服务器图片存储空间已满，请稍后再试");
const TTL_CLEANUP_BATCH: usize = 100;
const FILE_CLEANUP_BATCH: usize = 200;

pub(super) struct ImageUpload {
    message_id: String,
    target: String,
    pub(super) group_id: String,
    size: i64,
    offset: i64,
    pub(super) reference: String,
}

pub(super) struct PublishedImage {
    reference: String,
    digest: String,
    pub size: i64,
}

pub(super) enum CommitPlan {
    /// Already published, or stored in SQLite and needing no disk work.
    Published,
    Finalize(i64),
}

#[derive(Debug)]
pub(super) enum InsertOutcome {
    Inserted,
    Duplicate { delivery_state: String },
}

/// 每个目标待投递私信的配额：条数与字节数各自独立，0 表示该项不限制。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Quota {
    pub(super) limit: usize,
    pub(super) bytes: usize,
}

/// 磁盘文件的全局预算：总字节数与总行数，0 表示该字节项不限制。
#[derive(Clone, Copy, Debug)]
pub(super) struct FileLimits {
    pub(super) budget_bytes: u64,
    pub(super) max_count: usize,
    /// 单账号未完成上传的上限；防止一个账号占满全局行数预算。
    pub(super) max_pending_per_owner: usize,
}

impl FileLimits {
    fn from_limits(limits: &OnlineLimits) -> Self {
        Self {
            budget_bytes: limits.file_budget_bytes,
            max_count: limits.file_max_count,
            max_pending_per_owner: limits.file_max_pending_per_owner,
        }
    }
}

pub(super) struct OnlineMessage<'a> {
    pub(super) message: &'a Message,
    pub(super) kind: &'a str,
    pub(super) key: &'a str,
    pub(super) author: &'a str,
    pub(super) target: &'a str,
    pub(super) image: Option<&'a PublishedImage>,
    pub(super) file_size: i64,
    pub(super) undelivered: Quota,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CleanupStats {
    pub deleted_messages: usize,
    pub deleted_file_rows: usize,
    pub deleted_chunks: usize,
    pub deleted_orphan_files: usize,
    pub skipped_invalid_timestamps: usize,
    pub calibrated_rows: usize,
    /// 归档过期清理删除的消息与附件登记行数。
    pub deleted_archived_messages: u64,
    pub deleted_archived_files: u64,
    /// 归档目录里实际从磁盘删除的文件数（含回滚残留的孤儿）。
    pub deleted_archived_files_on_disk: u64,
}

const CALIBRATION_BATCH: i64 = 1000;

fn remove_if_exists(path: &Path) {
    if let Err(error) = fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!(
            "remove staging/orphan file {} failed: {error}",
            path.display()
        );
    }
}

pub(super) fn inspect_image(staging: &Path) -> Result<()> {
    let image = ImageReader::open(staging)?
        .with_guessed_format()
        .map_err(|_| IMAGE_FORMAT)?;
    ensure!(
        matches!(image.format(), Some(ImageFormat::Jpeg | ImageFormat::Png)),
        IMAGE_FORMAT
    );
    let (width, height) = image.into_dimensions().map_err(|_| IMAGE_FORMAT)?;
    ensure!(
        (1..=4096).contains(&width) && (1..=4096).contains(&height),
        IMAGE_FORMAT
    );
    Ok(())
}

impl Online {
    /// Phase one of `dm_image_chunk`: validate and reserve under the state lock. The returned
    /// work appends to disk (and seals the image on its last chunk) outside the lock.
    pub(super) fn prepare_image_write(
        &mut self,
        id: Uuid,
        identity: &Identity,
        request: &Message,
    ) -> Result<PreparedFileWrite> {
        let group = if request.group_id.is_empty() {
            None
        } else {
            ensure!(self.peers[&id].group_attachments, FILE_ACCESS);
            Some(self.store.group_for(&identity.code, &request.group_id)?)
        };
        let target = if group.is_none() {
            private_target(identity, request)?
        } else {
            String::new()
        };
        let index = request.chunk_index.unwrap_or(0);
        ensure!(
            (1..=64).contains(&request.message_id.len())
                && !is_legacy_generated_message_id(&request.message_id)
                && (1..=MAX_ONLINE_IMAGE_BYTES).contains(&request.image_size)
                && (0..=(request.image_size - 1) / ONLINE_CHUNK_BYTES).contains(&index),
            IMAGE_REQUEST
        );
        let offset = index * ONLINE_CHUNK_BYTES;
        let invalid_length = Rejected("图片分片长度与声明不符");
        let data = BASE64
            .decode(&request.image_data)
            .map_err(|_| invalid_length)?;
        ensure!(
            data.len() as i64 == (request.image_size - offset).min(ONLINE_CHUNK_BYTES),
            invalid_length
        );

        let root = files::root(&self.store.0)?;
        let reference = if index == 0 {
            ensure!(
                self.peers.get(&id).is_some_and(|peer| peer.image.is_none()),
                Rejected("当前连接已有进行中的图片上传")
            );
            if group.is_none() {
                self.store.resolve_dm_target(&identity.code, &target)?;
                let key = conversation(&identity.code, &target);
                if Store::private_message_state(
                    &self.store.0,
                    &key,
                    &identity.code,
                    &request.message_id,
                )?
                .is_none()
                {
                    Store::check_undelivered_quota(
                        &self.store.0,
                        &target,
                        self.limits.undelivered_quota(),
                        request.image_size,
                    )?;
                }
            }
            format!("image-{}", Uuid::new_v4())
        } else {
            self.peers
                .get(&id)
                .and_then(|peer| peer.image.as_ref())
                .filter(|upload| {
                    upload.message_id == request.message_id
                        && upload.target == target
                        && upload.group_id == request.group_id
                        && upload.size == request.image_size
                        && upload.offset == offset
                })
                .ok_or(Rejected("图片分片与当前上传不匹配"))?
                .reference
                .clone()
        };
        let path = files::image_path(&root, &reference)?;
        let complete =
            (offset + data.len() as i64 == request.image_size).then_some(request.image_size);
        // The reference rides in the reply's attachment_id until the outcome is recorded.
        let reply = Message {
            message_id: request.message_id.clone(),
            attachment_id: reference,
            ..Message::default()
        };
        Ok(PreparedFileWrite::new(
            WriteWork::Image {
                path,
                offset,
                bytes: data,
                complete,
            },
            None,
            reply,
        ))
    }

    /// Phase three of `dm_image_chunk`: record progress, or publish once the image is sealed.
    pub(super) fn finish_image_write(
        &mut self,
        id: Uuid,
        identity: &Identity,
        request: &Message,
        outcome: FileWriteOutcome,
    ) -> Result<()> {
        let FileWriteOutcome { step, reply, .. } = outcome;
        let WriteStep::Image {
            path,
            added,
            digest,
        } = step
        else {
            unreachable!("image chunks only produce image steps");
        };
        let reference = reply.attachment_id;
        let index = request.chunk_index.unwrap_or(0);
        let offset = index * ONLINE_CHUNK_BYTES;
        let discard = |path: &Path| {
            remove_if_exists(path);
            remove_if_exists(&path.with_extension("partial"));
        };
        let group = if request.group_id.is_empty() {
            None
        } else {
            match self.store.group_for(&identity.code, &request.group_id) {
                Ok(group) => Some(group),
                Err(error) => {
                    discard(&path);
                    return Err(error);
                }
            }
        };
        let target = if group.is_none() {
            private_target(identity, request)?
        } else {
            String::new()
        };
        let Some(peer) = self.peers.get_mut(&id) else {
            // The connection went away while the chunk was being written.
            discard(&path);
            return Ok(());
        };
        if index == 0 {
            if peer.image.is_some() {
                discard(&path);
                return Err(Rejected("当前连接已有进行中的图片上传").into());
            }
            peer.image = Some(ImageUpload {
                message_id: request.message_id.clone(),
                target,
                group_id: request.group_id.clone(),
                size: request.image_size,
                offset: 0,
                reference: reference.clone(),
            });
        }
        let Some(upload) = peer
            .image
            .as_mut()
            .filter(|upload| upload.reference == reference && upload.offset == offset)
        else {
            discard(&path);
            return Err(Rejected("图片分片与当前上传不匹配").into());
        };
        upload.offset += added;
        let Some(digest) = digest else {
            return Ok(());
        };
        let upload = peer.image.take().expect("completed upload");
        self.publish_image(id, identity, group.as_ref(), upload, &path, digest)
    }

    fn publish_image(
        &mut self,
        id: Uuid,
        identity: &Identity,
        group: Option<&lan_chat_protocol::OnlineGroup>,
        upload: ImageUpload,
        path: &Path,
        digest: String,
    ) -> Result<()> {
        let budget = self.limits.image_budget_bytes;
        if budget > 0 {
            let used: i64 = self.store.0.query_row(
                "SELECT COALESCE(SUM(COALESCE(online_image_size, length(CAST(online_image AS BLOB)), 0)),0) FROM chat_messages",
                [],
                |row| row.get(0),
            )?;
            if used.saturating_add(upload.size) > budget as i64 {
                remove_if_exists(path);
                return Err(IMAGE_BUDGET_FULL.into());
            }
        }
        let message = Message {
            message_id: upload.message_id,
            target_user_code: upload.target,
            group_id: upload.group_id,
            content: "[图片]".into(),
            ..Message::default()
        };
        let image = PublishedImage {
            reference: upload.reference,
            digest,
            size: upload.size,
        };
        let outcome = if let Some(group) = group {
            self.send_group(id, identity, group, &message, Some(&image))
        } else {
            self.private_chat(id, identity, &message, Some(&image))
        };
        match outcome {
            Ok(true) => Ok(()),
            Ok(false) => {
                remove_if_exists(path);
                Ok(())
            }
            Err(error) => {
                remove_if_exists(path);
                Err(error)
            }
        }
    }

    /// Phase one of `dm_image_get`: authorize and look the image up under the state lock.
    pub(super) fn prepare_image_read(
        &mut self,
        id: Uuid,
        identity: &Identity,
        request: &Message,
    ) -> Result<PreparedFileRead> {
        let author = user_code(&request.user_code).map_err(|_| IMAGE_READ)?;
        let index = request.chunk_index.unwrap_or(0);
        ensure!(
            (1..=64).contains(&request.message_id.len())
                && (0..=(MAX_ONLINE_IMAGE_BYTES - 1) / ONLINE_CHUNK_BYTES).contains(&index),
            IMAGE_READ
        );
        let offset = index * ONLINE_CHUNK_BYTES;
        let (kind, key, after) = if request.group_id.is_empty() {
            let peer = private_target(identity, request).map_err(|_| IMAGE_READ)?;
            ensure!(author == identity.code || author == peer, IMAGE_READ);
            ("private", conversation(&identity.code, &peer), 0)
        } else {
            ensure!(self.peers[&id].group_attachments, FILE_ACCESS);
            (
                "online_group",
                request.group_id.clone(),
                self.store
                    .group_history_start(&identity.code, &request.group_id)?,
            )
        };
        let (legacy, size, reference, digest): (Option<Vec<u8>>, i64, Option<String>, Option<String>) = self.store.0.query_row(
            "SELECT CASE WHEN online_image_ref IS NULL THEN substr(online_image, ?1+1, ?2) END,
                    COALESCE(online_image_size,length(online_image)),online_image_ref,online_image_sha256 FROM chat_messages
             WHERE kind=?3 AND conversation_key=?4 AND sender_code=?5 AND message_id=?6
               AND recalled=0 AND COALESCE(online_image_size,length(online_image))>?1 AND id>?7",
            params![offset, ONLINE_CHUNK_BYTES, kind, key, author, request.message_id, after],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        ).optional()?.ok_or(Rejected("当前会话中没有该图片分片"))?;
        ensure!(
            (1..=MAX_ONLINE_IMAGE_BYTES).contains(&size),
            "在线图片记录大小无效"
        );
        let source = match reference {
            Some(reference) => ReadSource::Disk {
                id: reference.clone(),
                path: files::image_path(&files::root(&self.store.0)?, &reference)?,
                size,
                offset,
                expected: digest.ok_or(IMAGE_READ)?,
            },
            None => ReadSource::Stored(legacy.ok_or(IMAGE_READ)?),
        };
        let reply = Message {
            kind: request.kind.clone(),
            message_id: request.message_id.clone(),
            user_code: request.user_code.clone(),
            target_user_code: request.target_user_code.clone(),
            group_id: request.group_id.clone(),
            command_id: request.command_id.clone(),
            image_size: size,
            chunk_index: Some(index),
            ..Message::default()
        };
        Ok(PreparedFileRead { source, reply })
    }

    /// Phase three of `dm_image_get`: the image may have been recalled while it was being read.
    pub(super) fn finish_image_read(
        &mut self,
        id: Uuid,
        identity: &Identity,
        request: &Message,
        outcome: FileReadOutcome,
        mut reply: Message,
    ) -> Result<()> {
        self.prepare_image_read(id, identity, request)?;
        if let Some((path, generation)) = &outcome.checked {
            ensure!(
                super::io::generation(path)? == *generation,
                Rejected("图片在读取过程中发生变化，请重试")
            );
        }
        reply.image_data = BASE64.encode(outcome.bytes);
        self.deliver(id, reply);
        Ok(())
    }
    pub(super) fn transfer_file(
        &mut self,
        id: Uuid,
        identity: &Identity,
        request: &Message,
    ) -> Result<()> {
        let mut reply = Message {
            kind: request.kind.clone(),
            command_id: request.command_id.clone(),
            attachment_id: request.attachment_id.clone(),
            ..Message::default()
        };
        if request.kind == "dm_file_init" {
            let target = if request.group_id.is_empty() {
                private_target(identity, request)?
            } else {
                ensure!(self.peers[&id].group_attachments, FILE_ACCESS);
                self.store.group_for(&identity.code, &request.group_id)?;
                String::new()
            };
            self.store.begin_file(
                identity,
                &target,
                request,
                &mut reply,
                self.limits.undelivered_quota(),
                FileLimits::from_limits(&self.limits),
            )?;
        } else {
            let invalid_id = Rejected("无效的附件编号");
            let uuid = Uuid::parse_str(&request.attachment_id).map_err(|_| invalid_id)?;
            ensure!(uuid.to_string() == request.attachment_id, invalid_id);
            ensure!(
                self.peers[&id].group_attachments
                    || self.store.file_group(&request.attachment_id)?.is_none(),
                FILE_ACCESS
            );
            match request.kind.as_str() {
                "dm_file_chunk" | "dm_file_commit" => {
                    // Whole command under one caller: the connection loop uses the phases
                    // separately so the disk work runs without the state lock.
                    let prepared = self.prepare_file_write(id, identity, request)?;
                    let outcome = self.io.write_blocking(prepared)?;
                    return self.finish_file_write(id, identity, request, outcome);
                }
                "dm_file_get" => {
                    let prepared = self.prepare_file_read(identity, request)?;
                    let (outcome, reply) = self.io.read_blocking(prepared)?;
                    return self.finish_file_read(id, identity, request, outcome, reply);
                }
                "dm_file_cancel" => {
                    // The caller's write phase holds the file lock while it touches disk, and
                    // `command` runs under the state lock only. Without this, a cancel can delete
                    // the row and the staging file in the middle of an append, leaving a `.partial`
                    // with no row. Same contract as chunking: refuse and let the client retry.
                    let _lock = self
                        .io
                        .try_lock(&request.attachment_id)
                        .ok_or(Rejected("该附件正在处理上一个分块，请稍后重试"))?;
                    self.store.cancel_file(identity, &request.attachment_id)?;
                }
                _ => unreachable!(),
            }
        }
        self.deliver(id, reply);
        Ok(())
    }

    /// Phase one of `dm_file_chunk` / `dm_file_commit`: validate and reserve under the state
    /// lock. The returned work touches the disk and must run outside it.
    pub(super) fn prepare_file_write(
        &mut self,
        id: Uuid,
        identity: &Identity,
        request: &Message,
    ) -> Result<PreparedFileWrite> {
        let invalid_id = Rejected("无效的附件编号");
        let uuid = Uuid::parse_str(&request.attachment_id).map_err(|_| invalid_id)?;
        ensure!(uuid.to_string() == request.attachment_id, invalid_id);
        ensure!(
            self.peers[&id].group_attachments
                || self.store.file_group(&request.attachment_id)?.is_none(),
            FILE_ACCESS
        );
        let mut reply = Message {
            kind: request.kind.clone(),
            command_id: request.command_id.clone(),
            attachment_id: request.attachment_id.clone(),
            ..Message::default()
        };
        // One writer per file: the lock is the reservation and is held until the outcome is
        // recorded, so two chunks can never be appended at the same offset.
        let lock = self
            .io
            .try_lock(&request.attachment_id)
            .ok_or(Rejected("该附件正在处理上一个分块，请稍后重试"))?;
        let root = files::root(&self.store.0)?;
        let path = files::file_path(&root, &request.attachment_id)?;
        let work = if request.kind == "dm_file_chunk" {
            let index = file_index(request)?;
            let data = BASE64.decode(&request.file_data).map_err(|_| FILE_CHUNK)?;
            let (_, received, disk) = self.store.upload_state(identity, request, index, &data)?;
            reply.chunk_index = Some(index);
            if disk {
                WriteWork::Append {
                    path: path.with_extension("partial"),
                    received,
                    bytes: data,
                }
            } else {
                WriteWork::Done
            }
        } else {
            match self.store.commit_plan(
                identity,
                &request.attachment_id,
                self.limits.undelivered_quota(),
            )? {
                CommitPlan::Published => WriteWork::Done,
                CommitPlan::Finalize(size) => WriteWork::Finalize {
                    id: request.attachment_id.clone(),
                    path,
                    size,
                },
            }
        };
        Ok(PreparedFileWrite::new(work, Some(lock), reply))
    }

    /// Phase three of the file write commands: record the result and publish.
    pub(super) fn finish_file_write(
        &mut self,
        id: Uuid,
        identity: &Identity,
        request: &Message,
        outcome: FileWriteOutcome,
    ) -> Result<()> {
        let FileWriteOutcome { step, reply, .. } = outcome;
        match step {
            WriteStep::Done => {
                if request.kind == "dm_file_chunk" {
                    self.store.legacy_append(identity, request)?;
                } else if let Some(message) = self.store.commit_file(
                    identity,
                    &request.attachment_id,
                    None,
                    self.limits.undelivered_quota(),
                    &self.limits,
                )? {
                    self.publish_file(identity, &message)?;
                }
            }
            WriteStep::Appended { received, added } => {
                self.store
                    .advance_received(identity, &request.attachment_id, received, added)?;
            }
            WriteStep::Finalized { digest, generation } => {
                if let Some(message) = self.store.commit_file(
                    identity,
                    &request.attachment_id,
                    Some((digest, generation)),
                    self.limits.undelivered_quota(),
                    &self.limits,
                )? {
                    self.publish_file(identity, &message)?;
                }
            }
            WriteStep::Image { .. } => unreachable!("image writes use finish_image_write"),
        }
        self.deliver(id, reply);
        Ok(())
    }

    fn publish_file(&mut self, identity: &Identity, message: &Message) -> Result<()> {
        if message.group_id.is_empty() {
            self.publish_private(&identity.code, message);
            Ok(())
        } else {
            self.publish_group(&identity.code, message)
        }
    }

    /// Phase one of `dm_file_get`: authorize and read metadata under the state lock, touch no file.
    pub(super) fn prepare_file_read(
        &mut self,
        identity: &Identity,
        request: &Message,
    ) -> Result<PreparedFileRead> {
        let index = file_index(request)?;
        let reply = Message {
            kind: request.kind.clone(),
            command_id: request.command_id.clone(),
            attachment_id: request.attachment_id.clone(),
            ..Message::default()
        };
        let uuid = Uuid::parse_str(&request.attachment_id).map_err(|_| FILE_ACCESS)?;
        ensure!(uuid.to_string() == request.attachment_id, FILE_ACCESS);
        self.store.file_read_plan(identity, index, reply)
    }

    /// Phase three of `dm_file_get`: republish only if the file is unchanged and still readable.
    pub(super) fn finish_file_read(
        &mut self,
        id: Uuid,
        identity: &Identity,
        request: &Message,
        outcome: FileReadOutcome,
        mut reply: Message,
    ) -> Result<()> {
        let index = file_index(request)?;
        self.store
            .file_read_recheck(identity, &request.attachment_id, index)?;
        if let Some((path, generation)) = &outcome.checked {
            ensure!(
                super::io::generation(path)? == *generation,
                Rejected("附件在读取过程中发生变化，请重试")
            );
        }
        reply.file_data = BASE64.encode(outcome.bytes);
        reply.chunk_index = Some(index);
        reply.chunk_size = ONLINE_CHUNK_BYTES;
        self.deliver(id, reply);
        Ok(())
    }

    #[cfg(test)]
    pub fn cleanup_files_at(
        &mut self,
        now_utc: DateTime<Utc>,
        min_orphan_age: Duration,
    ) -> Result<CleanupStats> {
        let mut stats = cleanup_database_batches(
            &mut self.store.0,
            now_utc,
            self.limits.undelivered_ttl_days,
            self.limits.delivered_ttl_days,
        )?;
        let active: Vec<_> = self
            .peers
            .values()
            .filter_map(|peer| peer.image.as_ref().map(|image| image.reference.as_str()))
            .collect();
        stats.deleted_orphan_files =
            files::cleanup_orphans(&self.store.0, &active, min_orphan_age)?;
        Ok(stats)
    }
}

pub fn cleanup_maintenance(
    database: &Path,
    online: &std::sync::Mutex<Online>,
) -> Result<CleanupStats> {
    let (ttl_days, delivered_ttl_days) = {
        let state = online
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (
            state.limits.undelivered_ttl_days,
            state.limits.delivered_ttl_days,
        )
    };
    let mut db = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.busy_timeout(Duration::from_secs(5))?;
    let mut stats = cleanup_database_batches(&mut db, Utc::now(), ttl_days, delivered_ttl_days)?;
    let active_owned = online
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .active_image_references();
    let active: Vec<&str> = active_owned.iter().map(String::as_str).collect();
    stats.deleted_orphan_files = files::cleanup_orphans(&db, &active, Duration::from_secs(120))?;
    // One bounded batch per run, on this private connection and in its own transaction, so
    // large legacy databases are accounted for gradually and never under the Online lock.
    match super::storage::calibrate(&db, CALIBRATION_BATCH) {
        Ok(calibration) => stats.calibrated_rows = calibration.scanned,
        Err(error) => eprintln!("storage calibration failed: {error:#}"),
    }
    // 归档数据按保留期过期。与其它维护项一样，每次只处理一个有界批次。
    match crate::archive::cleanup(&db, &crate::archive::config(), Utc::now().timestamp()) {
        Ok(archive) => {
            stats.deleted_archived_messages = archive.deleted_messages;
            stats.deleted_archived_files = archive.deleted_files;
            stats.deleted_archived_files_on_disk = archive.deleted_files_on_disk;
            if archive.failed_files > 0 {
                eprintln!(
                    "archive cleanup could not remove {} files; will retry next run",
                    archive.failed_files
                );
            }
        }
        Err(error) => eprintln!("archive cleanup failed: {error:#}"),
    }
    Ok(stats)
}

pub(super) fn cleanup_database_batches(
    db: &mut Connection,
    now_utc: DateTime<Utc>,
    ttl_days: u32,
    delivered_ttl_days: u32,
) -> Result<CleanupStats> {
    let mut stats = CleanupStats::default();
    if ttl_days > 0 {
        let delta = TimeDelta::try_days(i64::from(ttl_days)).context("无效的未确认消息过期天数")?;
        let cutoff = now_utc - delta;
        let cutoff_upper =
            (cutoff + TimeDelta::seconds(2)).to_rfc3339_opts(SecondsFormat::Secs, true);
        let mut cursor: Option<(String, i64)> = None;
        loop {
            let batch: Vec<(i64, String)> = match &cursor {
                None => {
                    let mut stmt = db.prepare(
                        "SELECT id, created_at FROM chat_messages
                         WHERE kind='private' AND delivery_state='sent' AND created_at < ?1
                         ORDER BY created_at ASC, id ASC LIMIT ?2",
                    )?;
                    stmt.query_map(params![cutoff_upper, TTL_CLEANUP_BATCH as i64], |row| {
                        Ok((row.get(0)?, row.get(1)?))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?
                }
                Some((last_created, last_id)) => {
                    let mut stmt = db.prepare(
                        "SELECT id, created_at FROM chat_messages
                         WHERE kind='private' AND delivery_state='sent'
                           AND created_at < ?1
                           AND (created_at, id) > (?2, ?3)
                         ORDER BY created_at ASC, id ASC LIMIT ?4",
                    )?;
                    stmt.query_map(
                        params![
                            cutoff_upper,
                            last_created,
                            last_id,
                            TTL_CLEANUP_BATCH as i64
                        ],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )?
                    .collect::<rusqlite::Result<Vec<_>>>()?
                }
            };
            if batch.is_empty() {
                break;
            }
            let count = batch.len();
            let last = batch.last().map(|(id, ts)| (ts.clone(), *id));
            let mut delete_ids = Vec::new();
            for (id, ts) in batch {
                match DateTime::parse_from_rfc3339(&ts) {
                    Ok(parsed) if parsed.with_timezone(&Utc) <= cutoff => delete_ids.push(id),
                    Ok(_) => {}
                    Err(_) => stats.skipped_invalid_timestamps += 1,
                }
            }
            if !delete_ids.is_empty() {
                let placeholders = vec!["?"; delete_ids.len()].join(",");
                let sql = format!(
                    "DELETE FROM chat_messages WHERE kind='private' AND delivery_state='sent' AND id IN ({placeholders})"
                );
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                stats.deleted_messages +=
                    tx.execute(&sql, rusqlite::params_from_iter(delete_ids.iter()))?;
                tx.commit()?;
            }
            cursor = last;
            if count < TTL_CLEANUP_BATCH {
                break;
            }
        }
    }

    if delivered_ttl_days > 0 {
        let delta = TimeDelta::try_days(i64::from(delivered_ttl_days))
            .context("无效的已送达消息保留天数")?;
        let cutoff = now_utc - delta;
        let cutoff_upper =
            (cutoff + TimeDelta::seconds(2)).to_rfc3339_opts(SecondsFormat::Secs, true);
        let mut cursor: Option<(String, i64)> = None;
        loop {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let batch: Vec<(i64, String)> = match &cursor {
                None => {
                    let mut stmt = tx.prepare(
                        "SELECT id, created_at FROM chat_messages
                         WHERE kind='private' AND delivery_state='delivered' AND created_at < ?1
                         ORDER BY created_at ASC, id ASC LIMIT ?2",
                    )?;
                    stmt.query_map(params![cutoff_upper, TTL_CLEANUP_BATCH as i64], |row| {
                        Ok((row.get(0)?, row.get(1)?))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?
                }
                Some((last_created, last_id)) => {
                    let mut stmt = tx.prepare(
                        "SELECT id, created_at FROM chat_messages
                         WHERE kind='private' AND delivery_state='delivered'
                           AND created_at < ?1
                           AND (created_at, id) > (?2, ?3)
                         ORDER BY created_at ASC, id ASC LIMIT ?4",
                    )?;
                    stmt.query_map(
                        params![
                            cutoff_upper,
                            last_created,
                            last_id,
                            TTL_CLEANUP_BATCH as i64
                        ],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )?
                    .collect::<rusqlite::Result<Vec<_>>>()?
                }
            };
            if batch.is_empty() {
                tx.commit()?;
                break;
            }
            let count = batch.len();
            cursor = batch.last().map(|(id, ts)| (ts.clone(), *id));
            let mut delete_ids = Vec::new();
            for (id, ts) in batch {
                match DateTime::parse_from_rfc3339(&ts) {
                    Ok(parsed) if parsed.with_timezone(&Utc) <= cutoff => delete_ids.push(id),
                    Ok(_) => {}
                    Err(_) => stats.skipped_invalid_timestamps += 1,
                }
            }
            if !delete_ids.is_empty() {
                let placeholders = vec!["?"; delete_ids.len()].join(",");
                let sql = format!(
                    "DELETE FROM chat_messages WHERE kind='private' AND delivery_state='delivered' AND id IN ({placeholders})"
                );
                stats.deleted_messages +=
                    tx.execute(&sql, rusqlite::params_from_iter(delete_ids.iter()))?;
            }
            tx.commit()?;
            if count < TTL_CLEANUP_BATCH {
                break;
            }
        }
    }

    let now_ts = now_utc.timestamp();
    loop {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let removed_ids: Vec<String> = {
            let mut stmt = tx.prepare(
                "DELETE FROM online_files
                 WHERE id IN (
                     SELECT id FROM online_files
                     WHERE (chat_id IS NULL AND expires<=?1)
                        OR (chat_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM chat_messages m WHERE m.id=online_files.chat_id))
                     LIMIT ?2
                 )
                 RETURNING id",
            )?;
            stmt.query_map(params![now_ts, FILE_CLEANUP_BATCH as i64], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let count = removed_ids.len();
        stats.deleted_file_rows += count;
        if count > 0 {
            let placeholders = vec!["?"; count].join(",");
            let sql = format!("DELETE FROM online_file_chunks WHERE file_id IN ({placeholders})");
            stats.deleted_chunks +=
                tx.execute(&sql, rusqlite::params_from_iter(removed_ids.iter()))?;
        }
        tx.commit()?;
        if count < FILE_CLEANUP_BATCH {
            break;
        }
    }

    loop {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let stray_ids: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT DISTINCT file_id FROM online_file_chunks c
                 WHERE NOT EXISTS (SELECT 1 FROM online_files f WHERE f.id=c.file_id)
                 LIMIT ?1",
            )?;
            stmt.query_map([FILE_CLEANUP_BATCH as i64], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        if stray_ids.is_empty() {
            break;
        }
        let count = stray_ids.len();
        let placeholders = vec!["?"; count].join(",");
        let sql = format!("DELETE FROM online_file_chunks WHERE file_id IN ({placeholders})");
        stats.deleted_chunks += tx.execute(&sql, rusqlite::params_from_iter(stray_ids.iter()))?;
        tx.commit()?;
        if count < FILE_CLEANUP_BATCH {
            break;
        }
    }
    // 仅 incremental auto_vacuum 的库会真正归还页；其他库上是空操作。
    let _ = db.execute_batch("PRAGMA incremental_vacuum(4096);");
    Ok(stats)
}

impl Store {
    pub(super) fn private_message_state(
        db: &Connection,
        key: &str,
        author: &str,
        message_id: &str,
    ) -> Result<Option<String>> {
        Ok(db
            .query_row(
                "SELECT delivery_state FROM chat_messages
                 WHERE kind='private' AND conversation_key=?1 AND sender_code=?2 AND message_id=?3",
                params![key, author, message_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub(super) fn check_undelivered_quota(
        db: &Connection,
        target: &str,
        quota: Quota,
        incoming_bytes: i64,
    ) -> Result<()> {
        if quota.limit == 0 && quota.bytes == 0 {
            return Ok(());
        }
        let (count, bytes): (i64, i64) = db.query_row(
            "SELECT COUNT(*), COALESCE(SUM(length(CAST(content AS BLOB))+COALESCE(online_image_size, length(CAST(online_image AS BLOB)), 0)+COALESCE(online_file_size,0)),0)
             FROM chat_messages
             WHERE kind='private' AND target_code=?1 AND delivery_state='sent' AND recalled=0",
            params![target],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if quota.limit > 0 {
            ensure!(count < quota.limit as i64, UNDELIVERED_FULL);
        }
        if quota.bytes > 0 {
            // The message being sent counts too: checking only the existing sum would let a
            // large file land while the inbox sits just below the limit.
            ensure!(
                bytes.saturating_add(incoming_bytes) <= quota.bytes as i64,
                UNDELIVERED_BYTES_FULL
            );
        }
        Ok(())
    }

    pub(super) fn insert_online_message(
        &mut self,
        spec: OnlineMessage<'_>,
        limits: &OnlineLimits,
    ) -> Result<InsertOutcome> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(delivery_state) = tx
            .query_row(
                "SELECT delivery_state FROM chat_messages
                 WHERE kind=?1 AND conversation_key=?2 AND sender_code=?3 AND message_id=?4",
                params![spec.kind, spec.key, spec.author, spec.message.message_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            return Ok(InsertOutcome::Duplicate { delivery_state });
        }
        // The idempotent resend above is answered even when the budget is full; only a new
        // row is charged, using the logical size of everything it will store.
        let crypto_bytes = spec
            .message
            .crypto
            .as_ref()
            .and_then(|value| serde_json::to_string(value).ok())
            .map_or(0, |s| s.len() as i64);
        let incoming = (spec.message.content.len() as i64)
            .saturating_add(crypto_bytes)
            .saturating_add(spec.image.map_or(0, |image| image.size))
            .saturating_add(spec.file_size);
        if spec.kind == "private" {
            Self::check_undelivered_quota(&tx, spec.target, spec.undelivered, incoming)?;
        }
        super::storage::check_budget(&tx, spec.author, spec.kind, incoming, limits)?;
        let changed = Self::persist_chat(
            &tx,
            spec.message,
            spec.kind,
            spec.key,
            spec.author,
            spec.target,
            None,
        )?;
        if let Some(image) = spec.image.filter(|_| changed) {
            tx.execute(
                "UPDATE chat_messages SET online_image_ref=?,online_image_size=?,online_image_sha256=? WHERE kind=? AND conversation_key=? AND sender_code=? AND message_id=?",
                params![
                    image.reference,
                    image.size,
                    image.digest,
                    spec.kind,
                    spec.key,
                    spec.author,
                    spec.message.message_id
                ],
            )?;
        }
        tx.commit()?;
        Ok(if changed {
            InsertOutcome::Inserted
        } else {
            InsertOutcome::Duplicate {
                delivery_state: spec.message.delivery_state.clone(),
            }
        })
    }

    fn begin_file(
        &self,
        identity: &Identity,
        target: &str,
        request: &Message,
        reply: &mut Message,
        quota: Quota,
        file_limits: FileLimits,
    ) -> Result<()> {
        let name = &request.file_name;
        let size = request.logical_size;
        ensure!(
            (0..=MAX_ONLINE_FILE_BYTES).contains(&size)
                && (1..=255).contains(&name.len())
                && !name.ends_with(['.', ' '])
                && !name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*'])
                && !name.chars().any(char::is_control),
            Rejected("文件名无效，或文件超过 32 MiB")
        );
        if request.group_id.is_empty() {
            self.resolve_dm_target(&identity.code, target)?;
            // Pre-check with the declared size so an oversized file is refused before any row
            // or staging file exists; `commit_file` re-checks with the actual size.
            Self::check_undelivered_quota(&self.0, target, quota, size)?;
        }
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().timestamp();
        let expires = now + 24 * 60 * 60;
        let inserted = self.0.execute(
            "INSERT INTO online_files(id,owner,recipient,name,size,expires,disk_backed,group_id)
             SELECT ?1,?2,?3,?4,?5,?6,1,NULLIF(?8,'') WHERE (SELECT COALESCE(SUM(size),0) FROM online_files)<=?9-?5
               AND (SELECT COUNT(*) FROM online_files)<?10
               AND (SELECT COUNT(*) FROM online_files WHERE owner=?2 AND chat_id IS NULL AND expires>?7)<?11",
            params![
                id,
                identity.code,
                target,
                name,
                size,
                expires,
                now,
                request.group_id,
                // 0 disables the byte budget, matching `--image-budget-bytes`.
                if file_limits.budget_bytes == 0 {
                    i64::MAX
                } else {
                    file_limits.budget_bytes.min(i64::MAX as u64) as i64
                },
                file_limits.max_count.min(i64::MAX as usize) as i64,
                file_limits.max_pending_per_owner.min(i64::MAX as usize) as i64
            ],
        )?;
        ensure!(
            inserted == 1,
            Rejected("附件存储配额已满，或该账号有过多未完成的上传")
        );
        reply.attachment_id.clone_from(&id);
        reply.upload_id = id;
        reply.chunk_size = ONLINE_CHUNK_BYTES;
        reply.expires_at = DateTime::from_timestamp(expires, 0)
            .expect("valid expiry")
            .to_rfc3339_opts(SecondsFormat::Secs, true);
        Ok(())
    }

    pub(super) fn file_group(&self, id: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row(
                "SELECT group_id FROM online_files WHERE id=?",
                [id],
                |row| row.get(0),
            )
            .optional()?
            .flatten())
    }

    /// Checks an upload chunk against the database and returns `(size, received, disk_backed)`.
    /// Nothing is written: the caller appends to disk outside the state lock first.
    pub(super) fn upload_state(
        &self,
        identity: &Identity,
        request: &Message,
        index: i64,
        data: &[u8],
    ) -> Result<(i64, i64, bool)> {
        let (size, received, disk): (i64, i64, bool) = self.0.query_row(
            "SELECT size,received,disk_backed FROM online_files f WHERE id=? AND owner=? AND chat_id IS NULL AND expires>?
             AND (f.group_id IS NULL OR EXISTS (SELECT 1 FROM online_group_members g WHERE g.group_id=f.group_id AND g.user_code=f.owner))",
            params![request.attachment_id, identity.code, Utc::now().timestamp()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).optional()?.ok_or(FILE_ACCESS)?;
        let expected = (size - received).min(ONLINE_CHUNK_BYTES);
        ensure!(
            expected > 0 && data.len() as i64 == expected && received == index * ONLINE_CHUNK_BYTES,
            FILE_CHUNK
        );
        Ok((size, received, disk))
    }

    /// Stores a chunk of a pre-disk upload in SQLite; kept so old in-flight uploads still finish.
    pub(super) fn legacy_append(&mut self, identity: &Identity, request: &Message) -> Result<()> {
        let index = file_index(request)?;
        let data = BASE64.decode(&request.file_data).map_err(|_| FILE_CHUNK)?;
        let (_, received, _) = self.upload_state(identity, request, index, &data)?;
        let tx = self.0.transaction()?;
        tx.execute(
            "INSERT INTO online_file_chunks(file_id,chunk_index,data) VALUES (?,?,?)",
            params![request.attachment_id, index, data],
        )?;
        let changed = tx.execute(
            "UPDATE online_files SET received=received+? WHERE id=? AND received=?",
            params![data.len() as i64, request.attachment_id, received],
        )?;
        ensure!(changed == 1, FILE_CHUNK);
        tx.commit()?;
        Ok(())
    }

    /// Advances `received` only if nobody else moved it while the chunk was being written.
    pub(super) fn advance_received(
        &self,
        identity: &Identity,
        id: &str,
        received: i64,
        added: i64,
    ) -> Result<()> {
        let changed = self.0.execute(
            "UPDATE online_files SET received=received+?1 WHERE id=?2 AND owner=?3 AND chat_id IS NULL AND received=?4",
            params![added, id, identity.code, received],
        )?;
        ensure!(changed == 1, FILE_CHUNK);
        Ok(())
    }

    /// Decides what a commit needs: nothing if already published, otherwise the file to seal.
    pub(super) fn commit_plan(
        &mut self,
        identity: &Identity,
        id: &str,
        quota: Quota,
    ) -> Result<CommitPlan> {
        type Row = (String, i64, i64, Option<i64>, bool, Option<String>);
        let row: Option<Row> = self
            .0
            .query_row(
                "SELECT recipient,size,received,chat_id,disk_backed,group_id FROM online_files f
                 WHERE id=? AND owner=? AND (chat_id IS NOT NULL OR expires>?)
                 AND (f.group_id IS NULL OR EXISTS (SELECT 1 FROM online_group_members g WHERE g.group_id=f.group_id AND g.user_code=f.owner))",
                params![id, identity.code, Utc::now().timestamp()],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((recipient, size, received, published, disk, group)) = row else {
            return Err(FILE_ACCESS.into());
        };
        if published.is_some() {
            return Ok(CommitPlan::Published);
        }
        ensure!(size == received, Rejected("文件尚未完整上传"));
        if group.is_none()
            && let Err(error) = Self::check_undelivered_quota(&self.0, &recipient, quota, size)
        {
            self.discard_upload(identity, id, disk)?;
            return Err(error);
        }
        Ok(if disk {
            CommitPlan::Finalize(size)
        } else {
            CommitPlan::Published
        })
    }

    fn discard_upload(&mut self, identity: &Identity, id: &str, disk: bool) -> Result<()> {
        // Both deletes must land together: a file row without its chunks (or the reverse) would
        // be a leak that no later path reclaims.
        let tx = self.0.transaction()?;
        tx.execute(
            "DELETE FROM online_files WHERE id=? AND owner=? AND chat_id IS NULL",
            params![id, identity.code],
        )?;
        tx.execute("DELETE FROM online_file_chunks WHERE file_id=?", [id])?;
        tx.commit()?;
        if disk {
            remove_if_exists(
                &files::file_path(&files::root(&self.0)?, id)?.with_extension("partial"),
            );
        }
        Ok(())
    }

    /// Publishes a fully received upload. `sealed` carries the digest and generation computed
    /// outside the lock; it is re-checked against the disk before the row is written.
    pub(super) fn commit_file(
        &mut self,
        identity: &Identity,
        id: &str,
        sealed: Option<(String, Generation)>,
        quota: Quota,
        limits: &OnlineLimits,
    ) -> Result<Option<Message>> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some((recipient, name, size, received, published, disk, group)) = tx.query_row(
                "SELECT recipient,name,size,received,chat_id,disk_backed,group_id FROM online_files f
             WHERE id=? AND owner=? AND (chat_id IS NOT NULL OR expires>?)
             AND (f.group_id IS NULL OR EXISTS (SELECT 1 FROM online_group_members g WHERE g.group_id=f.group_id AND g.user_code=f.owner))",
                params![id, identity.code, Utc::now().timestamp()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, Option<i64>>(4)?,
                        row.get::<_, bool>(5)?,
                        row.get::<_, Option<String>>(6)?,
                    ))
                },
            )
            .optional()? else { return Err(FILE_ACCESS.into()) };
        if published.is_some() {
            return Ok(None);
        }
        // `commit_plan` already checked these before the disk phase sealed the file, so a
        // failure here means the row changed underneath us. Either way the sealed file is
        // unreferenced once the row is gone, so both are dropped together instead of
        // leaving `file-<id>` behind for the orphan sweep to find.
        let validated = (|| -> Result<Option<String>> {
            ensure!(size == received, Rejected("文件尚未完整上传"));
            if !disk {
                return Ok(None);
            }
            let (digest, generation) = sealed.ok_or(Rejected("文件尚未完成校验"))?;
            let path = files::file_path(&files::root(&tx)?, id)?;
            ensure!(
                super::io::generation(&path)? == generation && generation.0 == size as u64,
                Rejected("附件在提交过程中发生变化")
            );
            Ok(Some(digest))
        })();
        let digest = match validated {
            Ok(digest) => digest,
            Err(error) => {
                tx.rollback()?;
                self.discard_upload(identity, id, disk)?;
                if disk {
                    remove_if_exists(&files::file_path(&files::root(&self.0)?, id)?);
                }
                return Err(error);
            }
        };
        let caption_bytes = format!("[文件] {name}").len() as i64;
        let verdict = if group.is_none() {
            // Re-check with the actual size inside the same IMMEDIATE transaction so two
            // concurrent commits cannot both pass a pre-check taken before they wrote.
            Self::check_undelivered_quota(
                &tx,
                &recipient,
                quota,
                size.saturating_add(caption_bytes),
            )
        } else {
            Ok(())
        }
        .and_then(|()| {
            super::storage::check_budget(
                &tx,
                &identity.code,
                if group.is_some() {
                    "online_group"
                } else {
                    "private"
                },
                // Charge exactly what the insert trigger will count: the file plus its caption.
                size.saturating_add(caption_bytes),
                limits,
            )
        });
        if let Err(error) = verdict {
            tx.rollback()?;
            self.discard_upload(identity, id, disk)?;
            if disk {
                remove_if_exists(&files::file_path(&files::root(&self.0)?, id)?);
            }
            return Err(error);
        }
        let (kind, key, room, wire_kind) = match &group {
            Some(group) => {
                let name: String = tx.query_row(
                    "SELECT name FROM online_groups WHERE id=?",
                    [group],
                    |row| row.get(0),
                )?;
                ("online_group", group.clone(), name, "group_message")
            }
            None => (
                "private",
                conversation(&identity.code, &recipient),
                String::new(),
                "private_chat",
            ),
        };
        let created_at = now();
        let content = format!("[文件] {name}");
        let chat_id = tx.query_row(
            "INSERT INTO chat_messages(message_id,kind,conversation_key,room,sender_username,sender_code,target_code,content,created_at,online_file_size)
             VALUES (?,?,?,?,?,?,?,?,?,?) RETURNING id",
            params![id, kind, key, room, identity.username, identity.code, recipient, content, created_at, size],
            |row| row.get::<_, i64>(0),
        )?;
        tx.execute(
            "UPDATE online_files SET chat_id=?,disk_sha256=? WHERE id=?",
            params![chat_id, digest, id],
        )?;
        Self::prune_conversation(&tx, kind, &key)?;
        tx.commit()?;
        Ok(Some(Message {
            kind: wire_kind.into(),
            message_id: id.into(),
            username: identity.username.clone(),
            user_code: identity.display_code.clone(),
            target_user_code: recipient,
            group_id: group.unwrap_or_default(),
            room,
            content,
            created_at,
            delivery_state: "sent".into(),
            attachment_id: id.into(),
            file_name: name,
            logical_size: size,
            ..Message::default()
        }))
    }
    /// Authorizes a chunk read and returns what the lock-free phase needs; reads no file bytes.
    pub(super) fn file_read_plan(
        &self,
        identity: &Identity,
        index: i64,
        mut reply: Message,
    ) -> Result<PreparedFileRead> {
        let (name, size, digest, legacy): (String, i64, Option<String>, Option<Vec<u8>>) = self
            .0
            .query_row(
                "SELECT f.name,f.size,f.disk_sha256,CASE WHEN f.disk_sha256 IS NULL THEN c.data END FROM online_files f
             JOIN chat_messages m ON m.id=f.chat_id AND m.recalled=0
             LEFT JOIN online_file_chunks c ON c.file_id=f.id AND c.chunk_index=?1
             WHERE f.id=?2 AND ((f.group_id IS NULL AND (f.owner=?3 OR f.recipient=?3))
               OR (f.group_id IS NOT NULL AND EXISTS (SELECT 1 FROM online_group_members g
                      WHERE g.group_id=f.group_id AND g.user_code=?3 AND m.id>g.joined_after)))
               AND (f.disk_sha256 IS NOT NULL OR c.chunk_index IS NOT NULL OR (f.size=0 AND ?1=0))",
                params![index, reply.attachment_id, identity.code],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?
            .ok_or(FILE_ACCESS)?;
        reply.file_name = name;
        reply.logical_size = size;
        let offset = index * ONLINE_CHUNK_BYTES;
        ensure!(
            (0..=MAX_ONLINE_FILE_BYTES).contains(&size),
            "在线文件记录大小无效"
        );
        ensure!((size > offset) || (size == 0 && index == 0), FILE_CHUNK);
        let source = match digest {
            Some(digest) => ReadSource::Disk {
                id: reply.attachment_id.clone(),
                path: files::file_path(&files::root(&self.0)?, &reply.attachment_id)?,
                size,
                offset,
                expected: digest,
            },
            None => ReadSource::Stored(legacy.unwrap_or_default()),
        };
        Ok(PreparedFileRead { source, reply })
    }

    /// Re-checks authorization and the file's chunk range before the bytes are published.
    pub(super) fn file_read_recheck(
        &self,
        identity: &Identity,
        id: &str,
        index: i64,
    ) -> Result<()> {
        // Reuses the plan call purely for its checks; the returned read is discarded.
        self.file_read_plan(
            identity,
            index,
            Message {
                attachment_id: id.to_owned(),
                ..Message::default()
            },
        )
        .map(|_| ())
    }

    fn cancel_file(&mut self, identity: &Identity, id: &str) -> Result<()> {
        let tx = self.0.transaction()?;
        let removed = tx.execute(
            "DELETE FROM online_files WHERE id=? AND owner=? AND chat_id IS NULL",
            params![id, identity.code],
        )?;
        ensure!(removed == 1, FILE_ACCESS);
        tx.execute("DELETE FROM online_file_chunks WHERE file_id=?", [id])?;
        tx.commit()?;
        if let Ok(root) = files::root(&self.0)
            && let Ok(path) = files::file_path(&root, id)
        {
            remove_if_exists(&path.with_extension("partial"));
        }
        Ok(())
    }
}

fn file_index(request: &Message) -> Result<i64> {
    let index = request.chunk_index.unwrap_or(0);
    ensure!((0..MAX_FILE_CHUNKS).contains(&index), FILE_CHUNK);
    Ok(index)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use tokio::{
        sync::{mpsc, oneshot},
        time::timeout,
    };

    use super::*;
    use crate::online::OnlineLimits;

    const PNG_1X1_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jR1sAAAAASUVORK5CYII=";

    fn setup_accounts(db: &Path, limits: OnlineLimits) -> Result<Online> {
        let store = Store::open(db)?;
        for code in ["alice", "bobby", "carol"] {
            store.0.execute(
                "INSERT INTO accounts (username,normalized_username,user_code,normalized_code,password_hash,created_at) VALUES (?1,?1,?1,?1,'fixture','')",
                [code],
            )?;
        }
        Ok(Online::with_limits(store, None, None, limits))
    }

    fn connect_peer(online: &mut Online, code: &str) -> Result<(Uuid, mpsc::Receiver<Message>)> {
        let id = Uuid::new_v4();
        let (sender, receiver) = mpsc::channel(64);
        online.register(
            id,
            Identity {
                code: code.into(),
                username: code.into(),
                display_code: code.into(),
            },
            sender,
            true,
            true,
        )?;
        Ok((id, receiver))
    }

    fn test_identity(code: &str) -> Identity {
        Identity {
            username: code.into(),
            display_code: code.to_uppercase(),
            code: code.into(),
        }
    }

    fn seed_file_for_download(
        online: &mut Online,
        owner: &str,
        recipient: &str,
        size: i64,
    ) -> Result<String> {
        let id = Uuid::new_v4().to_string();
        let root = files::root(&online.store.0)?;
        fs::create_dir_all(&root)?;
        let path = files::file_path(&root, &id)?;
        fs::write(&path, vec![0u8; size as usize])?;
        let digest = files::checksum(&path, size)?;
        let chat_id: i64 = online.store.0.query_row(
            "INSERT INTO chat_messages(message_id,kind,conversation_key,sender_username,sender_code,target_code,content,created_at,online_file_size)
             VALUES (?1,'private','fixture','Fixture',?2,?3,'[文件] fixture','2026-11-28T00:00:00Z',?4) RETURNING id",
            params![id, owner, recipient, size],
            |row| row.get(0),
        )?;
        online.store.0.execute(
            "INSERT INTO online_files(id,owner,recipient,name,size,received,expires,chat_id,disk_backed,disk_sha256)
             VALUES (?1,?2,?3,'fixture.bin',?4,?4,?5,?6,1,?7)",
            params![
                id,
                owner,
                recipient,
                size,
                Utc::now().timestamp() + 3600,
                chat_id,
                digest
            ],
        )?;
        Ok(id)
    }

    #[tokio::test]
    async fn repeated_first_chunk_download_does_not_serialize_all_commands() -> Result<()> {
        let root = std::env::temp_dir().join(format!("lan-chat-file-lock-{}", Uuid::new_v4()));
        fs::create_dir_all(&root)?;
        let mut online = setup_accounts(&root.join("chat.db"), OnlineLimits::default())?;
        let (sender_id, _) = connect_peer(&mut online, "alice")?;
        let (receiver_id, mut receiver) = connect_peer(&mut online, "bobby")?;
        let file_id = seed_file_for_download(&mut online, "alice", "bobby", 1024)?;
        let (entered_tx, entered_rx) = oneshot::channel();
        let (resume_tx, resume_rx) = oneshot::channel();
        online.io.set_test_pause(entered_tx, resume_rx);
        let io = online.io.clone();
        let state = Arc::new(Mutex::new(online));
        let alice = test_identity("alice");
        let request = Message {
            kind: "dm_file_get".into(),
            attachment_id: file_id,
            chunk_index: Some(0),
            ..Message::default()
        };

        let reader_state = Arc::clone(&state);
        let reader_request = request.clone();
        let read = tokio::spawn(async move {
            let prepared = reader_state
                .lock()
                .unwrap()
                .prepare_file_read(&alice, &reader_request)?;
            let (outcome, reply) = io.read_prepared(prepared).await?;
            reader_state.lock().unwrap().finish_file_read(
                sender_id,
                &alice,
                &reader_request,
                outcome,
                reply,
            )
        });

        timeout(Duration::from_secs(5), entered_rx).await??;
        state.lock().unwrap().command(
            receiver_id,
            Message {
                kind: "dm_contacts".into(),
                ..Message::default()
            },
        );
        let mut answered = false;
        while let Ok(message) = receiver.try_recv() {
            answered |= message.kind == "dm_contacts";
        }
        assert!(answered, "其他命令应在文件读取等待磁盘时完成");

        resume_tx.send(()).unwrap();
        let read_result = timeout(Duration::from_secs(5), read).await?;
        assert!(matches!(&read_result, Ok(Ok(()))), "{read_result:?}");
        drop(state);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    fn begin_upload(online: &mut Online, peer: Uuid, size: i64) -> Result<String> {
        let identity = test_identity("alice");
        let mut reply = Message::default();
        online.store.begin_file(
            &identity,
            "bobby",
            &Message {
                kind: "dm_file_init".into(),
                target_user_code: "bobby".into(),
                file_name: "a.bin".into(),
                logical_size: size,
                ..Message::default()
            },
            &mut reply,
            Quota { limit: 0, bytes: 0 },
            FileLimits {
                max_pending_per_owner: 4,
                ..FileLimits::from_limits(&OnlineLimits::default())
            },
        )?;
        let _ = peer;
        Ok(reply.attachment_id)
    }

    fn chunk_request(file_id: &str, index: i64, data: &[u8]) -> Message {
        Message {
            kind: "dm_file_chunk".into(),
            attachment_id: file_id.into(),
            chunk_index: Some(index),
            file_data: BASE64.encode(data),
            ..Message::default()
        }
    }

    #[test]
    fn file_budget_is_configurable_and_counted_in_the_recipient_quota() -> Result<()> {
        let root = std::env::temp_dir().join(format!("lan-chat-file-budget-{}", Uuid::new_v4()));
        fs::create_dir_all(&root)?;
        let online = setup_accounts(&root.join("chat.db"), OnlineLimits::default())?;
        let alice = test_identity("alice");
        let init = |size: i64, budget: u64, bytes: usize| {
            online.store.begin_file(
                &alice,
                "bobby",
                &Message {
                    kind: "dm_file_init".into(),
                    target_user_code: "bobby".into(),
                    file_name: "a.bin".into(),
                    logical_size: size,
                    ..Message::default()
                },
                &mut Message::default(),
                Quota { limit: 0, bytes },
                FileLimits {
                    budget_bytes: budget,
                    max_count: 20000,
                    max_pending_per_owner: 4,
                },
            )
        };
        init(10, 20, 0)?;
        let error = init(11, 20, 0).unwrap_err();
        assert!(format!("{error:#}").contains("附件存储配额已满"));
        init(11, 21, 0)?;

        // A published file's size counts toward the recipient's undelivered bytes.
        online.store.0.execute(
            "INSERT INTO chat_messages(message_id,kind,conversation_key,sender_username,sender_code,target_code,content,created_at,online_file_size)
             VALUES ('f1','private','alice:bobby','alice','alice','bobby','[文件] a','2026-11-28T00:00:00Z',1000)",
            [],
        )?;
        let error = Store::check_undelivered_quota(
            &online.store.0,
            "bobby",
            Quota {
                limit: 0,
                bytes: 1000,
            },
            1,
        )
        .unwrap_err();
        assert!(format!("{error:#}").contains("待接收的消息数据已达上限"));
        drop(online);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn online_file_bytes_count_toward_undelivered_quota() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lan-chat-file-quota-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        let online = setup_accounts(
            &dir.join("chat.db"),
            OnlineLimits {
                undelivered_per_target: 10,
                undelivered_bytes_per_target: 64 * 1024 * 1024,
                ..OnlineLimits::default()
            },
        )?;
        online.store.0.execute(
            "INSERT INTO chat_messages(message_id,kind,conversation_key,sender_username,sender_code,target_code,content,delivery_state,created_at,online_file_size)
             VALUES ('file-1','private','fixture','Alice','alice','bob','[文件] a','sent','2026-11-28T00:00:00Z',?1)",
            [40 * 1024 * 1024],
        )?;
        // 40 MiB already pending plus a 32 MiB file exceeds the 64 MiB inbox budget; the
        // declared size must be counted, not just the bytes already stored.
        let error = Store::check_undelivered_quota(
            &online.store.0,
            "bob",
            Quota {
                limit: 10,
                bytes: 64 * 1024 * 1024,
            },
            32 * 1024 * 1024,
        )
        .unwrap_err();
        assert!(format!("{error:#}").contains("待接收的消息数据已达上限"));

        // A file that fits (40 + 20 MiB) still passes.
        Store::check_undelivered_quota(
            &online.store.0,
            "bob",
            Quota {
                limit: 10,
                bytes: 64 * 1024 * 1024,
            },
            20 * 1024 * 1024,
        )?;
        drop(online);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn online_file_commit_idempotent_at_budget_boundary() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lan-chat-file-idem-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        let mut online = setup_accounts(
            &dir.join("chat.db"),
            OnlineLimits {
                undelivered_per_target: 10,
                undelivered_bytes_per_target: 64 * 1024 * 1024,
                ..OnlineLimits::default()
            },
        )?;
        let (alice_id, mut alice_rx) = connect_peer(&mut online, "alice")?;
        let alice = test_identity("alice");
        online.handle_command(
            alice_id,
            &alice,
            &Message {
                kind: "dm_file_init".into(),
                target_user_code: "bobby".into(),
                file_name: "big.bin".into(),
                logical_size: 4,
                ..Message::default()
            },
        )?;
        let file_id = alice_rx.try_recv()?.attachment_id;
        online.handle_command(alice_id, &alice, &chunk_request(&file_id, 0, b"data"))?;
        // Fill bobby's inbox to exactly the byte limit including the file and its caption,
        // then resend the already published file: the idempotent path must answer without a
        // second quota charge.
        let fill = 64 * 1024 * 1024 - 4 - "[文件] big.bin".len() as i64 - 1;
        online.store.0.execute(
            "INSERT INTO chat_messages(message_id,kind,conversation_key,sender_username,sender_code,target_code,content,delivery_state,created_at,online_file_size)
             VALUES ('fill','private','fixture','Alice','alice','bobby','x','sent','2026-11-28T00:00:01Z',?1)",
            [fill],
        )?;
        online.handle_command(
            alice_id,
            &alice,
            &Message {
                kind: "dm_file_commit".into(),
                attachment_id: file_id.clone(),
                ..Message::default()
            },
        )?;
        // Repeating the commit is a no-op: the row is already published.
        let before: i64 =
            online
                .store
                .0
                .query_row("SELECT COUNT(*) FROM chat_messages", [], |row| row.get(0))?;
        online.handle_command(
            alice_id,
            &alice,
            &Message {
                kind: "dm_file_commit".into(),
                attachment_id: file_id,
                ..Message::default()
            },
        )?;
        let after: i64 =
            online
                .store
                .0
                .query_row("SELECT COUNT(*) FROM chat_messages", [], |row| row.get(0))?;
        assert_eq!(before, after, "idempotent commit must not insert twice");
        drop(online);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn per_owner_pending_upload_cap_is_configurable() -> Result<()> {
        let root = std::env::temp_dir().join(format!("lan-chat-file-owner-{}", Uuid::new_v4()));
        fs::create_dir_all(&root)?;
        let online = setup_accounts(&root.join("chat.db"), OnlineLimits::default())?;
        let alice = test_identity("alice");
        let init = |pending_cap: usize| {
            online.store.begin_file(
                &alice,
                "bobby",
                &Message {
                    kind: "dm_file_init".into(),
                    target_user_code: "bobby".into(),
                    file_name: "a.bin".into(),
                    logical_size: 1,
                    ..Message::default()
                },
                &mut Message::default(),
                Quota { limit: 0, bytes: 0 },
                FileLimits {
                    max_pending_per_owner: pending_cap,
                    ..FileLimits::from_limits(&OnlineLimits::default())
                },
            )
        };
        // Two slots: the third upload is refused for this owner even though the global row
        // budget is untouched.
        init(2)?;
        init(2)?;
        assert!(init(2).is_err());
        drop(online);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn maintenance_calibrates_legacy_rows_on_its_own_connection() -> Result<()> {
        let root = std::env::temp_dir().join(format!("lan-chat-maint-cal-{}", Uuid::new_v4()));
        fs::create_dir_all(&root)?;
        let db = root.join("chat.db");
        let online = setup_accounts(&db, OnlineLimits::default())?;
        online.store.0.execute(
            "INSERT INTO chat_messages(message_id,kind,conversation_key,sender_username,sender_code,target_code,content,created_at,storage_counted)
             VALUES ('legacy','private','alice:bobby','alice','alice','bobby','12345','2026-11-28T00:00:00Z',0)",
            [],
        )?;
        let state = Mutex::new(online);
        let stats = cleanup_maintenance(&db, &state)?;
        assert_eq!(stats.calibrated_rows, 1);
        let counted: i64 = state.lock().unwrap().store.0.query_row(
            "SELECT storage_counted FROM chat_messages WHERE message_id='legacy'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(counted, 1);
        drop(state);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn a_second_chunk_for_the_same_file_is_refused_while_one_is_in_flight() -> Result<()> {
        let root = std::env::temp_dir().join(format!("lan-chat-chunk-race-{}", Uuid::new_v4()));
        fs::create_dir_all(&root)?;
        let mut online = setup_accounts(&root.join("chat.db"), OnlineLimits::default())?;
        let (alice, _rx) = connect_peer(&mut online, "alice")?;
        let identity = test_identity("alice");
        let file_id = begin_upload(&mut online, alice, 8)?;
        let first = online.prepare_file_write(
            alice,
            &identity,
            &chunk_request(&file_id, 0, b"12345678"),
        )?;
        let error = online
            .prepare_file_write(alice, &identity, &chunk_request(&file_id, 0, b"12345678"))
            .err()
            .expect("the file is reserved");
        assert!(format!("{error:#}").contains("正在处理"));
        let outcome = online.io.write_blocking(first)?;
        online.finish_file_write(
            alice,
            &identity,
            &chunk_request(&file_id, 0, b"12345678"),
            outcome,
        )?;
        let received: i64 = online.store.0.query_row(
            "SELECT received FROM online_files WHERE id=?",
            [&file_id],
            |row| row.get(0),
        )?;
        assert_eq!(received, 8);
        drop(online);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn a_file_changed_after_sealing_is_not_published() -> Result<()> {
        let root = std::env::temp_dir().join(format!("lan-chat-seal-{}", Uuid::new_v4()));
        fs::create_dir_all(&root)?;
        let mut online = setup_accounts(&root.join("chat.db"), OnlineLimits::default())?;
        let (alice, _rx) = connect_peer(&mut online, "alice")?;
        let identity = test_identity("alice");
        let file_id = begin_upload(&mut online, alice, 4)?;
        let chunk = chunk_request(&file_id, 0, b"abcd");
        let prepared = online.prepare_file_write(alice, &identity, &chunk)?;
        let outcome = online.io.write_blocking(prepared)?;
        online.finish_file_write(alice, &identity, &chunk, outcome)?;

        let commit = Message {
            kind: "dm_file_commit".into(),
            attachment_id: file_id.clone(),
            ..Message::default()
        };
        let prepared = online.prepare_file_write(alice, &identity, &commit)?;
        let outcome = online.io.write_blocking(prepared)?;
        let path = files::file_path(&files::root(&online.store.0)?, &file_id)?;
        fs::write(&path, b"evil")?;
        let error = online
            .finish_file_write(alice, &identity, &commit, outcome)
            .unwrap_err();
        assert!(format!("{error:#}").contains("发生变化"));
        let published: i64 = online.store.0.query_row(
            "SELECT COUNT(*) FROM chat_messages WHERE message_id=?",
            [&file_id],
            |row| row.get(0),
        )?;
        assert_eq!(published, 0);
        drop(online);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn migration_5_to_6_creates_partial_indexes_hits_plans_and_skips_lan() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lan-chat-mig6-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        let online_db = dir.join("online.db");
        let store = Store::open(&online_db)?;
        store.0.execute_batch(
            "DROP INDEX IF EXISTS idx_chat_messages_pending_target;
             DROP INDEX IF EXISTS idx_chat_messages_pending_created;
             DROP TABLE online_bot_personas;
             PRAGMA user_version=5;",
        )?;
        drop(store);

        let mut reopened = Store::open(&online_db)?;
        let version: i64 = reopened
            .0
            .pragma_query_value(None, "user_version", |row| row.get(0))?;
        assert_eq!(version, 7);

        // Seed realistic delivered + pending rows and run EXPLAIN QUERY PLAN on exact production queries.
        {
            let tx = reopened.0.transaction()?;
            for i in 0..200 {
                tx.execute(
                    "INSERT INTO chat_messages(message_id,kind,conversation_key,sender_username,sender_code,target_code,content,delivery_state,created_at,recalled)
                     VALUES (?1,'private','alice:bobby','alice','alice','bobby','hist','delivered','2026-10-01T00:00:00Z',0)",
                    [format!("hist-{i}")],
                )?;
            }
            for i in 0..10 {
                tx.execute(
                    "INSERT INTO chat_messages(message_id,kind,conversation_key,sender_username,sender_code,target_code,content,delivery_state,created_at,recalled)
                     VALUES (?1,'private','alice:bobby','alice','alice','bobby','pend','sent','2026-10-01T00:00:00Z',0)",
                    [format!("pend-{i}")],
                )?;
            }
            tx.commit()?;
        }
        let explain = |sql: &str| -> Result<Vec<String>> {
            let mut stmt = reopened.0.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
            let plans = stmt
                .query_map([], |row| row.get::<_, String>(3))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(plans)
        };
        let quota_plan = explain(
            "SELECT 1 FROM chat_messages WHERE kind='private' AND target_code='bobby' AND delivery_state='sent' AND recalled=0 LIMIT 1 OFFSET 199",
        )?;
        assert!(
            quota_plan
                .iter()
                .any(|line| line.contains("idx_chat_messages_pending_target")),
            "unexpected quota plan: {quota_plan:?}"
        );
        let ttl_plan = explain(
            "SELECT id, created_at FROM chat_messages INDEXED BY idx_chat_messages_pending_created WHERE kind='private' AND delivery_state='sent' AND created_at < '2026-11-01T00:00:00Z' ORDER BY created_at ASC, id ASC LIMIT 100",
        )?;
        assert!(
            ttl_plan
                .iter()
                .any(|line| line.contains("idx_chat_messages_pending_created"))
                && !ttl_plan.iter().any(|line| line.contains("TEMP B-TREE")),
            "unexpected ttl plan: {ttl_plan:?}"
        );
        let ttl_cursor_plan = explain(
            "SELECT id, created_at FROM chat_messages INDEXED BY idx_chat_messages_pending_created WHERE kind='private' AND delivery_state='sent' AND created_at < '2026-11-01T00:00:00Z' AND (created_at, id) > ('2026-10-01T00:00:00Z', 10) ORDER BY created_at ASC, id ASC LIMIT 100",
        )?;
        assert!(
            ttl_cursor_plan
                .iter()
                .any(|line| line.contains("idx_chat_messages_pending_created"))
                && !ttl_cursor_plan
                    .iter()
                    .any(|line| line.contains("TEMP B-TREE")),
            "unexpected ttl cursor plan: {ttl_cursor_plan:?}"
        );
        drop(reopened);

        // Verify read-only compatibility & that LAN mode DB does not receive online partial indexes.
        let ro = Connection::open_with_flags(&online_db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let count: i64 =
            ro.query_row("SELECT COUNT(*) FROM chat_messages", [], |row| row.get(0))?;
        assert_eq!(count, 210);
        drop(ro);

        let lan_db = dir.join("lan.db");
        let lan = Store::open_mode(&lan_db, "lan")?;
        let lan_idx_count: i64 = lan.0.query_row(
            "SELECT COUNT(*) FROM sqlite_schema WHERE type='index' AND name LIKE 'idx_chat_messages_pending_%'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(lan_idx_count, 0);
        drop(lan);

        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn undelivered_quota_counts_utf8_and_legacy_inline_image_bytes() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lan-chat-quota-bytes-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        let online = setup_accounts(&dir.join("chat.db"), OnlineLimits::default())?;
        online.store.0.execute(
            "INSERT INTO chat_messages
                (message_id,kind,conversation_key,sender_username,sender_code,target_code,
                 content,online_image,online_image_size,delivery_state,created_at,recalled)
             VALUES (?1,'private','alice:bobby','Fixture','alice','bobby',
                     'é🙂',?2,NULL,'sent','2026-11-28T00:00:00Z',0)",
            params![Uuid::new_v4().to_string(), &b"12345"[..]],
        )?;
        assert!(
            Store::check_undelivered_quota(
                &online.store.0,
                "bobby",
                Quota {
                    limit: 0,
                    bytes: 11,
                },
                1,
            )
            .is_err()
        );
        Store::check_undelivered_quota(
            &online.store.0,
            "bobby",
            Quota {
                limit: 0,
                bytes: 12,
            },
            1,
        )?;
        drop(online);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn image_budget_counts_legacy_inline_image_bytes() -> Result<()> {
        let dir =
            std::env::temp_dir().join(format!("lan-chat-image-budget-bytes-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        let png = BASE64.decode(PNG_1X1_BASE64)?;
        let mut online = setup_accounts(
            &dir.join("chat.db"),
            OnlineLimits {
                image_budget_bytes: png.len() + 4,
                ..OnlineLimits::default()
            },
        )?;
        online.store.0.execute(
            "INSERT INTO chat_messages
                (message_id,kind,conversation_key,sender_username,sender_code,content,
                 online_image,online_image_size,created_at)
             VALUES (?1,'private','alice:bobby','Fixture','alice','',?2,NULL,'2026-11-28T00:00:00Z')",
            params![Uuid::new_v4().to_string(), &b"12345"[..]],
        )?;
        let (alice_id, _receiver) = connect_peer(&mut online, "alice")?;
        let alice = Identity {
            code: "alice".into(),
            username: "alice".into(),
            display_code: "alice".into(),
        };
        let error = online
            .handle_command(
                alice_id,
                &alice,
                &Message {
                    kind: "dm_image_chunk".into(),
                    target_user_code: "bobby".into(),
                    message_id: Uuid::new_v4().to_string(),
                    image_size: png.len() as i64,
                    chunk_index: Some(0),
                    image_data: PNG_1X1_BASE64.into(),
                    ..Message::default()
                },
            )
            .expect_err("legacy inline bytes must consume the image budget");
        assert!(error.to_string().contains("服务器图片存储空间已满"));
        let count: i64 =
            online
                .store
                .0
                .query_row("SELECT COUNT(*) FROM chat_messages", [], |row| row.get(0))?;
        assert_eq!(count, 1);
        drop(online);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn undelivered_quota_enforces_text_image_file_idempotency_and_commit_cleanup() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lan-chat-p01-quota-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        let db = dir.join("chat.db");
        let mut online = setup_accounts(
            &db,
            OnlineLimits {
                undelivered_per_target: 2,
                undelivered_bytes_per_target: 0,
                undelivered_ttl_days: 14,
                delivered_ttl_days: 0,
                image_budget_bytes: 0,
                file_budget_bytes: 0,
                file_max_count: 20000,
                file_max_pending_per_owner: 4,
                storage_budget_bytes: i64::MAX as u64,
                group_sender_budget_bytes: i64::MAX as u64,
                min_disk_free_bytes: 0,
                max_sessions_per_account: 8,
            },
        )?;
        let (alice_id, mut alice_rx) = connect_peer(&mut online, "alice")?;
        let alice = Identity {
            code: "alice".into(),
            username: "alice".into(),
            display_code: "alice".into(),
        };
        let png = BASE64.decode(PNG_1X1_BASE64)?;

        let text_id = Uuid::new_v4().to_string();
        online.handle_command(
            alice_id,
            &alice,
            &Message {
                kind: "private_chat".into(),
                target_user_code: "bobby".into(),
                message_id: text_id.clone(),
                content: "dm-1".into(),
                ..Message::default()
            },
        )?;
        let img_id = Uuid::new_v4().to_string();
        online.handle_command(
            alice_id,
            &alice,
            &Message {
                kind: "dm_image_chunk".into(),
                target_user_code: "bobby".into(),
                message_id: img_id.clone(),
                image_size: png.len() as i64,
                chunk_index: Some(0),
                image_data: PNG_1X1_BASE64.into(),
                ..Message::default()
            },
        )?;

        // Target quota (2) reached: new text, image index==0, and file init must fail cleanly.
        assert!(
            online
                .handle_command(
                    alice_id,
                    &alice,
                    &Message {
                        kind: "private_chat".into(),
                        target_user_code: "bobby".into(),
                        message_id: Uuid::new_v4().to_string(),
                        content: "dm-overflow".into(),
                        ..Message::default()
                    },
                )
                .is_err()
        );
        assert!(
            online
                .handle_command(
                    alice_id,
                    &alice,
                    &Message {
                        kind: "dm_image_chunk".into(),
                        target_user_code: "bobby".into(),
                        message_id: Uuid::new_v4().to_string(),
                        image_size: png.len() as i64,
                        chunk_index: Some(0),
                        image_data: PNG_1X1_BASE64.into(),
                        ..Message::default()
                    },
                )
                .is_err()
        );
        assert!(
            online
                .handle_command(
                    alice_id,
                    &alice,
                    &Message {
                        kind: "dm_file_init".into(),
                        target_user_code: "bobby".into(),
                        file_name: "blocked.txt".into(),
                        logical_size: 4,
                        ..Message::default()
                    },
                )
                .is_err()
        );

        // Idempotent resend of existing text and image succeeds even while quota is full,
        // and duplicate image upload leaves only the original image file on disk.
        online.handle_command(
            alice_id,
            &alice,
            &Message {
                kind: "private_chat".into(),
                target_user_code: "bobby".into(),
                message_id: text_id.clone(),
                content: "dm-1".into(),
                ..Message::default()
            },
        )?;
        online.handle_command(
            alice_id,
            &alice,
            &Message {
                kind: "dm_image_chunk".into(),
                target_user_code: "bobby".into(),
                message_id: img_id.clone(),
                image_size: png.len() as i64,
                chunk_index: Some(0),
                image_data: PNG_1X1_BASE64.into(),
                ..Message::default()
            },
        )?;
        let files_root = files::root(&online.store.0)?;
        let disk_count = fs::read_dir(&files_root)?.count();
        assert_eq!(disk_count, 1, "duplicate image upload left extra disk file");

        // Race between dm_file_init and dm_file_commit fills carol's quota; commit rejection must
        // clean both DB staging row and .partial file immediately (no upload slot lockup).
        while alice_rx.try_recv().is_ok() {}
        online.handle_command(
            alice_id,
            &alice,
            &Message {
                kind: "dm_file_init".into(),
                target_user_code: "carol".into(),
                file_name: "race.txt".into(),
                logical_size: 5,
                ..Message::default()
            },
        )?;
        let file_id = alice_rx.try_recv()?.attachment_id;
        online.handle_command(
            alice_id,
            &alice,
            &Message {
                kind: "dm_file_chunk".into(),
                attachment_id: file_id.clone(),
                chunk_index: Some(0),
                file_data: BASE64.encode(b"hello"),
                ..Message::default()
            },
        )?;
        for content in ["c1", "c2"] {
            online.handle_command(
                alice_id,
                &alice,
                &Message {
                    kind: "private_chat".into(),
                    target_user_code: "carol".into(),
                    message_id: Uuid::new_v4().to_string(),
                    content: content.into(),
                    ..Message::default()
                },
            )?;
        }
        assert!(
            online
                .handle_command(
                    alice_id,
                    &alice,
                    &Message {
                        kind: "dm_file_commit".into(),
                        attachment_id: file_id.clone(),
                        ..Message::default()
                    },
                )
                .is_err()
        );
        let pending_uploads: i64 = online.store.0.query_row(
            "SELECT COUNT(*) FROM online_files WHERE owner='alice' AND chat_id IS NULL",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(pending_uploads, 0);
        assert!(
            !files::file_path(&files_root, &file_id)?
                .with_extension("partial")
                .exists()
        );

        // Recalling one pending DM for bobby frees slot for a new message (no reverse inbox DoS).
        online.handle_command(
            alice_id,
            &alice,
            &Message {
                kind: "message_recall".into(),
                message_id: text_id,
                ..Message::default()
            },
        )?;
        online.handle_command(
            alice_id,
            &alice,
            &Message {
                kind: "private_chat".into(),
                target_user_code: "bobby".into(),
                message_id: Uuid::new_v4().to_string(),
                content: "after-recall".into(),
                ..Message::default()
            },
        )?;

        drop(online);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn failed_final_image_chunk_releases_the_connection_reservation() -> Result<()> {
        // `peer.image` is per-connection state: a failure on the final chunk used to leave it
        // set, so index zero was refused ("已有进行中的图片上传") and every later index failed the
        // offset check — the client could never resend, only reconnect.
        let dir = std::env::temp_dir().join(format!("lan-chat-p01-image-reset-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        let mut online = setup_accounts(&dir.join("chat.db"), OnlineLimits::default())?;
        let (alice_id, _receiver) = connect_peer(&mut online, "alice")?;
        let alice = test_identity("alice");
        let chunk = |message_id: &str, index: i64, data: &str, size: i64| Message {
            kind: "dm_image_chunk".into(),
            target_user_code: "bobby".into(),
            message_id: message_id.into(),
            image_size: size,
            chunk_index: Some(index),
            image_data: data.into(),
            ..Message::default()
        };

        let two_chunks = ONLINE_CHUNK_BYTES * 2;
        let garbage = BASE64.encode(vec![0u8; ONLINE_CHUNK_BYTES as usize]);
        let broken_id = Uuid::new_v4().to_string();
        online.handle_command(
            alice_id,
            &alice,
            &chunk(&broken_id, 0, &garbage, two_chunks),
        )?;
        // The final chunk seals a non-image payload, so `inspect_image` rejects it.
        assert!(
            online
                .handle_command(
                    alice_id,
                    &alice,
                    &chunk(&broken_id, 1, &garbage, two_chunks)
                )
                .is_err()
        );
        online.fail_file_put(alice_id, &chunk(&broken_id, 1, &garbage, two_chunks));
        assert!(
            online.peers[&alice_id].image.is_none(),
            "failed final chunk must release the connection reservation"
        );

        // The same connection can start over from index zero with a real image.
        let ok_id = Uuid::new_v4().to_string();
        let png = BASE64.decode(PNG_1X1_BASE64)?;
        online.handle_command(
            alice_id,
            &alice,
            &chunk(&ok_id, 0, PNG_1X1_BASE64, png.len() as i64),
        )?;
        assert!(online.peers[&alice_id].image.is_none());

        drop(online);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn ttl_cleanup_handles_mixed_precision_recalled_attachments_invalid_ts_and_freelist()
    -> Result<()> {
        let dir = std::env::temp_dir().join(format!("lan-chat-p01-ttl-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir)?;
        let db = dir.join("chat.db");
        let mut online = setup_accounts(
            &db,
            OnlineLimits {
                undelivered_per_target: 200,
                undelivered_bytes_per_target: 0,
                undelivered_ttl_days: 14,
                delivered_ttl_days: 30,
                image_budget_bytes: 0,
                file_budget_bytes: 0,
                file_max_count: 20000,
                file_max_pending_per_owner: 4,
                storage_budget_bytes: i64::MAX as u64,
                group_sender_budget_bytes: i64::MAX as u64,
                min_disk_free_bytes: 0,
                max_sessions_per_account: 8,
            },
        )?;
        let root = files::root(&online.store.0)?;
        fs::create_dir_all(&root)?;

        // Boundary reference: 2026-11-27T12:00:00.500Z => cutoff = 2026-11-13T12:00:00.500Z
        let now_utc = DateTime::parse_from_rfc3339("2026-11-27T12:00:00.500Z")?.with_timezone(&Utc);
        let insert = |kind: &str, state: &str, recalled: i64, ts: &str, pad: &str| -> Result<i64> {
            let msg_id = Uuid::new_v4().to_string();
            let content = if pad.is_empty() {
                msg_id.clone()
            } else {
                pad.to_owned()
            };
            Ok(online.store.0.query_row(
                "INSERT INTO chat_messages
                 (message_id,kind,conversation_key,sender_username,sender_code,target_code,content,delivery_state,created_at,recalled)
                 VALUES (?1,?2,'alice:bobby','alice','alice','bobby',?3,?4,?5,?6) RETURNING id",
                params![msg_id, kind, content, state, ts, recalled],
                |row| row.get(0),
            )?)
        };

        let expired_whole = insert(
            "private",
            "sent",
            0,
            "2026-11-13T12:00:00Z",
            &"x".repeat(4000),
        )?;
        let unexpired_frac = insert("private", "sent", 0, "2026-11-13T12:00:00.900Z", "")?;
        let recalled_expired = insert(
            "private",
            "sent",
            1,
            "2026-11-10T00:00:00Z",
            &"r".repeat(2000),
        )?;
        let delivered_old = insert("private", "delivered", 0, "2026-11-01T00:00:00Z", "")?;
        let group_old = insert("online_group", "sent", 0, "2026-11-01T00:00:00Z", "")?;

        // Attach a disk file + disk image to the recalled expired row.
        let file_id = Uuid::new_v4().to_string();
        let file_disk = files::file_path(&root, &file_id)?;
        fs::write(&file_disk, b"recalled-file")?;
        online.store.0.execute(
            "INSERT INTO online_files(id,owner,recipient,name,size,received,expires,disk_backed,disk_sha256,chat_id)
             VALUES (?1,'alice','bobby','a.bin',13,13,9999999999,1,'deadbeef',?2)",
            params![file_id, recalled_expired],
        )?;
        let image_ref = format!("image-{}", Uuid::new_v4());
        let image_disk = files::image_path(&root, &image_ref)?;
        fs::write(&image_disk, b"recalled-image")?;
        online.store.0.execute(
            "UPDATE chat_messages SET online_image_ref=?1, online_image_size=14 WHERE id=?2",
            params![image_ref, recalled_expired],
        )?;

        // More than TTL_CLEANUP_BATCH invalid timestamps at the start of the index must be skipped
        // without halting cursor progress or deleting invalid rows.
        for index in 0..105 {
            let ts = if index % 2 == 0 {
                ""
            } else {
                "0000-bad-timestamp"
            };
            insert("private", "sent", 0, ts, "")?;
        }

        // With ttl_days = 0, nothing is removed.
        online.limits.undelivered_ttl_days = 0;
        let disabled_stats = online.cleanup_files_at(now_utc, Duration::ZERO)?;
        assert_eq!(disabled_stats.deleted_messages, 0);

        online.limits.undelivered_ttl_days = 14;
        let stats = online.cleanup_files_at(now_utc, Duration::ZERO)?;
        assert_eq!(stats.deleted_messages, 2);
        assert_eq!(stats.skipped_invalid_timestamps, 105);
        assert_eq!(stats.deleted_file_rows, 1);
        assert_eq!(stats.deleted_orphan_files, 2);

        let exists = |id: i64| -> Result<bool> {
            Ok(online
                .store
                .0
                .query_row("SELECT 1 FROM chat_messages WHERE id=?", [id], |_| Ok(()))
                .optional()?
                .is_some())
        };
        assert!(!exists(expired_whole)?);
        assert!(!exists(recalled_expired)?);
        assert!(exists(unexpired_frac)?);
        assert!(exists(delivered_old)?);
        assert!(exists(group_old)?);
        assert!(!file_disk.exists());
        assert!(!image_disk.exists());

        let freelist: i64 = online
            .store
            .0
            .pragma_query_value(None, "freelist_count", |row| row.get(0))?;
        assert!(freelist > 0, "expected SQLite freelist pages after deletes");

        // Verify background cleanup_maintenance helper works out-of-lock while preserving active grace.
        let orphan_old = files::image_path(&root, &format!("image-{}", Uuid::new_v4()))?;
        fs::write(&orphan_old, b"recent")?;
        drop(online);
        let online_arc = Mutex::new(Online::new(Store::open(&db)?, None, None));
        let bg_stats = cleanup_maintenance(&db, &online_arc)?;
        assert_eq!(
            bg_stats.deleted_orphan_files, 0,
            "recent orphan should wait grace window"
        );
        assert!(orphan_old.exists());

        drop(online_arc);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
