import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import kapelle

Kirigami.ApplicationWindow {
    id: window

    readonly property var session: Backend.session

    title: session.threadTitle !== "" ? session.threadTitle + " — Kapelle" : "Kapelle"
    visible: true
    width: 1100
    height: 720

    // Shown, in front and focused: when Kapelle is started a second time.
    function showWindow() {
        if (visibility === Window.Minimized)
            showNormal()
        else
            show()
        raise()
        requestActivate()
    }

    Connections {
        target: window.session

        function onShowRequested() {
            window.showWindow()
        }
    }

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

        QQC2.SplitView {
            anchors.fill: parent

            QQC2.Pane {
                QQC2.SplitView.preferredWidth: Kirigami.Units.gridUnit * 16
                QQC2.SplitView.minimumWidth: Kirigami.Units.gridUnit * 10
                padding: 0

                Sidebar {
                    anchors.fill: parent
                    session: window.session
                }
            }

            QQC2.Pane {
                QQC2.SplitView.fillWidth: true
                padding: 0

                ColumnLayout {
                    anchors.fill: parent
                    spacing: 0

                    Kirigami.InlineMessage {
                        Layout.fillWidth: true
                        Layout.margins: Kirigami.Units.smallSpacing
                        type: Kirigami.MessageType.Error
                        text: window.session.problem
                        visible: text !== ""
                    }

                    Item {
                        Layout.fillWidth: true
                        Layout.fillHeight: true

                        Kirigami.PlaceholderMessage {
                            anchors.centerIn: parent
                            width: parent.width - Kirigami.Units.gridUnit * 4
                            text: window.session.threadId === "" ? "No thread open" : window.session.threadTitle
                        }
                    }
                }
            }
        }
    }
}
