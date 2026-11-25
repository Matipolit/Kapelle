import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

Kirigami.ApplicationWindow {
    id: window

    title: "Kapelle"
    visible: true
    width: 1100
    height: 720

    // `--shot <file.png>`: a picture of the window after `--shot-delay <ms>`
    // (3 s if not given), then quit. For looking at the window without a
    // person at it (tools/shot.sh).
    readonly property string shotPath: argument("--shot")
    function argument(name) {
        const args = Qt.application.arguments
        const at = args.indexOf(name)
        return at >= 0 && at + 1 < args.length ? args[at + 1] : ""
    }
    Timer {
        running: window.shotPath !== ""
        interval: Number(window.argument("--shot-delay")) || 3000
        // The page stack: the window's own root item can't be grabbed.
        onTriggered: window.pageStack.grabToImage(function (result) {
            if (!result.saveToFile(window.shotPath))
                console.warn("couldn't save the picture to", window.shotPath)
            Qt.quit()
        })
    }

    // One page fills the window; the reader and the settings open as layers
    // over it (pageStack.layers.push).
    pageStack.globalToolBar.style: Kirigami.ApplicationHeaderStyle.None
    pageStack.initialPage: Kirigami.Page {
        padding: 0

        SplitView {
            anchors.fill: parent

            Pane {
                SplitView.preferredWidth: Kirigami.Units.gridUnit * 16
                SplitView.minimumWidth: Kirigami.Units.gridUnit * 10
            }

            Pane {
                SplitView.fillWidth: true

                Kirigami.PlaceholderMessage {
                    anchors.centerIn: parent
                    width: parent.width - Kirigami.Units.gridUnit * 4
                    text: "No thread open"
                }
            }
        }
    }
}
