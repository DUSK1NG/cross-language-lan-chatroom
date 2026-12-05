use std::collections::HashMap;
use std::ptr;
use std::sync::{Mutex, OnceLock};

use jni::JNIEnv;
use jni::errors::Error as JniError;
use jni::objects::{JByteArray, JClass, JString};
use jni::sys::{jbyteArray, jint, jlong, jlongArray, jstring};
use lan_chat_client_core::lan_uri::{certificate_code, certificate_sha256_hex, parse_join_uri};
use lan_chat_client_core::mls::Mls;
use lan_chat_client_core::recovery::{
    RecoveryBackupBlob, generate_recovery_code, open_backup, seal_backup,
};

const MAX_FRAME_BYTES: u32 = 64 * 1024;
const CHUNK_BYTES: i64 = 40 * 1024;
const MAX_FILE_BYTES: i64 = 32 * 1024 * 1024;

struct HandleStore {
    next_id: i64,
    instances: HashMap<i64, Mls>,
}

fn handles() -> &'static Mutex<HandleStore> {
    static STORE: OnceLock<Mutex<HandleStore>> = OnceLock::new();
    STORE.get_or_init(|| {
        Mutex::new(HandleStore {
            next_id: 1,
            instances: HashMap::new(),
        })
    })
}

fn insert_handle(mls: Mls) -> i64 {
    let mut store = handles()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let id = store.next_id;
    store.next_id = store.next_id.saturating_add(1).max(1);
    store.instances.insert(id, mls);
    id
}

fn with_handle<T>(handle: i64, f: impl FnOnce(&mut Mls) -> Result<T, String>) -> Result<T, String> {
    let mut store = handles()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mls = store
        .instances
        .get_mut(&handle)
        .ok_or_else(|| "MLS 句柄无效或已释放".to_owned())?;
    f(mls)
}

fn free_handle(handle: i64) {
    let mut store = handles()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    store.instances.remove(&handle);
}

fn parse_wrap_key(bytes: &[u8]) -> Result<[u8; 32], String> {
    bytes
        .try_into()
        .map_err(|_| format!("MLS 包装密钥须为 32 字节，实际为 {}", bytes.len()))
}

fn mls_init_inner(identity: &str) -> Result<i64, String> {
    let mls = Mls::new(identity).map_err(|e| format!("{e:#}"))?;
    Ok(insert_handle(mls))
}

fn mls_recover_or_reset_inner(
    identity: &str,
    snapshot: Option<&[u8]>,
    wrap_key: &[u8],
) -> Result<(i64, bool), String> {
    let key = parse_wrap_key(wrap_key)?;
    let (mls, reset) =
        Mls::recover_or_reset(identity, snapshot, &key).map_err(|e| format!("{e:#}"))?;
    Ok((insert_handle(mls), reset))
}

fn recovery_seal_inner(
    user_code: &str,
    recovery_code: &str,
    plaintext: &[u8],
) -> Result<String, String> {
    let blob = seal_backup(user_code, recovery_code, plaintext).map_err(|e| format!("{e:#}"))?;
    serde_json::to_string(&blob).map_err(|e| e.to_string())
}

fn recovery_open_inner(
    user_code: &str,
    recovery_code: &str,
    blob_json: &str,
) -> Result<Vec<u8>, String> {
    let blob: RecoveryBackupBlob =
        serde_json::from_str(blob_json).map_err(|e| format!("聊天记录备份格式损坏: {e}"))?;
    open_backup(user_code, recovery_code, &blob).map_err(|e| format!("{e:#}"))
}

