import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import kapelle

Kirigami.ApplicationWindow {
    id: window

    readonly property var session: Backend.session

    // What is written and not sent, by thread, while Kapelle runs.
    property var drafts: ({})
    function setDraft(thread, text) {
        if (thread === "")
            return
        const now = Object.assign({}, drafts)
        if (text === "")
            delete now[thread]
        else
            now[thread] = text
        drafts = now
    }
    // Pasted images not sent yet, by thread, the same way.
    property var imageDrafts: ({})
    function setImageDraft(thread, images) {
        if (thread === "")
            return
        const now = Object.assign({}, imageDrafts)
        if (images.length === 0)
            delete now[thread]
        else
            now[thread] = images
        imageDrafts = now
    }

    // Quitting for real: the service and its agents are stopped first.
    function quit() {
        Backend.quit()
        Qt.quit()
    }
    // A file was read for the reader: it is shown, over everything.
    Connections {
        target: window.session

        function onFileOpened() {
            if (!(window.pageStack.layers.currentItem instanceof Reader))
                window.pageStack.layers.push(reader)
        }
    }

    Component {
        id: reader

        Reader {
            session: window.session
            draft: composer.text
            onMentioned: quote => composer.appendQuote(quote)
        }
    }

    // Back from the reader or the settings: to the message being written.
    Connections {
        target: window.pageStack.layers

        function onDepthChanged() {
            if (window.pageStack.layers.depth === 1)
                composer.focusEnd()
        }
    }

    // The whole screen for the window, and back.
    property int windowed: Window.Windowed
    Shortcut {
        sequences: [StandardKey.FullScreen, "F11"]
        context: Qt.ApplicationShortcut
        onActivated: {
            if (window.visibility === Window.FullScreen) {
                window.visibility = window.windowed
            } else {
                window.windowed = window.visibility
                window.visibility = Window.FullScreen
            }
        }
    }

    function openSettings() {
        pageStack.layers.push(Qt.resolvedUrl("SettingsPage.qml"), { session: window.session })
    }
    function openImport() {
        pageStack.layers.push(Qt.resolvedUrl("ImportPage.qml"), { session: window.session })
    }

    onClosing: close => {
        if (window.session.workingCount > 0) {
            close.accepted = false
            quitPrompt.open()
        }
    }

    Shortcut {
        sequences: [StandardKey.Quit]
        context: Qt.ApplicationShortcut
        onActivated: window.close()
    }

    Shortcut {
        sequences: [StandardKey.New]
        context: Qt.ApplicationShortcut
        enabled: window.session.threadProject !== ""
        onActivated: Backend.newThread(window.session.threadProject)
    }

    Kirigami.PromptDialog {
        id: quitPrompt

        readonly property int working: window.session.workingCount

        title: "Quit Kapelle?"
        subtitle: (working === 1 ? "A thread is" : working + " threads are") + " still working. Quitting stops " + (working === 1 ? "it" : "them") + "; you can continue " + (working === 1 ? "it" : "them") + " later."
        standardButtons: Kirigami.Dialog.NoButton
        customFooterActions: [
            Kirigami.Action {
                text: "Quit"
                icon.name: "application-exit"
                onTriggered: window.quit()
            },
            Kirigami.Action {
                text: "Keep running"
                icon.name: "dialog-cancel"
                onTriggered: quitPrompt.close()
            }
        ]
    }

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
    // `--settings`: the settings page is open from the start (for pictures);
    // `--import-t3`: the import from T3 Code.
    Component.onCompleted: {
        if (Qt.application.arguments.includes("--settings"))
            openSettings()
        if (Qt.application.arguments.includes("--import-t3"))
            openImport()
    }
    Timer {
        running: window.shotPath !== ""
        interval: Number(window.argument("--shot-delay")) || 3000
        // `--shot-up <pixels>`: the chat scrolled up that far first.
        onTriggered: {
            const up = Number(window.argument("--shot-up"))
            if (up > 0) {
                chat.scrollUp(up)
                grab.start()
            } else {
                window.takeShot()
            }
        }
    }
    Timer {
        id: grab
        interval: 500
        onTriggered: window.takeShot()
    }
    function takeShot() {
        // The page stack: the window's own root item can't be grabbed.
        window.pageStack.grabToImage(function (result) {
            if (!result.saveToFile(window.shotPath))
                console.warn("couldn't save the picture to", window.shotPath)
            Qt.quit()
        })
    }

    // One page fills the window; the reader, the settings and the import
    // open as layers over it (pageStack.layers.push).
    // The layers get a bar with their title and a way back; the page
    // under them has none.
    pageStack.globalToolBar.style: Kirigami.ApplicationHeaderStyle.ToolBar
    pageStack.initialPage: Kirigami.Page {
        padding: 0
        globalToolBarStyle: Kirigami.ApplicationHeaderStyle.None

        QQC2.SplitView {
            anchors.fill: parent

            QQC2.Pane {
                QQC2.SplitView.preferredWidth: Kirigami.Units.gridUnit * 16
                QQC2.SplitView.minimumWidth: Kirigami.Units.gridUnit * 10
                padding: 0

                Sidebar {
                    anchors.fill: parent
                    session: window.session
                    onSettingsRequested: window.openSettings()
                    onImportRequested: window.openImport()
                }
            }

            QQC2.Pane {
                QQC2.SplitView.fillWidth: true
                padding: 0
                // Where things are read: the colours of a view, not of a window's chrome.
                Kirigami.Theme.colorSet: Kirigami.Theme.View
                Kirigami.Theme.inherit: false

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

                    ChatView {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        id: chat

                        session: window.session
                        onEditRequested: text => composer.append(text)
                    }

                    Composer {
                        id: composer

                        Layout.fillWidth: true
                        session: window.session
                        drafts: window.drafts
                        imageDrafts: window.imageDrafts
                        onDraftChanged: (thread, text) => window.setDraft(thread, text)
                        onImageDraftChanged: (thread, images) => window.setImageDraft(thread, images)
                        onRevealRequested: item => chat.reveal(item)
                    }
                }
            }
        }
    }
}
