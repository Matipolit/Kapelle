//! What the Android app calls of Kapelle's Rust (`Native.kt`): each function takes and gives text
//! as UTF-8 bytes, as JNI's own strings are of another encoding, and nothing else happens here.
//! One that fails or panics gives null, for the app to show the text as it is.

mod net;
mod talk;
#[cfg(feature = "testing")]
mod testing;

use std::panic::{AssertUnwindSafe, catch_unwind};

use jni::objects::{JByteArray, JIntArray, JObject};
use jni::sys::jint;
use jni::{Env, EnvUnowned, Outcome};
use kapelle_text::call::{self, Call};
use kapelle_text::change::{self, LineKind};
use kapelle_text::cut::cut_all;
use kapelle_text::highlight::{highlight, language_of};
use kapelle_text::{ToolKind, brought, rich, short, title};
use kapelle_wire::Identity;

/// What `work` gives; `None` if it panics, which must not reach the app.
fn caught<T>(work: impl FnOnce() -> Option<T>) -> Option<T> {
    catch_unwind(AssertUnwindSafe(work)).ok().flatten()
}

/// Runs `work` with the texts in `given`, and gives the app what `hand` makes of the answer; null
/// for none, and when anything fails.
fn answered<'a, T, A: Default>(mut env: EnvUnowned<'a>, given: &[&JByteArray<'a>], work: impl FnOnce(&[&str]) -> Option<T>, hand: impl FnOnce(&mut Env<'a>, T) -> jni::errors::Result<A>) -> A {
    let outcome = env.with_env(|env| -> jni::errors::Result<A> {
        let bytes = given.iter().map(|text| env.convert_byte_array(text)).collect::<Result<Vec<_>, _>>()?;
        let texts: Vec<_> = bytes.iter().map(|bytes| String::from_utf8_lossy(bytes)).collect();
        let texts: Vec<&str> = texts.iter().map(|text| text.as_ref()).collect();
        caught(|| work(&texts)).map_or_else(|| Ok(A::default()), |answer| hand(env, answer))
    });
    match outcome.into_outcome() {
        Outcome::Ok(answer) => answer,
        Outcome::Err(_) | Outcome::Panic(_) => A::default(),
    }
}

fn numbers<'a>(env: &mut Env<'a>, numbers: Vec<i32>) -> jni::errors::Result<JIntArray<'a>> {
    let array = env.new_int_array(numbers.len())?;
    array.set_region(env, 0, &numbers)?;
    Ok(array)
}

fn bytes<'a>(env: &mut Env<'a>, bytes: Vec<u8>) -> jni::errors::Result<JByteArray<'a>> {
    env.byte_array_from_slice(&bytes)
}

fn text<'a>(env: &mut Env<'a>, text: String) -> jni::errors::Result<JByteArray<'a>> {
    env.byte_array_from_slice(text.as_bytes())
}

/// How long `text` is as Kotlin counts: in UTF-16.
fn echoed(text: &str) -> Vec<i32> {
    vec![units(text)]
}

fn units(text: &str) -> i32 {
    text.encode_utf16().count() as i32
}

/// Adds where each coloured stretch of `code` begins and ends, counted from `from`, and its
/// class's number, as `CodeClass` in Kotlin has them.
fn colour(code: &str, lang: &str, from: i32, out: &mut Vec<i32>) {
    let (mut at, mut unit) = (0, from);
    for (range, class) in highlight(code, lang) {
        let start = unit + units(&code[at..range.start]);
        let end = start + units(&code[range.clone()]);
        out.extend([start, end, class as i32]);
        (at, unit) = (range.end, end);
    }
}

fn coloured(code: &str, lang: &str) -> Vec<i32> {
    let mut out = Vec::new();
    colour(code, lang, 0, &mut out);
    out
}

/// How many lines `diff` has, each one's kind (`DiffLine`'s number), then the colours of the code
/// in it, each line's by itself, placed in the whole.
fn coloured_diff(diff: &str, lang: &str) -> Vec<i32> {
    // As the app cuts it: the empty line after the last break is one.
    let lines: Vec<&str> = diff.split('\n').collect();
    let mut kinds = change::kinds(diff);
    kinds.resize(lines.len(), LineKind::Kept);
    let mut out = vec![lines.len() as i32];
    out.extend(kinds.iter().map(|kind| *kind as i32));
    let mut from = 0;
    for (line, kind) in lines.iter().zip(&kinds) {
        let mark = line.chars().next().map_or(0, char::len_utf8);
        if matches!(kind, LineKind::Kept | LineKind::Added | LineKind::Removed) {
            colour(&line[mark..], lang, from + units(&line[..mark]), &mut out);
        }
        from += units(line) + 1;
    }
    out
}

