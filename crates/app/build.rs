//! Builds Kapelle's little C++, against the same Qt as qtbridge: handing Qt
//! the QML compiled ahead of time (`src/qml_cache.cpp`; the compiling is done
//! here too), reading images off the clipboard (`src/clipboard.cpp`), and
//! drawing the composer's Markdown (`src/composer_style.cpp`).

use std::path::{Path, PathBuf};
use std::process::Command;

use qtbridge_build_utils::qt_build::QtInstallation;

fn main() {
    for ext in ["rs", "cpp", "h"] {
        println!("cargo::rerun-if-changed=src/qml_cache.{ext}");
        println!("cargo::rerun-if-changed=src/clipboard.{ext}");
        println!("cargo::rerun-if-changed=src/activities.{ext}");
        println!("cargo::rerun-if-changed=src/composer_style.{ext}");
    }
    println!("cargo::rerun-if-changed=src/composer_highlighter.h");
    println!("cargo::rerun-if-changed=src/app_icon.h");
    // The packages name the Qt Declarative they are built against here, so
    // that a new Qt compiles the QML and the C++ again. Watching Qt's files
    // wouldn't: an update keeps the dates they were packaged on, older than
    // the last build. A plain `cargo build` after a Qt update needs
    // `touch crates/app/build.rs`.
    println!("cargo::rerun-if-env-changed=KAPELLE_QT_VERSION");
    let qt = QtInstallation::default();
    // The activity watcher is a QObject for its slot (a D-Bus signal is
    // delivered to one), and the composer's highlighter has properties for
    // QML: moc makes their meta-objects. moc includes the header by a path
    // relative to its output; both paths are the real ones, so that a
    // worktree whose `target` is a link to another checkout's still includes
    // its own header.
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap()).canonicalize().unwrap();
    // Read as it runs, not built in: checkouts sharing a target directory
    // share this script's build too.
    let src = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("src").canonicalize().unwrap();
    let moc = out_dir.join("moc_activities_watcher.cpp");
    qt.run_moc(&src.join("activities_watcher.h"), &moc);
    let highlighter_moc = out_dir.join("moc_composer_highlighter.cpp");
    qt.run_moc(&src.join("composer_highlighter.h"), &highlighter_moc);
    let mut build = cxx_build::bridges(["src/main.rs", "src/qml_cache.rs", "src/clipboard.rs", "src/activities.rs", "src/composer_style.rs"]);
    build.std("c++17").file("src/qml_cache.cpp").file("src/clipboard.cpp").file("src/activities.cpp").file(&moc);
    build.file("src/composer_style.cpp").file(&highlighter_moc);
    qt.configure_builder(&mut build);
    let modules = vec!["Core", "Gui", "Qml", "Quick", "DBus"];
    for dir in qt.include_dirs(modules.iter(), false) {
        build.include(dir);
    }
    qml_cache(&qt);
    build.compile("kapelle-cpp");
    qt.link_modules(modules);
}

/// Where `main.rs` embeds the QML (`include_bytes_qml!`): each directory and
/// its resource path.
const QML_DIRS: [(&str, &str); 1] = [("src/qml", "/kapelle/qml")];

/// Compiles the QML and JavaScript files to Qt's bytecode (see
/// `src/qml_cache.rs`) with the host's `qmlcachegen`, which must be the same
/// version as the Qt linked in, under the resource paths Qt will look them
/// up by, and lists them for `qml_cache.rs` to embed. Only bytecode:
/// compiling bindings to C++ as well needs to know every type, and qtbridge
/// registers Kapelle's at run time.
fn qml_cache(qt: &QtInstallation) {
    let libexec = qt.qt_paths.query("QT_HOST_LIBEXECS").expect("qtpaths failed to query QT_HOST_LIBEXECS");
    let qmlcachegen = Path::new(libexec.trim()).join("qmlcachegen");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let out = out_dir.join("qmlcache");
    std::fs::create_dir_all(&out).unwrap();
    let (mut statics, mut units) = (String::new(), String::new());
    let mut count = 0;
    for (dir, prefix) in QML_DIRS {
        // A directory: any change in it, files added or removed included.
        println!("cargo::rerun-if-changed={dir}");
        for file in qml_files(Path::new(dir)) {
            let relative = file.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/");
            let resource = format!("{prefix}/{relative}");
            let output = out.join(format!("{}.qmlc", resource.trim_start_matches('/').replace(['/', '.'], "_")));
            let result = Command::new(&qmlcachegen)
                .args(["--bare", "--only-bytecode", "--resource-path", &resource, "-o"])
                .arg(&output)
                .arg(&file)
                .output()
                .unwrap_or_else(|err| panic!("couldn't run {}: {err}", qmlcachegen.display()));
            assert!(result.status.success(), "qmlcachegen failed on {resource}:\n{}", String::from_utf8_lossy(&result.stderr));
            let size = std::fs::metadata(&output).unwrap().len();
            statics.push_str(&format!(
                "static UNIT_{count}: Aligned<[u8; {size}]> = Aligned(*include_bytes!({:?}));\n",
                output.display().to_string()
            ));
            units.push_str(&format!("    ({resource:?}, &UNIT_{count}.0),\n"));
            count += 1;
        }
    }
    let code = format!("{statics}static UNITS: [(&str, &[u8]); {count}] = [\n{units}];\n");
    std::fs::write(out_dir.join("qml_units.rs"), code).unwrap();
}

/// The QML and JavaScript files under `dir`, in a stable order.
fn qml_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap_or_else(|err| panic!("couldn't read {}: {err}", dir.display())) {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(qml_files(&path));
        } else if path.extension().is_some_and(|ext| ext == "qml" || ext == "js" || ext == "mjs") {
            files.push(path);
        }
    }
    files.sort();
    files
}
