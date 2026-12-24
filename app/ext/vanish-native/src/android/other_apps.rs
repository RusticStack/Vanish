//! The camera app, the share sheet and the system's "Save to", each started for its answer.

use std::fmt::Display;
use std::fs::File;
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use nsh::activity::{self, ActivityError, ActivityResult, ContentUri, OutputFile, RESULT_OK};
use nsh::jni::JNIEnv;
use nsh::jni::errors::Result as Java;
use nsh::jni::objects::{JObject, JValue};
use nsh_core::geometry::DevicePixels;
use nsh_core::picker::{DEFAULT_QUALITY, PickRequest, PickedFile};
use nsh_core::prelude::*;

use super::jni::{context, string};

/// The longer side of a photo for a chat, in pixels: agents see no more.
const PHOTO: i32 = 2000;
/// `FLAG_GRANT_READ_URI_PERMISSION`, and with `FLAG_GRANT_WRITE_URI_PERMISSION`.
const READ: i32 = 1;
const READ_WRITE: i32 = 3;

type Answer = Pin<Box<dyn Future<Output = Result<ActivityResult, ActivityError>> + Send>>;

fn said(error: impl Display) -> String {
    error.to_string()
}

fn intent<'a>(env: &mut JNIEnv<'a>, action: &str) -> Java<JObject<'a>> {
    let action = string(env, action)?;
    env.new_object(
        "android/content/Intent",
        "(Ljava/lang/String;)V",
        &[(&action).into()],
    )
}

fn set_type(env: &mut JNIEnv<'_>, intent: &JObject<'_>, mime: &str) -> Java<()> {
    let mime = string(env, mime)?;
    let signature = "(Ljava/lang/String;)Landroid/content/Intent;";
    env.call_method(intent, "setType", signature, &[(&mime).into()])?;
    Ok(())
}

/// Hands the other app a file of this one, which travels with the intent's clip data.
fn hand(
    env: &mut JNIEnv<'_>,
    intent: &JObject<'_>,
    extra: &str,
    uri: &JObject<'_>,
    flags: i32,
) -> Java<()> {
    let extra = string(env, extra)?;
    env.call_method(
        intent,
        "putExtra",
        "(Ljava/lang/String;Landroid/os/Parcelable;)Landroid/content/Intent;",
        &[(&extra).into(), uri.into()],
    )?;
    let clip = env
        .call_static_method(
            "android/content/ClipData",
            "newRawUri",
            "(Ljava/lang/CharSequence;Landroid/net/Uri;)Landroid/content/ClipData;",
            &[(&extra).into(), uri.into()],
        )?
        .l()?;
    env.call_method(
        intent,
        "setClipData",
        "(Landroid/content/ClipData;)V",
        &[(&clip).into()],
    )?;
    env.call_method(
        intent,
        "addFlags",
        "(I)Landroid/content/Intent;",
        &[JValue::Int(flags)],
    )?;
    Ok(())
}

/// Starts what `make` describes, over the app.
fn start(
    make: impl for<'a> FnOnce(&mut JNIEnv<'a>) -> Java<JObject<'a>>,
) -> Result<Answer, String> {
    nsh::with_env(|env| {
        let intent = make(env)?;
        Ok(Box::pin(activity::start_for_result(env, &intent)) as Answer)
    })
    .map_err(said)
}

fn served(path: &Path) -> Result<ContentUri, String> {
    nsh::with_env(|env| Ok(activity::content_uri(env, path)))
        .map_err(said)?
        .map_err(said)?
        .ok_or_else(|| "The copy is not the app's own file.".to_owned())
}

/// Where the camera app writes; the file goes with it.
struct Photo(OutputFile);

impl Drop for Photo {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0.path);
    }
}