/// The change an edit's input asks for: whether of every occurrence (0 or 1) and of how many
/// places, then on the next line the diff.
fn changed(input: &str) -> Option<String> {
    change::of_input(input).map(|change| format!("{} {}\n{}", i32::from(change.every), change.places, change.diff))
}

/// A call's kind by its stored name; `None` for one this app doesn't know.
fn kind(name: &str) -> Option<ToolKind> {
    serde_json::from_value(name.into()).ok()
}

/// What a call's row shows, a line each: its kind, the lines it added and removed when only its
/// input says them (else -1), and its title.
fn headed(name: &str, title: &str, input: &str) -> Option<String> {
    let stored = kind(name)?;
    let (kind, shown) = title::head(stored, title, input);
    let (added, removed) = call::counts(&Call { kind: stored, title, input, output: "" }).map_or((-1, -1), |(added, removed)| (added as i32, removed as i32));
    Some(format!("{}\n{added}\n{removed}\n{shown}", serde_json::to_value(kind).ok()?.as_str()?))
}

/// An opened call's parts, as JSON (`kapelle_text::call::Shown`).
fn parts(name: &str, title: &str, input: &str, output: &str) -> Option<String> {
    serde_json::to_string(&call::shown(&Call { kind: kind(name)?, title, input, output })).ok()
}

/// A line longer than this counts as several when text is cut for a phone's screen.
const WIDE_LINE: usize = 100;

/// How much is shown of texts under each other (a zero byte between them): how many lines are left
/// out, then where each text that is shown ends.
fn cut(texts: &str, most: jint) -> Vec<i32> {
    let texts: Vec<&str> = texts.split('\0').collect();
    let (ends, hidden) = cut_all(texts.iter().copied(), most.max(0) as usize, WIDE_LINE);
    std::iter::once(hidden as i32).chain(texts.iter().zip(ends).map(|(text, end)| units(&text[..end]))).collect()
}

/// A message's words without what it brought, and that, as JSON.
fn brought_with(text: &str) -> String {
    let (words, things) = brought::split(text);
    serde_json::json!({ "text": words, "things": things }).to_string()
}

/// Exports a function of texts to `Native.kt`: its name there, what it takes, and how it answers.
macro_rules! native {
    ($name:ident($($arg:ident),* $(; $number:ident)?) -> $answer:ident via $hand:ident, $work:expr) => {
        #[unsafe(no_mangle)]
        pub extern "system" fn $name<'a>(env: EnvUnowned<'a>, _: JObject<'a>, $($number: jint,)? $($arg: JByteArray<'a>),*) -> $answer<'a> {
            let work = $work;
            answered(env, &[$(&$arg),*], |given| work(given $(, $number)?), $hand)
        }
    };
}

// Only to measure what a call costs.
native!(Java_org_kapelle_android_model_Native_echoBytes(text) -> JIntArray via numbers, |given: &[&str]| Some(echoed(given[0])));
native!(Java_org_kapelle_android_model_Native_highlightBytes(code, lang) -> JIntArray via numbers, |given: &[&str]| Some(coloured(given[0], given[1])));
native!(Java_org_kapelle_android_model_Native_diffBytes(diff, lang) -> JIntArray via numbers, |given: &[&str]| Some(coloured_diff(given[0], given[1])));
native!(Java_org_kapelle_android_model_Native_changeBytes(input) -> JByteArray via text, |given: &[&str]| changed(given[0]));
native!(Java_org_kapelle_android_model_Native_linesBytes(old, new) -> JByteArray via text, |given: &[&str]| Some(change::lines(given[0], given[1])));
native!(Java_org_kapelle_android_model_Native_nearBytes(diff; around) -> JByteArray via text, |given: &[&str], around: jint| Some(change::near(given[0], around.max(0) as usize)));
native!(Java_org_kapelle_android_model_Native_putInBytes(diff) -> JIntArray via numbers, |given: &[&str]| {
    Some(change::put_in(given[0]).into_iter().flat_map(|(first, count)| [first as i32, count as i32]).collect::<Vec<i32>>())
});