fn encode_base64_std(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn mls_add_staged_inner(
    handle: i64,
    group_id: &str,
    key_package: &[u8],
    expected_member: &str,
) -> Result<String, String> {
    let bundle = with_handle(handle, |mls| {
        mls.add_staged(group_id, key_package, expected_member)
            .map_err(|e| format!("{e:#}"))
    })?;
    serde_json::to_string(&serde_json::json!({
        "epoch": bundle.epoch,
        "proposal": encode_base64_std(&bundle.proposal),
        "commit": encode_base64_std(&bundle.commit),
        "welcome": encode_base64_std(&bundle.welcome),
    }))
    .map_err(|e| e.to_string())
}

fn mls_remove_staged_inner(handle: i64, group_id: &str, member: &str) -> Result<String, String> {
    let bundle = with_handle(handle, |mls| {
        mls.remove_staged(group_id, member)
            .map_err(|e| format!("{e:#}"))
    })?;
    serde_json::to_string(&serde_json::json!({
        "epoch": bundle.epoch,
        "proposal": encode_base64_std(&bundle.proposal),
        "commit": encode_base64_std(&bundle.commit),
    }))
    .map_err(|e| e.to_string())
}

fn parse_join_uri_inner(uri: &str) -> Result<String, String> {
    let parsed = parse_join_uri(uri).map_err(|e| format!("{e:#}"))?;
    serde_json::to_string(&parsed).map_err(|e| e.to_string())
}

fn cert_info_inner(der: &[u8]) -> Result<String, String> {
    let sha256 = certificate_sha256_hex(der).map_err(|e| format!("{e:#}"))?;
    let code = certificate_code(der).map_err(|e| format!("{e:#}"))?;
    serde_json::to_string(&serde_json::json!({
        "sha256": sha256,
        "code": code,
    }))
    .map_err(|e| e.to_string())
}

fn frame_length(value: u32) -> Result<u32, String> {
    if (1..=MAX_FRAME_BYTES).contains(&value) {
        Ok(value)
    } else {
        Err(format!("消息帧长度须在 1–65536 字节，实际为 {value}"))
    }
}

fn decode_payload(payload: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(payload)
        .map_err(|error| format!("服务器消息 UTF-8 无效，字节位置 {}", error.valid_up_to()))
}

fn chunk_length(size: i64, index: i32) -> Result<i32, String> {
    if size == 0 && index == 0 {
        return Ok(0);
    }

    let offset = i64::from(index) * CHUNK_BYTES;
    if !(1..=MAX_FILE_BYTES).contains(&size) || offset < 0 || offset >= size {
        return Err(format!("附件分块超出范围：{index}，文件大小 {size}"));
    }

    Ok((size - offset).min(CHUNK_BYTES) as i32)
}

fn java_result<T>(env: &mut JNIEnv, result: Result<T, String>, exception_value: T) -> T {
    match result {
        Ok(value) => value,
        Err(detail) => {
            if !matches!(env.exception_check(), Ok(true)) {
                match env.throw_new("java/io/IOException", detail) {
                    Ok(()) | Err(JniError::JavaException) => {}
                    Err(error) => env.fatal_error(error.to_string()),
                }
            }
            exception_value
        }
    }
}

fn get_string(env: &mut JNIEnv, value: &JString) -> Result<String, String> {
    env.get_string(value)
        .map(Into::into)
        .map_err(|error| error.to_string())
}

fn to_byte_array(env: &mut JNIEnv, data: &[u8]) -> Result<jbyteArray, String> {
    env.byte_array_from_slice(data)
        .map(|arr| arr.into_raw())
        .map_err(|error| error.to_string())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_TransportCodec_readFrameLength(
    mut env: JNIEnv,
    _class: JClass,
    header: JByteArray,
) -> jint {
    let mut bytes = [0; 4];
    let result = env
        .get_byte_array_region(&header, 0, &mut bytes)
        .map_err(|error| error.to_string())
        .and_then(|()| frame_length(u32::from_be_bytes(bytes.map(|byte| byte as u8))))
        .map(|length| length as jint);
    java_result(&mut env, result, 0)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_TransportCodec_writeFrameLength(
    mut env: JNIEnv,
    _class: JClass,
    length: jint,
    header: JByteArray,
) {
    let result = frame_length(length as u32).and_then(|length| {
        let bytes = length.to_be_bytes().map(|byte| byte as i8);
        env.set_byte_array_region(&header, 0, &bytes)
            .map_err(|error| error.to_string())
    });
    java_result(&mut env, result, ());
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_TransportCodec_decodePayload(
    mut env: JNIEnv,
    _class: JClass,
    payload: JByteArray,
) -> jstring {
    let result = env
        .convert_byte_array(&payload)
        .map_err(|error| error.to_string())
        .and_then(|bytes| {
            let text = decode_payload(&bytes)?;
            env.new_string(text)
                .map(|value| value.into_raw())
                .map_err(|error| error.to_string())
        });
    java_result(&mut env, result, ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_TransportCodec_chunkLength(
    mut env: JNIEnv,
    _class: JClass,
    size: jlong,
    index: jint,
) -> jint {
    java_result(&mut env, chunk_length(size, index), 0)
}

// --- MLS & Recovery Backup JNI Bridge (dev.dusk1ng.lanchat.MlsCryptoBridge) ---

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeInit(
    mut env: JNIEnv,
    _class: JClass,
    identity: JString,
) -> jlong {
    let result = get_string(&mut env, &identity).and_then(|id| mls_init_inner(&id));
    java_result(&mut env, result, 0)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeRecoverOrReset(
    mut env: JNIEnv,
    _class: JClass,
    identity: JString,
    snapshot: JByteArray,
    wrap_key: JByteArray,
) -> jlongArray {
    let result = (|| -> Result<jlongArray, String> {
        let id = get_string(&mut env, &identity)?;
        let key_bytes = env
            .convert_byte_array(&wrap_key)
            .map_err(|e| e.to_string())?;
        let snap_bytes = if snapshot.is_null() {
            None
        } else {
            Some(
                env.convert_byte_array(&snapshot)
                    .map_err(|e| e.to_string())?,
            )
        };
        let (handle, reset) = mls_recover_or_reset_inner(&id, snap_bytes.as_deref(), &key_bytes)?;
        let out = env.new_long_array(2).map_err(|e| e.to_string())?;
        env.set_long_array_region(&out, 0, &[handle, i64::from(reset)])
            .map_err(|e| e.to_string())?;
        Ok(out.into_raw())
    })();
    java_result(&mut env, result, ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeExportSnapshot(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    wrap_key: JByteArray,
) -> jbyteArray {
    let result = (|| -> Result<jbyteArray, String> {
        let key_bytes = env
            .convert_byte_array(&wrap_key)
            .map_err(|e| e.to_string())?;
        let key = parse_wrap_key(&key_bytes)?;
        let data = with_handle(handle, |mls| {
            mls.export_snapshot(&key).map_err(|e| format!("{e:#}"))
        })?;
        to_byte_array(&mut env, &data)
    })();
    java_result(&mut env, result, ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeKeyPackage(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jbyteArray {
    let result = with_handle(handle, |mls| {
        mls.key_package().map_err(|e| format!("{e:#}"))
    })
    .and_then(|bytes| to_byte_array(&mut env, &bytes));
    java_result(&mut env, result, ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeCreate(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    group_id: JString,
) {
    let result = get_string(&mut env, &group_id).and_then(|gid| {
        with_handle(handle, |mls| mls.create(&gid).map_err(|e| format!("{e:#}")))
    });
    java_result(&mut env, result, ());
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeJoin(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    group_id: JString,
    welcome: JByteArray,
) {
    let result = (|| -> Result<(), String> {
        let gid = get_string(&mut env, &group_id)?;
        let bytes = env.convert_byte_array(&welcome).map_err(|e| e.to_string())?;
        with_handle(handle, |mls| {
            mls.join(&gid, &bytes).map_err(|e| format!("{e:#}"))
        })
    })();
    java_result(&mut env, result, ());
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeHandleProposal(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    group_id: JString,
    proposal: JByteArray,
) {
    let result = (|| -> Result<(), String> {
        let gid = get_string(&mut env, &group_id)?;
        let bytes = env
            .convert_byte_array(&proposal)
            .map_err(|e| e.to_string())?;
        with_handle(handle, |mls| {
            mls.handle_proposal(&gid, &bytes)
                .map_err(|e| format!("{e:#}"))
        })
    })();
    java_result(&mut env, result, ());
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeHandleCommit(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    group_id: JString,
    commit: JByteArray,
) {
    let result = (|| -> Result<(), String> {
        let gid = get_string(&mut env, &group_id)?;
        let bytes = env.convert_byte_array(&commit).map_err(|e| e.to_string())?;
        with_handle(handle, |mls| {
            mls.handle_commit(&gid, &bytes).map_err(|e| format!("{e:#}"))
        })
    })();
    java_result(&mut env, result, ());
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeProtectText(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    group_id: JString,
    plaintext: JByteArray,
) -> jbyteArray {
    let result = (|| -> Result<jbyteArray, String> {
        let gid = get_string(&mut env, &group_id)?;
        let bytes = env
            .convert_byte_array(&plaintext)
            .map_err(|e| e.to_string())?;
        let cipher = with_handle(handle, |mls| {
            mls.protect(&gid, &bytes).map_err(|e| format!("{e:#}"))
        })?;
        to_byte_array(&mut env, &cipher)
    })();
    java_result(&mut env, result, ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeUnprotectText(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    group_id: JString,
    ciphertext: JByteArray,
    expected_sender: JString,
) -> jbyteArray {
    let result = (|| -> Result<jbyteArray, String> {
        let gid = get_string(&mut env, &group_id)?;
        let sender = get_string(&mut env, &expected_sender)?;
        let bytes = env
            .convert_byte_array(&ciphertext)
            .map_err(|e| e.to_string())?;
        let plain = with_handle(handle, |mls| {
            mls.unprotect(&gid, &bytes, &sender)
                .map_err(|e| format!("{e:#}"))
        })?;
        to_byte_array(&mut env, &plain)
    })();
    java_result(&mut env, result, ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeExportFileKey(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    group_id: JString,
    attachment_id: JString,
) -> jbyteArray {
    let result = (|| -> Result<jbyteArray, String> {
        let gid = get_string(&mut env, &group_id)?;
        let att_id = get_string(&mut env, &attachment_id)?;
        let key = with_handle(handle, |mls| {
            mls.export_file_key(&gid, &att_id)
                .map_err(|e| format!("{e:#}"))
        })?;
        to_byte_array(&mut env, &key)
    })();
    java_result(&mut env, result, ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeEpoch(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    group_id: JString,
) -> jlong {
    let result = get_string(&mut env, &group_id).and_then(|gid| {
        with_handle(handle, |mls| Ok(mls.epoch(&gid).map_or(-1, |e| e as i64)))
    });
    java_result(&mut env, result, -1)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeFree(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    free_handle(handle);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeGenerateRecoveryCode(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let result = generate_recovery_code()
        .map_err(|e| format!("{e:#}"))
        .and_then(|code| {
            env.new_string(code)
                .map(|s| s.into_raw())
                .map_err(|e| e.to_string())
        });
    java_result(&mut env, result, ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeSealBackup(
    mut env: JNIEnv,
    _class: JClass,
    user_code: JString,
    recovery_code: JString,
    plaintext: JByteArray,
) -> jstring {
    let result = (|| -> Result<jstring, String> {
        let user = get_string(&mut env, &user_code)?;
        let code = get_string(&mut env, &recovery_code)?;
        let bytes = env
            .convert_byte_array(&plaintext)
            .map_err(|e| e.to_string())?;
        let blob_json = recovery_seal_inner(&user, &code, &bytes)?;
        env.new_string(blob_json)
            .map(|s| s.into_raw())
            .map_err(|e| e.to_string())
    })();
    java_result(&mut env, result, ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeOpenBackup(
    mut env: JNIEnv,
    _class: JClass,
    user_code: JString,
    recovery_code: JString,
    blob_json: JString,
) -> jbyteArray {
    let result = (|| -> Result<jbyteArray, String> {
        let user = get_string(&mut env, &user_code)?;
        let code = get_string(&mut env, &recovery_code)?;
        let json = get_string(&mut env, &blob_json)?;
        let plain = recovery_open_inner(&user, &code, &json)?;
        to_byte_array(&mut env, &plain)
    })();
    java_result(&mut env, result, ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeAddStaged(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    group_id: JString,
    key_package: JByteArray,
    expected_member: JString,
) -> jstring {
    let result = (|| -> Result<jstring, String> {
        let gid = get_string(&mut env, &group_id)?;
        let expected = get_string(&mut env, &expected_member)?;
        let kp = env
            .convert_byte_array(&key_package)
            .map_err(|e| e.to_string())?;
        let json = mls_add_staged_inner(handle, &gid, &kp, &expected)?;
        env.new_string(json)
            .map(|s| s.into_raw())
            .map_err(|e| e.to_string())
    })();
    java_result(&mut env, result, ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeRemoveStaged(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    group_id: JString,
    member: JString,
) -> jstring {
    let result = (|| -> Result<jstring, String> {
        let gid = get_string(&mut env, &group_id)?;
        let target = get_string(&mut env, &member)?;
        let json = mls_remove_staged_inner(handle, &gid, &target)?;
        env.new_string(json)
            .map(|s| s.into_raw())
            .map_err(|e| e.to_string())
    })();
    java_result(&mut env, result, ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeApplyPendingCommit(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    group_id: JString,
) -> jlong {
    let result = get_string(&mut env, &group_id).and_then(|gid| {
        with_handle(handle, |mls| {
            mls.apply_pending_commit(&gid)
                .map(|ep| ep as i64)
                .map_err(|e| format!("{e:#}"))
        })
    });
    java_result(&mut env, result, -1)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeDiscardPending(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    group_id: JString,
) {
    let result = get_string(&mut env, &group_id).and_then(|gid| {
        with_handle(handle, |mls| {
            mls.discard_pending(&gid).map_err(|e| format!("{e:#}"))
        })
    });
    java_result(&mut env, result, ());
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeMembers(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    group_id: JString,
) -> jstring {
    let result = (|| -> Result<jstring, String> {
        let gid = get_string(&mut env, &group_id)?;
        let list = with_handle(handle, |mls| {
            mls.members(&gid).map_err(|e| format!("{e:#}"))
        })?;
        let json = serde_json::to_string(&list).map_err(|e| e.to_string())?;
        env.new_string(json)
            .map(|s| s.into_raw())
            .map_err(|e| e.to_string())
    })();
    java_result(&mut env, result, ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeDropGroup(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    group_id: JString,
) {
    let result = get_string(&mut env, &group_id).and_then(|gid| {
        with_handle(handle, |mls| {
            mls.drop_group(&gid);
            Ok(())
        })
    });
    java_result(&mut env, result, ());
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeParseJoinUri(
    mut env: JNIEnv,
    _class: JClass,
    uri: JString,
) -> jstring {
    let result = get_string(&mut env, &uri)
        .and_then(|raw| parse_join_uri_inner(&raw))
        .and_then(|json| {
            env.new_string(json)
                .map(|s| s.into_raw())
                .map_err(|e| e.to_string())
        });
    java_result(&mut env, result, ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_dusk1ng_lanchat_MlsCryptoBridge_nativeCertInfo(
    mut env: JNIEnv,
    _class: JClass,
    der: JByteArray,
) -> jstring {
    let result = env
        .convert_byte_array(&der)
        .map_err(|e| e.to_string())
        .and_then(|bytes| cert_info_inner(&bytes))
        .and_then(|json| {
            env.new_string(json)
                .map(|s| s.into_raw())
                .map_err(|e| e.to_string())
        });
    java_result(&mut env, result, ptr::null_mut())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_wire_frame_limits() {
        assert_eq!(frame_length(65536).unwrap().to_be_bytes(), [0, 1, 0, 0]);
        assert_eq!(frame_length(1).unwrap().to_be_bytes(), [0, 0, 0, 1]);
        assert!(frame_length(0).is_err());
        assert!(frame_length(65537).is_err());
    }

    #[test]
    fn preserves_valid_utf8_and_rejects_invalid_bytes() {
        assert_eq!(decode_payload("聊天 🐱".as_bytes()).unwrap(), "聊天 🐱");
        assert!(decode_payload(&[0xc0, 0xaf]).is_err());
    }

    #[test]
    fn checks_attachment_chunks() {
        assert_eq!(chunk_length(0, 0).unwrap(), 0);
        assert_eq!(chunk_length(40963, 0).unwrap(), 40960);
        assert_eq!(chunk_length(40963, 1).unwrap(), 3);
        assert!(chunk_length(40963, 2).is_err());
        assert!(chunk_length(40963, -1).is_err());
        assert!(chunk_length(33554433, 0).is_err());
    }

    #[test]
    fn mls_handle_lifecycle_round_trip_and_corrupt_reset() {
        let alice = mls_init_inner("a001").unwrap();
        let bob = mls_init_inner("b001").unwrap();
        let wrap_key = [42u8; 32];

        with_handle(alice, |m| m.create("lan-chat-group/g1").map_err(|e| e.to_string())).unwrap();
        let bob_kp = with_handle(bob, |m| m.key_package().map_err(|e| e.to_string())).unwrap();
        let add = with_handle(alice, |m| {
            m.add("lan-chat-group/g1", &bob_kp, "b001")
                .map_err(|e| e.to_string())
        })
        .unwrap();
        with_handle(bob, |m| {
            m.join("lan-chat-group/g1", &add.welcome)
                .map_err(|e| e.to_string())
        })
        .unwrap();

        let snap = with_handle(bob, |m| {
            m.export_snapshot(&wrap_key).map_err(|e| e.to_string())
        })
        .unwrap();
        let (bob_reloaded, reset) =
            mls_recover_or_reset_inner("b001", Some(&snap), &wrap_key).unwrap();
        assert!(!reset);

        let ct = with_handle(alice, |m| {
            m.protect("lan-chat-group/g1", "跨端加密消息".as_bytes())
                .map_err(|e| e.to_string())
        })
        .unwrap();
        let pt = with_handle(bob_reloaded, |m| {
            m.unprotect("lan-chat-group/g1", &ct, "a001")
                .map_err(|e| e.to_string())
        })
        .unwrap();
        assert_eq!(pt, "跨端加密消息".as_bytes());

        // Corrupted snapshot triggers safe reset escape hatch.
        let (bob_fresh, was_reset) =
            mls_recover_or_reset_inner("b001", Some(b"corrupt"), &wrap_key).unwrap();
        assert!(was_reset);
        assert_eq!(
            with_handle(bob_fresh, |m| Ok(m.epoch("lan-chat-group/g1"))).unwrap(),
            None
        );

        free_handle(alice);
        free_handle(bob);
        free_handle(bob_reloaded);
        free_handle(bob_fresh);
    }

    #[test]
    fn recovery_helpers_round_trip_and_reject_tampering() {
        let code = generate_recovery_code().unwrap();
        let blob_json = recovery_seal_inner("A001", &code, "移动端备份".as_bytes()).unwrap();
        assert!(!blob_json.contains("移动端备份"));
        assert_eq!(
            recovery_open_inner("a001", &code, &blob_json).unwrap(),
            "移动端备份".as_bytes()
        );
        assert!(recovery_open_inner("B002", &code, &blob_json).is_err());
        assert!(recovery_open_inner("A001", "WRONG-CODE-1234", &blob_json).is_err());
    }

    #[test]
    fn staged_add_discard_and_join_uri_cert_helpers_work() {
        let alice = mls_init_inner("a001#and1").unwrap();
        let bob = mls_init_inner("b002#pc1").unwrap();
        with_handle(alice, |m| m.create("lan-chat-dm/a001:b002").map_err(|e| e.to_string())).unwrap();
        let bob_kp = with_handle(bob, |m| m.key_package().map_err(|e| e.to_string())).unwrap();

        let staged_json = mls_add_staged_inner(alice, "lan-chat-dm/a001:b002", &bob_kp, "b002#pc1").unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&staged_json).unwrap();
        assert_eq!(parsed["epoch"], 1);
        assert!(!parsed["welcome"].as_str().unwrap().is_empty());

        // Discard rolls back cleanly; re-stage and apply advances to epoch 1.
        with_handle(alice, |m| m.discard_pending("lan-chat-dm/a001:b002").map_err(|e| e.to_string())).unwrap();
        assert_eq!(with_handle(alice, |m| Ok(m.epoch("lan-chat-dm/a001:b002"))).unwrap(), Some(0));

        let _ = mls_add_staged_inner(alice, "lan-chat-dm/a001:b002", &bob_kp, "b002#pc1").unwrap();
        let ep = with_handle(alice, |m| m.apply_pending_commit("lan-chat-dm/a001:b002").map_err(|e| e.to_string())).unwrap();
        assert_eq!(ep, 1);

        let uri_json = parse_join_uri_inner("lanchat://join?v=1&host=192.168.1.9&port=8888&code=ab3d&fp=0429").unwrap();
        let uri_val: serde_json::Value = serde_json::from_str(&uri_json).unwrap();
        assert_eq!(uri_val["host"], "192.168.1.9");
        assert_eq!(uri_val["code"], "AB3D");
        assert_eq!(uri_val["fingerprint"], "0429");
        assert!(parse_join_uri_inner("http://evil.invalid").is_err());

        let cert_json = cert_info_inner(b"test-der-bytes").unwrap();
        let cert_val: serde_json::Value = serde_json::from_str(&cert_json).unwrap();
        assert_eq!(cert_val["sha256"].as_str().unwrap().len(), 64);
        assert_eq!(cert_val["code"].as_str().unwrap().len(), 4);

        free_handle(alice);
        free_handle(bob);
    }
}
