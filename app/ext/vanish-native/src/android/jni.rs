//! The two directions between this library and Java: calls into the service's class, and
//! what the service reports.

#![allow(
    unsafe_code,
    reason = "JNI exports and NSH's context are unsafe by nature"
)]

use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use nsh::jni::JNIEnv;
use nsh::jni::errors::Result;
use nsh::jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use nsh::jni::sys::jboolean;

use super::lock;

const SERVICE: &str = "dev.rusticstack.vanish.KeepAliveService";

struct App {
    context: GlobalRef,
    /// The service's class: a thread of Rust's cannot look it up by name.
    service: GlobalRef,
    dir: PathBuf,
}

static APP: OnceLock<App> = OnceLock::new();

// Only the private :sample process runs this activity. No intent extra can change the live client.
static SAMPLE: AtomicBool = AtomicBool::new(false);

#[unsafe(no_mangle)]
extern "system" fn Java_dev_rusticstack_vanish_SampleActivity_nativeEnter(
    _: JNIEnv<'_>,
    _: JClass<'_>,
) {
    SAMPLE.store(true, Ordering::Release);
}

pub fn in_sample() -> bool {
    SAMPLE.load(Ordering::Acquire)
}

pub fn toggle_sample() -> Result<()> {
    nsh::with_env(|env| {
        let activity =
            nsh::presenting_activity(env)?.ok_or(nsh::jni::errors::Error::NullPtr("activity"))?;
        if in_sample() {
            env.call_method(&activity, "finish", "()V", &[])?;
        } else {
            let intent = env.new_object("android/content/Intent", "()V", &[])?;
            let class = string(env, "dev.rusticstack.vanish.SampleActivity")?;
            env.call_method(
                &intent,
                "setClassName",
                "(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;",
                &[activity.as_obj().into(), (&class).into()],
            )?;
            env.call_method(
                &activity,
                "startActivity",
                "(Landroid/content/Intent;)V",
                &[(&intent).into()],
            )?;
        }
        Ok(())
    })
}

pub(super) fn string<'a>(env: &mut JNIEnv<'a>, text: &str) -> Result<JObject<'a>> {
    Ok(env.new_string(text)?.into())
}

fn load(env: &mut JNIEnv<'_>, context: &JObject<'_>) -> Result<App> {
    let loader = env
        .call_method(context, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
        .l()?;
    let name = string(env, SERVICE)?;
    let class = env
        .call_method(
            &loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[(&name).into()],
        )?
        .l()?;
    let files = env
        .call_method(context, "getFilesDir", "()Ljava/io/File;", &[])?
        .l()?;
    let path: JString = env
        .call_method(&files, "getAbsolutePath", "()Ljava/lang/String;", &[])?
        .l()?
        .into();
    let path: String = env.get_string(&path)?.into();
    Ok(App {
        context: env.new_global_ref(context)?,
        service: env.new_global_ref(class)?,
        dir: Path::new(&path).join("background"),
    })
}

fn init(env: &mut JNIEnv<'_>, context: &JObject<'_>) {
    if APP.get().is_some() {
        return;
    }
    match load(env, context) {
        Ok(app) => drop(APP.set(app)),
        Err(error) => log::error!("vanish: no context: {error}"),
    }
}

/// The service can run with no screen ever made, so the context comes from whoever is
/// first: the service, or a screen that NSH set it up for.
fn app() -> Option<&'static App> {
    if APP.get().is_none() {
        let raw = ndk_context::android_context().context();
        // SAFETY: a global reference NSH keeps for the life of the process.
        let context = unsafe { JObject::from_raw(raw.cast()) };
        let _ = nsh::with_env(|env| {
            init(env, &context);
            Ok(())
        });
    }
    APP.get()
}

/// The app's own `Context`.
pub(super) fn context() -> Result<&'static JObject<'static>> {
    let app = app().ok_or(nsh::jni::errors::Error::NullPtr("context"))?;
    Ok(app.context.as_obj())
}

fn call(f: impl FnOnce(&mut JNIEnv<'_>, &App, &JClass<'_>) -> Result<()>) -> io::Result<()> {
    let app = app().ok_or_else(|| io::Error::other("no context"))?;
    nsh::with_env(|env| f(env, app, <&JClass>::from(app.service.as_obj())))
        .map_err(io::Error::other)
}

fn log_failure(what: &str, done: io::Result<()>) {
    if let Err(error) = done {
        log::warn!("vanish: {what}: {error}");
    }
}

/// Where the app keeps what the connection needs between runs.
pub fn dir() -> Option<PathBuf> {
    Some(app()?.dir.clone())
}

pub fn routes() -> vanish_client::discovery::Routes {
    let mut routes = String::new();
    let result = call(|env, app, class| {
        let text: JString = env
            .call_static_method(
                class,
                "vpnRoutes",
                "(Landroid/content/Context;)Ljava/lang/String;",
                &[app.context.as_obj().into()],
            )?
            .l()?
            .into();
        routes = env.get_string(&text)?.into();
        Ok(())
    });
    log_failure("VPN routes", result);
    vanish_client::discovery::Routes::parse(&routes)
}