native!(Java_org_kapelle_android_model_Native_markdownBytes(source) -> JByteArray via text, |given: &[&str]| serde_json::to_string(&rich::blocks(given[0])).ok());
native!(Java_org_kapelle_android_model_Native_plainBytes(source) -> JByteArray via text, |given: &[&str]| Some(rich::plain(given[0])));
native!(Java_org_kapelle_android_model_Native_cutBytes(texts; most) -> JIntArray via numbers, |given: &[&str], most: jint| Some(cut(given[0], most)));
native!(Java_org_kapelle_android_model_Native_broughtBytes(message) -> JByteArray via text, |given: &[&str]| Some(brought_with(given[0])));
native!(Java_org_kapelle_android_model_Native_languageBytes(path) -> JByteArray via text, |given: &[&str]| Some(language_of(given[0])));
native!(Java_org_kapelle_android_model_Native_limitBytes(label) -> JByteArray via text, |given: &[&str]| Some(short::limit_name(given[0])));
native!(Java_org_kapelle_android_model_Native_untilBytes(; seconds) -> JByteArray via text, |_: &[&str], seconds: jint| Some(short::until(seconds.into())));
native!(Java_org_kapelle_android_model_Native_tokensBytes(; count) -> JByteArray via text, |_: &[&str], count: jint| Some(short::tokens(count.max(0) as u64)));
native!(Java_org_kapelle_android_model_Native_headBytes(kind, title, input) -> JByteArray via text, |given: &[&str]| headed(given[0], given[1], given[2]));
native!(Java_org_kapelle_android_model_Native_aloneBytes(title) -> JByteArray via text, |given: &[&str]| Some(title::alone(given[0])));
native!(Java_org_kapelle_android_model_Native_shownBytes(kind, title, input, output) -> JByteArray via text, |given: &[&str]| parts(given[0], given[1], given[2], given[3]));

// The app's key: its private half, kept by the app, and its public one, in hex.
native!(Java_org_kapelle_android_transport_Wire_newKey() -> JByteArray via bytes, |_: &[&str]| Some(Identity::generate().private().to_vec()));

/// The key pair whose private half Kotlin keeps, given in hex.
fn identity(private: &str) -> Option<Identity> {
    Some(Identity::from_private(kapelle_wire::unhex(private)?.try_into().ok()?))
}

native!(Java_org_kapelle_android_transport_Wire_publicKey(private) -> JByteArray via text, |given: &[&str]| Some(identity(given[0])?.key().to_string()));
native!(Java_org_kapelle_android_transport_Wire_open(asked, private) -> JByteArray via text, |given: &[&str]| {
    let asked = serde_json::from_str(given[0]).ok()?;
    Some(match net::open(&asked, &identity(given[1])?) {
        Ok(opened) => format!("{} {} {}\n{}", opened.id, opened.talk, i32::from(opened.resumed), opened.welcome),
        Err(why) => why.said(),
    })
});
native!(Java_org_kapelle_android_transport_Wire_say(message; talk) -> JIntArray via numbers, |given: &[&str], talk: jint| {
    talk::say(talk, serde_json::from_str(given[0]).ok()?).then(Vec::new)
});
native!(Java_org_kapelle_android_transport_Wire_arrived(patience; talk) -> JIntArray via numbers, |given: &[&str], talk: jint| {
    talk::arrived(talk, std::time::Duration::from_millis(given[0].parse().ok()?));
    None
});
native!(Java_org_kapelle_android_transport_Wire_over(; talk) -> JByteArray via text, |_: &[&str], talk: jint| serde_json::to_string(&talk::over(talk)).ok());
native!(Java_org_kapelle_android_transport_Wire_next(; id) -> JByteArray via bytes, |_: &[&str], id: jint| net::next(id));
native!(Java_org_kapelle_android_transport_Wire_why(; id) -> JByteArray via text, |_: &[&str], id: jint| net::why(id).map(|why| why.said()));
native!(Java_org_kapelle_android_transport_Wire_send(message; id) -> JIntArray via numbers, |given: &[&str], id: jint| {
    net::send(id, serde_json::from_str(given[0]).ok()?).then(Vec::new)
});
native!(Java_org_kapelle_android_transport_Wire_close(; id) -> JIntArray via numbers, |_: &[&str], id: jint| {
    net::close(id);
    None
});
/// A pairing link's `{key, secret, name, direct, relay}`, or, after `!`, why it isn't one.
fn paired(link: &str) -> String {
    match kapelle_wire::link::PairingLink::parse(link) {
        Ok(link) => serde_json::json!({ "key": link.host, "secret": link.secret, "name": link.name, "direct": link.direct, "relay": link.relay }).to_string(),
        Err(why) => format!("!{why}"),
    }
}

