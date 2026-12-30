//! What `dev.musubi.app.Native` calls. Requests and answers are JSON in UTF-8 bytes, because
//! strings between Java and native code are in a different encoding.

use jni::{
    Env, EnvUnowned, JValue, errors::ThrowRuntimeExAndDefault, jni_sig, jni_str,
    objects::{JByteArray, JClass, JObject},
    sys::{jbyteArray, jobject},
};
use std::ffi::{CStr, CString, c_char, c_void};

type Bytes<'a> = JByteArray<'a>;

fn text(env: &Env, bytes: &Bytes) -> jni::errors::Result<CString> {
    // A request with a zero in it is no JSON, so nothing is lost by refusing it.
    Ok(CString::new(env.convert_byte_array(bytes)?).unwrap_or_default())
}

/// Takes an answer of the library and wipes it there.
fn answer<'a>(env: &mut Env<'a>, said: *mut c_char) -> jni::errors::Result<Bytes<'a>> {
    if said.is_null() {
        return Ok(Bytes::null());
    }
    let bytes = env.byte_array_from_slice(unsafe { CStr::from_ptr(said) }.to_bytes());
    unsafe { keys::ffi::keys_free(said) };
    bytes
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_musubi_app_Native_keys<'a>(mut env: EnvUnowned<'a>, _: JClass<'a>, request: Bytes<'a>) -> Bytes<'a> {
    env.with_env(|env| -> jni::errors::Result<_> {
        let request = text(env, &request)?;
        answer(env, unsafe { keys::ffi::keys_call(request.as_ptr()) })
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_musubi_app_Native_vault<'a>(mut env: EnvUnowned<'a>, _: JClass<'a>, request: Bytes<'a>) -> Bytes<'a> {
    env.with_env(|env| -> jni::errors::Result<_> {
        let request = text(env, &request)?;
        answer(env, unsafe { vault::ffi::vault_call(request.as_ptr()) })
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// The way back to the app, for as long as one call runs. It is only used on the thread of that call.
struct Way {
    env: *mut jni::sys::JNIEnv,
    wire: jobject,
}

unsafe extern "C" fn ask(ctx: *const c_void, request: *const c_char, slot: *mut c_void, reply: unsafe extern "C" fn(*mut c_void, *const c_char)) {
    let way = unsafe { &*ctx.cast::<Way>() };
    let request = unsafe { CStr::from_ptr(request) }.to_bytes();
    let said = unsafe { EnvUnowned::from_raw(way.env) }
        .with_env(|env| -> jni::errors::Result<Vec<u8>> {
            // Many of these may come in one call, and nothing is given back before it ends.
            let said = env.with_local_frame(8, |env| -> jni::errors::Result<Vec<u8>> {
                let wire = unsafe { JObject::from_raw(env, way.wire) };
                let request = env.byte_array_from_slice(request)?;
                let said = env.call_method(&wire, jni_str!("call"), jni_sig!("([B)[B"), &[JValue::Object(&request)])?.l()?;
                let said = unsafe { Bytes::from_raw(env, said.into_raw() as jbyteArray) };
                env.convert_byte_array(&said)
            });
            if said.is_err() {
                // Without an answer it counts as no connection.
                env.exception_clear();
            }
            Ok(said.unwrap_or_default())
        })
        .resolve::<ThrowRuntimeExAndDefault>();
    if let Ok(said) = CString::new(said) {
        unsafe { reply(slot, said.as_ptr()) };
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_musubi_app_Native_talk<'a>(mut env: EnvUnowned<'a>, _: JClass<'a>, request: Bytes<'a>, wire: JObject<'a>) -> Bytes<'a> {
    let request = env.with_env(|env| text(env, &request)).resolve::<ThrowRuntimeExAndDefault>();
    let way = Way { env: env.as_raw(), wire: wire.as_raw() };
    let said = unsafe { vault::talk::talk_call(request.as_ptr(), ask, (&raw const way).cast()) };
    env.with_env(|env| answer(env, said)).resolve::<ThrowRuntimeExAndDefault>()
}
