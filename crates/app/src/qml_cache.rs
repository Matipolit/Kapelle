//! Kapelle's QML, compiled to Qt's bytecode when Kapelle is built, so that
//! starting doesn't parse and compile every file. `build.rs` runs
//! `qmlcachegen` on each QML and JavaScript file, under the path
//! `include_bytes_qml!` gives it in `main.rs`; the compiled files are
//! embedded here, and `qml_cache.cpp` hands them to Qt, which takes one in
//! place of the embedded source when its path matches. The sources stay
//! embedded: Qt compiles those as before if it can't use the compiled ones
//! (another Qt version at run time). Taken from qtcord.

#[cxx::bridge(namespace = "kapelle")]
mod ffi {
    unsafe extern "C++" {
        include!("kapelle/src/qml_cache.h");

        /// Qt keeps `data` and reads it as it loads the file, so it must be
        /// a static.
        fn add_qml_unit(path: &str, data: &[u8]);
        fn register_qml_cache();
    }
}

/// Qt reads compiled files in place, and wants them 16-byte aligned.
#[repr(C, align(16))]
struct Aligned<T>(T);

// `UNITS: [(&str, &[u8]); _]`: each resource path and its compiled file,
// written by build.rs.
include!(concat!(env!("OUT_DIR"), "/qml_units.rs"));

/// Before the first QML file is loaded.
pub fn register() {
    for (path, data) in UNITS {
        debug_assert_eq!(data.as_ptr() as usize % 16, 0);
        ffi::add_qml_unit(path, data);
    }
    ffi::register_qml_cache();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(dir: &std::path::Path) -> usize {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .map(|path| {
                if path.is_dir() {
                    count(&path)
                } else {
                    usize::from(path.extension().is_some_and(|ext| ext == "qml" || ext == "js"))
                }
            })
            .sum()
    }

    #[test]
    fn every_qml_file_is_compiled_and_aligned() {
        assert_eq!(UNITS.len(), count(std::path::Path::new("src/qml")));
        for (path, data) in UNITS {
            assert!(path.starts_with("/kapelle/qml/"), "{path}");
            // `QV4::CompiledData::magic_str`.
            assert!(data.starts_with(b"qv4cdata"), "{path}");
            assert_eq!(data.as_ptr() as usize % 16, 0, "{path}");
        }
    }
}