pub async fn take_photo() -> Result<Option<PickedFile>, String> {
    let photo = nsh::with_env(|env| Ok(activity::output_file(env, "photo.jpg")))
        .map_err(said)?
        .map(Photo)
        .map_err(said)?;
    let answer = start(|env| {
        let intent = intent(env, "android.media.action.IMAGE_CAPTURE")?;
        hand(env, &intent, "output", photo.0.uri.as_obj(), READ_WRITE)?;
        Ok(intent)
    })?;
    match answer.await {
        Ok(result) if result.code == RESULT_OK => {}
        Ok(_) => return Ok(None),
        Err(ActivityError::NotFound) => return Err("This phone has no camera app.".to_owned()),
        Err(error) => return Err(said(error)),
    }
    let mut wanted = PickRequest::new(false, 1);
    wanted.max_dimension = Some(DevicePixels(PHOTO));
    wanted.quality = Some(DEFAULT_QUALITY);
    blocking(move || nsh::picker::prepare_image(&photo.0.path, "photo.jpg", &wanted))
        .await
        .map_err(said)?
        .map(Some)
        .ok_or_else(|| "The camera app gave no photo.".to_owned())
}

pub async fn save(path: PathBuf) -> Result<bool, String> {
    let copy = served(&path)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let answer = start(|env| {
        let intent = intent(env, "android.intent.action.CREATE_DOCUMENT")?;
        let category = string(env, "android.intent.category.OPENABLE")?;
        let signature = "(Ljava/lang/String;)Landroid/content/Intent;";
        env.call_method(&intent, "addCategory", signature, &[(&category).into()])?;
        set_type(env, &intent, &copy.mime)?;
        let title = string(env, "android.intent.extra.TITLE")?;
        let name = string(env, &name)?;
        env.call_method(
            &intent,
            "putExtra",
            "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
            &[(&title).into(), (&name).into()],
        )?;
        Ok(intent)
    })?;
    let result = answer.await.map_err(said)?;
    let (RESULT_OK, Some(place)) = (result.code, result.data) else {
        return Ok(false);
    };
    let mut to = nsh::with_env(|env| {
        let uri = env
            .call_method(place.as_obj(), "getData", "()Landroid/net/Uri;", &[])?
            .l()?;
        open(env, &uri)
    })
    .map_err(|_| "Android did not open the new file.")?;
    blocking(move || {
        let done = File::open(&path).and_then(|mut from| std::io::copy(&mut from, &mut to));
        let _ = std::fs::remove_file(&path);
        done
    })
    .await
    .map_err(said)?
    .map_err(|error| format!("The file could not be written: {error}"))?;
    Ok(true)
}

/// Opens what the user chose, to write it anew.
#[allow(unsafe_code, reason = "a file descriptor of Java's becomes a file")]
fn open(env: &mut JNIEnv<'_>, uri: &JObject<'_>) -> Java<File> {
    let resolver = env
        .call_method(
            context()?,
            "getContentResolver",
            "()Landroid/content/ContentResolver;",
            &[],
        )?
        .l()?;
    let mode = string(env, "wt")?;
    let opened = env
        .call_method(
            &resolver,
            "openFileDescriptor",
            "(Landroid/net/Uri;Ljava/lang/String;)Landroid/os/ParcelFileDescriptor;",
            &[uri.into(), (&mode).into()],
        )?
        .l()?;
    let descriptor = env.call_method(&opened, "detachFd", "()I", &[])?.i()?;
    // SAFETY: `detachFd` gives it away; nothing else closes it.
    Ok(unsafe { File::from_raw_fd(descriptor) })
}

pub async fn share(path: PathBuf) -> Result<(), String> {
    let copy = served(&path)?;
    let answer = start(|env| {
        let send = intent(env, "android.intent.action.SEND")?;
        set_type(env, &send, &copy.mime)?;
        hand(
            env,
            &send,
            "android.intent.extra.STREAM",
            copy.uri.as_obj(),
            READ,
        )?;
        env.call_static_method(
            "android/content/Intent",
            "createChooser",
            "(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;",
            &[(&send).into(), (&JObject::null()).into()],
        )?
        .l()
    })?;
    answer.await.map(drop).map_err(said)
}