native!(Java_org_kapelle_android_transport_Wire_pairingLink(link) -> JByteArray via text, |given: &[&str]| Some(paired(given[0])));
native!(Java_org_kapelle_android_transport_Wire_isSince(version, since) -> JIntArray via numbers, |given: &[&str]| {
    kapelle_wire::is_since(given[0], kapelle_wire::version(given[1])?).then(Vec::new)
});

#[cfg(feature = "testing")]
mod testing_natives {
    use super::*;

    native!(Java_org_kapelle_android_transport_TestWire_listen(private; port) -> JByteArray via text, |given: &[&str], port: jint| {
        let (id, port) = testing::listen(identity(given[0])?, port as u16);
        Some(format!("{id} {port}"))
    });
    native!(Java_org_kapelle_android_transport_TestWire_accept(relay; id) -> JByteArray via text, |given: &[&str], id: jint| {
        let came = testing::accept(id, Some(given[0]).filter(|relay| !relay.is_empty()))?;
        Some(format!("{}\n{}\n{}", came.id, came.peer, came.line))
    });
    native!(Java_org_kapelle_android_transport_TestWire_stop(; id) -> JIntArray via numbers, |_: &[&str], id: jint| {
        testing::stop(id);
        None
    });
    native!(Java_org_kapelle_android_transport_TestWire_seal(message; anew) -> JByteArray via bytes, |given: &[&str], anew: jint| Some(testing::seal(&serde_json::from_str(given[0]).ok()?, anew != 0)));

    /// Sealed bytes aren't text, so not through `native`.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_kapelle_android_transport_TestWire_unseal<'a>(mut env: EnvUnowned<'a>, _: JObject<'a>, sealed: JByteArray<'a>) -> JByteArray<'a> {
        let outcome = env.with_env(|env| -> jni::errors::Result<JByteArray<'a>> {
            let sealed = env.convert_byte_array(&sealed)?;
            caught(|| testing::unseal(&sealed)).map_or_else(|| Ok(JByteArray::null()), |event| bytes(env, event))
        });
        match outcome.into_outcome() {
            Outcome::Ok(event) => event,
            _ => JByteArray::null(),
        }
    }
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

    #[test]
    fn colours_are_placed_as_kotlin_counts() {
        // The keyword, then the number: by UTF-16 units.
        assert_eq!(coloured("🐢 let ż = 1", "rust"), [3, 6, 0, 11, 12, 4]);
        // Lines, each one's kind, then the colours: none in a hunk's line.
        assert_eq!(coloured_diff("@@ let\n-🐢 let\n+x\n", "rust"), [4, 3, 2, 1, 0, 11, 14, 0]);
    }

    #[test]
    fn texts_are_cut_where_kotlin_counts() {
        assert_eq!(cut("🐢\nb\0c\nd\0e", 3), [2, 4, 1]);
        assert_eq!(cut("", 3), [0, 0]);
    }

    #[test]
    fn a_calls_kind_is_read_by_its_stored_name() {
        assert_eq!(headed("other", "Run mcp_kapelle_be5802e6_Read", r#"{"file_path":"/a"}"#).as_deref(), Some("fileRead\n-1\n-1\n/a"));
        let edits = r#"{"Edits":[{"Target":"a","Replacement":"b"},{"Target":"c","Replacement":""}]}"#;
        assert_eq!(headed("fileChange", "/a", edits).as_deref(), Some("fileChange\n1\n2\n/a"));
        assert_eq!(headed("hologram", "x", ""), None);
        assert_eq!(parts("web", "x", "x", "").as_deref(), Some(r#"{"input":[],"output":[],"inputJson":false,"outputJson":false}"#));
        assert_eq!(parts("hologram", "x", "", ""), None);
    }

    #[test]
    fn a_change_says_what_it_is_before_its_diff() {
        assert_eq!(changed(r#"{"old_string":"a","new_string":"b","replace_all":true}"#).as_deref(), Some("1 1\n-a\n+b"));
        assert_eq!(changed("{}"), None);
    }
}
