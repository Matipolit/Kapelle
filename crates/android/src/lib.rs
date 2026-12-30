//! What the Android app calls of Kapelle's Rust (`Native.kt`): each function takes and gives text
//! as UTF-8 bytes, as JNI's own strings are of another encoding, and nothing else happens here.
//! One that fails or panics gives null, for the app to show the text as it is.

use std::panic::{AssertUnwindSafe, catch_unwind};

use jni::objects::{JByteArray, JIntArray, JObject};
use jni::{EnvUnowned, Outcome};

/// What `work` gives; `None` if it panics, which must not reach the app.
fn caught<T>(work: impl FnOnce() -> Option<T>) -> Option<T> {
    catch_unwind(AssertUnwindSafe(work)).ok().flatten()
}

/// Calls `work` with the texts in `given`, and hands the app the numbers it gives; null for none.
fn numbers<'a>(mut env: EnvUnowned<'a>, given: &[&JByteArray<'a>], work: impl FnOnce(&[&str]) -> Option<Vec<i32>>) -> JIntArray<'a> {
    let outcome = env.with_env(|env| -> jni::errors::Result<JIntArray<'a>> {
        let bytes = given.iter().map(|text| env.convert_byte_array(text)).collect::<Result<Vec<_>, _>>()?;
        let texts: Vec<_> = bytes.iter().map(|bytes| String::from_utf8_lossy(bytes)).collect();
        let texts: Vec<&str> = texts.iter().map(|text| text.as_ref()).collect();
        let Some(numbers) = caught(|| work(&texts)) else { return Ok(JIntArray::null()) };
        let array = env.new_int_array(numbers.len())?;
        array.set_region(env, 0, &numbers)?;
        Ok(array)
    });
    match outcome.into_outcome() {
        Outcome::Ok(array) => array,
        Outcome::Err(_) | Outcome::Panic(_) => JIntArray::null(),
    }
}

/// How long `text` is as Kotlin counts: in UTF-16.
fn echoed(text: &str) -> Vec<i32> {
    vec![text.encode_utf16().count() as i32]
}

/// Only to measure what a call costs.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_kapelle_android_model_Native_echoBytes<'a>(env: EnvUnowned<'a>, _: JObject<'a>, text: JByteArray<'a>) -> JIntArray<'a> {
    numbers(env, &[&text], |given| Some(echoed(given[0])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_gives_nothing() {
        assert_eq!(caught(|| Some(3)), Some(3));
        assert_eq!(caught(|| -> Option<i32> { panic!("made up") }), None);
    }

    #[test]
    fn a_text_is_counted_as_kotlin_counts() {
        assert_eq!(echoed("żółw 🐢"), [7]);
    }
}
