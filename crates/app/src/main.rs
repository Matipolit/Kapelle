mod qml_cache;

// The window's backend arrives with the sidebar; until then the core is only linked.
use kapelle_core as _;

use qtbridge::QApp;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    // No Qt Quick Controls style is picked here or in the QML: the
    // platform's wins, which on Plasma is Breeze.
    let mut app = QApp::new();
    // The same files twice: compiled (see `qml_cache` and `build.rs`'s
    // `QML_DIRS`) and as source.
    qml_cache::register();
    qtbridge::include_bytes_qml!("qml", "kapelle");
    app.application_name("kapelle").load_qml_from_file("qrc:/kapelle/qml/Main.qml");
    let code = app.run();
    drop(app);
    std::process::exit(code);
}