/// Whether the phone's battery saver is on.
pub fn saves_power() -> Option<bool> {
    let saves = nsh::with_env(|env| {
        let name = string(env, "power")?;
        let manager = env
            .call_method(
                context()?,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[(&name).into()],
            )?
            .l()?;
        env.call_method(&manager, "isPowerSaveMode", "()Z", &[])?
            .z()
    });
    saves.ok()
}

pub fn notifications_enabled() -> bool {
    let mut enabled = false;
    let result = call(|env, app, class| {
        enabled = env
            .call_static_method(
                class,
                "allowed",
                "(Landroid/content/Context;)Z",
                &[app.context.as_obj().into()],
            )?
            .z()?;
        Ok(())
    });
    log_failure("notifications", result);
    enabled
}

/// Starts or stops the foreground service that keeps the process, and so the socket.
pub fn service(on: bool) -> bool {
    let done = call(|env, app, _| {
        let intent = env.new_object("android/content/Intent", "()V", &[])?;
        let package = env
            .call_method(&app.context, "getPackageName", "()Ljava/lang/String;", &[])?
            .l()?;
        let class = string(env, SERVICE)?;
        env.call_method(
            &intent,
            "setClassName",
            "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
            &[(&package).into(), (&class).into()],
        )?;
        let (method, signature) = if on {
            (
                "startForegroundService",
                "(Landroid/content/Intent;)Landroid/content/ComponentName;",
            )
        } else {
            ("stopService", "(Landroid/content/Intent;)Z")
        };
        env.call_method(&app.context, method, signature, &[(&intent).into()])?;
        Ok(())
    });
    let ok = done.is_ok();
    log_failure("service", done);
    ok
}

/// Rewords the service's notification, when the service runs.
pub fn update(text: &str) {
    let done = call(|env, app, class| {
        let text = string(env, text)?;
        env.call_static_method(
            class,
            "update",
            "(Landroid/content/Context;Ljava/lang/String;)V",
            &[app.context.as_obj().into(), (&text).into()],
        )?;
        Ok(())
    });
    log_failure("update", done);
}

/// A notification about a thread; pressing it opens `link`. `tag` names the thread.
pub fn notice(tag: &str, title: &str, text: &str, link: &str, sound: bool) {
    let done = call(|env, app, class| {
        let strings = [tag, title, text, link].map(|s| string(env, s));
        let [tag, title, text, link] = strings;
        let (tag, title, text, link) = (tag?, title?, text?, link?);
        env.call_static_method(
            class,
            "notice",
            "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Z)V",
            &[
                app.context.as_obj().into(),
                JValue::from(&tag),
                JValue::from(&title),
                JValue::from(&text),
                JValue::from(&link),
                JValue::from(sound),
            ],
        )?;
        Ok(())
    });
    log_failure("notice", done);
}

/// Takes down the thread's notification: it was answered or read elsewhere.
pub fn cancel(tag: &str) {
    let done = call(|env, app, class| {
        let tag = string(env, tag)?;
        env.call_static_method(
            class,
            "cancel",
            "(Landroid/content/Context;Ljava/lang/String;)V",
            &[app.context.as_obj().into(), (&tag).into()],
        )?;
        Ok(())
    });
    log_failure("cancel", done);
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_rusticstack_vanish_KeepAliveService_nativeStart<'a>(
    mut env: JNIEnv<'a>,
    _: JClass<'a>,
    context: JObject<'a>,
    network: jboolean,
) -> jboolean {
    init(&mut env, &context);
    let mut host = lock();
    // The request to start may have crossed a later request to stop.
    if !crate::computers::wants_service() {
        return 0;
    }
    host.network = network != 0;
    host.set_kept(true);
    host.shown.clear();
    if host.start().is_none() {
        host.set_kept(false);
        return 0;
    }
    host.say();
    1
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_rusticstack_vanish_KeepAliveService_nativeStop(
    _: JNIEnv<'_>,
    _: JClass<'_>,
) {
    lock().set_kept(false);
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_rusticstack_vanish_KeepAliveService_nativeNetwork(
    _: JNIEnv<'_>,
    _: JClass<'_>,
    network: jboolean,
) {
    lock().network(network != 0);
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_rusticstack_vanish_KeepAliveService_nativeVisible(
    _: JNIEnv<'_>,
    _: JClass<'_>,
    visible: jboolean,
) {
    lock().visible(visible != 0);
}

#[unsafe(no_mangle)]
extern "system" fn Java_dev_rusticstack_vanish_KeepAliveService_nativeScreenOn(
    _: JNIEnv<'_>,
    _: JClass<'_>,
) {
    lock().screen_on();
}
