//! What a long press on the app's icon offers.

use nsh::jni::JNIEnv;
use nsh::jni::errors::Result;
use nsh::jni::objects::JObject;

use super::jni::{context, string};

/// Android 7.1, the first with shortcuts.
const FIRST: i32 = 25;

/// Offers these links, the first one on top. Each is a title and where it leads.
pub fn offer(links: &[(String, String)]) {
    if let Err(error) = put(links) {
        log::warn!("vanish: launcher: {error}");
    }
}

fn put(links: &[(String, String)]) -> Result<()> {
    nsh::with_env(|env| {
        let version = env
            .get_static_field("android/os/Build$VERSION", "SDK_INT", "I")?
            .i()?;
        if version < FIRST {
            return Ok(());
        }
        let list = env.new_object("java/util/ArrayList", "()V", &[])?;
        for (title, link) in links {
            env.with_local_frame(16, |env| {
                let shortcut = shortcut(env, title, link)?;
                env.call_method(&list, "add", "(Ljava/lang/Object;)Z", &[(&shortcut).into()])?;
                Result::Ok(())
            })?;
        }
        let name = string(env, "shortcut")?;
        let manager = env
            .call_method(
                context()?,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[(&name).into()],
            )?
            .l()?;
        env.call_method(
            &manager,
            "setDynamicShortcuts",
            "(Ljava/util/List;)Z",
            &[(&list).into()],
        )?;
        Ok(())
    })
}

fn shortcut<'a>(env: &mut JNIEnv<'a>, title: &str, link: &str) -> Result<JObject<'a>> {
    const BUILDER: &str = "android/content/pm/ShortcutInfo$Builder";
    let context = context()?;
    let link = string(env, link)?;
    let title = string(env, title)?;
    let builder = env.new_object(
        BUILDER,
        "(Landroid/content/Context;Ljava/lang/String;)V",
        &[context.into(), (&link).into()],
    )?;
    env.call_method(
        &builder,
        "setShortLabel",
        format!("(Ljava/lang/CharSequence;)L{BUILDER};"),
        &[(&title).into()],
    )?;
    let about = env
        .call_method(
            context,
            "getApplicationInfo",
            "()Landroid/content/pm/ApplicationInfo;",
            &[],
        )?
        .l()?;
    let icon = env.get_field(&about, "icon", "I")?;
    let icon = env
        .call_static_method(
            "android/graphics/drawable/Icon",
            "createWithResource",
            "(Landroid/content/Context;I)Landroid/graphics/drawable/Icon;",
            &[context.into(), icon.borrow()],
        )?
        .l()?;
    env.call_method(
        &builder,
        "setIcon",
        format!("(Landroid/graphics/drawable/Icon;)L{BUILDER};"),
        &[(&icon).into()],
    )?;
    let intent = opens(env, context, &link)?;
    env.call_method(
        &builder,
        "setIntent",
        format!("(Landroid/content/Intent;)L{BUILDER};"),
        &[(&intent).into()],
    )?;
    env.call_method(
        &builder,
        "build",
        "()Landroid/content/pm/ShortcutInfo;",
        &[],
    )?
    .l()
}

fn opens<'a>(
    env: &mut JNIEnv<'a>,
    context: &JObject<'_>,
    link: &JObject<'_>,
) -> Result<JObject<'a>> {
    let link = env
        .call_static_method(
            "android/net/Uri",
            "parse",
            "(Ljava/lang/String;)Landroid/net/Uri;",
            &[link.into()],
        )?
        .l()?;
    let action = string(env, "android.intent.action.VIEW")?;
    let intent = env.new_object(
        "android/content/Intent",
        "(Ljava/lang/String;Landroid/net/Uri;)V",
        &[(&action).into(), (&link).into()],
    )?;
    let package = env
        .call_method(context, "getPackageName", "()Ljava/lang/String;", &[])?
        .l()?;
    env.call_method(
        &intent,
        "setPackage",
        "(Ljava/lang/String;)Landroid/content/Intent;",
        &[(&package).into()],
    )?;
    Ok(intent)
}
