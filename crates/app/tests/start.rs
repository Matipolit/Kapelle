//! How a window is started, by an older Kapelle too: one of 0.9 restarting a Qt window passes
//! `--qt`, or has `KAPELLE_QT=1` set, and the window drawn with zax opens all the same.

use crate::common::{kapelle, stderr, stdout};

#[test]
fn an_old_restart_with_qt_still_starts() {
    let dir = tempfile::tempdir().unwrap();
    for args in [&["--qt", "--help"][..], &["--zax", "--help"], &["--help"]] {
        let output = kapelle(dir.path(), args).env("KAPELLE_QT", "1").output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", stderr(&output));
        assert!(stdout(&output).starts_with("kapelle - "), "{args:?}: {}", stdout(&output));
        assert_eq!(stderr(&output), "", "{args:?}");
    }
}
