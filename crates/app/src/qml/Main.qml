import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import kapelle

Kirigami.ApplicationWindow {
    id: window

    readonly property var session: Backend.session
    readonly property bool darkPalette: Kirigami.ColorUtils.brightnessForColor(window.palette.window) === Kirigami.ColorUtils.Dark

    // Swiss Signal branding by default; switches live to native KDE Plasma colours when enabled.
    Kirigami.Theme.inherit: session.usePlasmaColors
    Kirigami.Theme.backgroundColor: session.usePlasmaColors ? undefined : (darkPalette ? "#0D0D0E" : "#FAFAFA")
    Kirigami.Theme.alternateBackgroundColor: session.usePlasmaColors ? undefined : (darkPalette ? "#141417" : "#FFFFFF")
    Kirigami.Theme.textColor: session.usePlasmaColors ? undefined : (darkPalette ? "#F2F2F3" : "#111113")
    Kirigami.Theme.disabledTextColor: session.usePlasmaColors ? undefined : (darkPalette ? "#8E8E96" : "#66666E")
    Kirigami.Theme.highlightColor: session.usePlasmaColors ? undefined : (darkPalette ? "#EC5230" : "#D94221")
    Kirigami.Theme.highlightedTextColor: session.usePlasmaColors ? undefined : "#FFFFFF"
    Kirigami.Theme.positiveTextColor: session.usePlasmaColors ? undefined : (darkPalette ? "#3BB273" : "#1E8750")
    Kirigami.Theme.neutralTextColor: session.usePlasmaColors ? undefined : (darkPalette ? "#E5A538" : "#B3740D")
    Kirigami.Theme.negativeTextColor: session.usePlasmaColors ? undefined : (darkPalette ? "#EB5252" : "#C93232")
    Kirigami.Theme.linkColor: session.usePlasmaColors ? undefined : (darkPalette ? "#F3775A" : "#C73818")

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
    // Attached files not sent yet, by thread, the same way.
    property var fileDrafts: ({})
    function setFileDraft(thread, files) {
        if (thread === "")
            return
        const now = Object.assign({}, fileDrafts)
        if (files.length === 0)
            delete now[thread]
        else
            now[thread] = files
        fileDrafts = now
    }

    // Quitting for real: the service and its agents are stopped first.
    function quit() {
        Backend.quit()
        Qt.quit()
    }
    // A file was read for the reader: it is shown, over everything.
    Connections {
        target: window.session

        // Stop Kapelle, from this window or another onto the same service.
        function onServiceStopped() {
            window.quit()
        }

        // An update replaced this window's program, and the service runs the new one already.
        function onServiceChanged() {
            if (window.session.windowOutdated) {
                Backend.restartWindow()
                window.quit()
            }
        }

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

    // The sidebar: put away by the user, or by itself while the window is
    // too narrow for it and a chat; then it opens over the chat instead.
    readonly property bool narrow: width < Kirigami.Units.gridUnit * 40
    readonly property bool sidebarShown: !session.sidebarHidden && !narrow
    readonly property real sidebarWidth: session.sidebarWidth > 0 ? session.sidebarWidth : Kirigami.Units.gridUnit * 16
    function toggleSidebar() {
        if (narrow)
            drawer.opened ? drawer.close() : drawer.open()
        else
            Backend.setSidebarHidden(!session.sidebarHidden)
    }
    // Shows the sidebar, hidden or not, and puts the cursor in its filter.
    function filterThreads() {
        if (narrow)
            drawer.open()
        else if (session.sidebarHidden)
            Backend.setSidebarHidden(false)
        sidebar.focusFilter()
    }
    onNarrowChanged: drawer.close()

    Shortcut {
        sequences: ["F9"]
        context: Qt.ApplicationShortcut
        onActivated: window.toggleSidebar()
    }

    // Ctrl+K while the sidebar isn't there: brought out, for filtering (its
    // own field takes Ctrl+K while it is).
    Shortcut {
        sequences: ["Ctrl+K"]
        context: Qt.ApplicationShortcut
        enabled: !sidebar.visible
        onActivated: window.filterThreads()
    }

    QQC2.Drawer {
        id: drawer

        edge: Qt.LeftEdge
        modal: true
        // Only where the sidebar is in it: dragged out in a wide window, it
        // would be empty.
        interactive: window.narrow
        width: Math.min(window.sidebarWidth, window.width * 0.85)
        height: window.height
        padding: 0

        Item {
            id: drawerSlot

            anchors.fill: parent
        }
    }

    // Picking a thread, or going to the settings, closes the sidebar
    // opened over the chat.
    readonly property string openThread: session.threadId
    onOpenThreadChanged: drawer.close()

    // One sidebar, in the split view or in the drawer, so what is typed in
    // its filter and how far it is scrolled stay as they were.
    Sidebar {
        id: sidebar

        parent: window.narrow ? drawerSlot : paneSlot
        anchors.fill: parent
        session: window.session
        onSettingsRequested: {
            drawer.close()
            window.openSettings()
        }
        onImportRequested: {
            drawer.close()
            window.openImport()
        }
        onAddOnRequested: machine => {
            drawer.close()
            window.openRemoteFolder(machine)
        }
    }

    // On the category `category` (an id of SettingsPage's), or the first.
    function openSettings(category) {
        const settings = pageStack.layers.push(Qt.resolvedUrl("SettingsPage.qml"), { session: window.session })
        if (category)
            settings.show(category)
    }
    function openImport() {
        pageStack.layers.push(Qt.resolvedUrl("ImportPage.qml"), { session: window.session })
    }
    function openMachines() {
        openSettings("computers")
    }
    // A project on the machine named `machine`, from the folders it lists.
    function openRemoteFolder(machine) {
        pageStack.layers.push(Qt.resolvedUrl("RemoteFolderPage.qml"), { session: window.session, machine: machine })
    }

    // A window onto the service running without one closes alone: the service goes on.
    onClosing: close => {
        if (window.session.quitQuestion !== "" && !window.session.ontoService) {
            close.accepted = false
            quitPrompt.open()
        }
    }

    // Esc leaves the layer in front (the reader, the settings, an import),
    // unless it asks something, or an import is under way: what it asks
    // takes Esc then.
    Shortcut {
        readonly property Item top: window.pageStack.layers.currentItem
        sequences: [StandardKey.Cancel]
        enabled: window.pageStack.layers.depth > 1 && !(top?.asking ?? false) && !(top?.importing ?? false)
        onActivated: window.pageStack.layers.pop()
    }

    Shortcut {
        sequences: [StandardKey.Quit]
        context: Qt.ApplicationShortcut
        onActivated: window.session.ontoService ? stopPrompt.open() : window.close()
    }

    Shortcut {
        sequences: [StandardKey.New]
        context: Qt.ApplicationShortcut
        enabled: window.session.threadProject !== ""
        onActivated: Backend.newThread(window.session.threadProject)
    }

    // Quit, in a window onto the service running without one: only the window, or Kapelle.
    Kirigami.PromptDialog {
        id: stopPrompt

        title: "Stop Kapelle on this computer?"
        subtitle: window.session.stopQuestion
        standardButtons: Kirigami.Dialog.NoButton
        customFooterActions: [
            Kirigami.Action {
                text: "Stop Kapelle"
                icon.name: "application-exit"
                onTriggered: {
                    Backend.stopService()
                    window.quit()
                }
            },
            Kirigami.Action {
                text: "Close the window"
                icon.name: "window-close"
                onTriggered: window.quit()
            }
        ]
    }

    // A newer window found an older service: it doesn't open onto it.
    Kirigami.PromptDialog {
        id: updatePrompt

        readonly property int working: window.session.serviceWorking

        visible: window.session.serviceOutdated !== ""
        title: "Kapelle was updated"
        subtitle: "Restart it to use the new version?" + (working === 1 ? " 1 thread is working and will be stopped." : working > 1 ? " " + working + " threads are working and will be stopped." : "")
        closePolicy: QQC2.Popup.NoAutoClose
        showCloseButton: false
        standardButtons: Kirigami.Dialog.NoButton
        customFooterActions: [
            Kirigami.Action {
                text: "Restart now"
                icon.name: "view-refresh"
                onTriggered: Backend.restartService(false)
            },
            Kirigami.Action {
                text: "When nothing is working"
                icon.name: "chronometer"
                visible: updatePrompt.working > 0
                onTriggered: {
                    Backend.restartService(true)
                    window.quit()
                }
            },
            Kirigami.Action {
                text: "Not now"
                icon.name: "dialog-cancel"
                onTriggered: window.quit()
            }
        ]
    }

    ConfirmDialog {
        id: quitPrompt

        title: "Quit Kapelle?"
        // What quitting stops, and what it leaves running on other machines.
        subtitle: window.session.quitQuestion
        actionText: "Quit"
        actionIcon: "application-exit"
        cancelText: "Keep running"
        onConfirmed: window.quit()
    }

    title: (session.threadTitle !== "" ? session.threadTitle + " — " : "") + (session.remoteHost !== "" ? "Kapelle on " + session.remoteHost : "Kapelle")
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

    // Desktop notifications: shown when a thread waits or ends its turn, unless
    // it is the one in front. Rust is told when the chat is seen: the window
    // in front, and no layer over it. A click comes back to the chat.
    Notifier {
        session: window.session
        layers: window.pageStack.layers
        active: window.active
        onOpened: thread => composer.answerNotified(thread)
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
    // `--machines`: the settings on the other machines; `--import-t3`: the import
    // from T3 Code; `--add-on <name>`: adding a project on that machine.
    Component.onCompleted: {
        // `--shot-width <pixels>`, `--shot-height <pixels>`, `--shot-drawer`:
        // a window of another size, the sidebar opened over the chat (for
        // pictures).
        const shotWidth = Number(argument("--shot-width"))
        if (shotWidth > 0)
            width = shotWidth
        const shotHeight = Number(argument("--shot-height"))
        if (shotHeight > 0)
            height = shotHeight
        if (Qt.application.arguments.includes("--shot-drawer"))
            Qt.callLater(drawer.open)
        if (Qt.application.arguments.includes("--settings"))
            openSettings()
        if (Qt.application.arguments.includes("--machines"))
            openMachines()
        if (Qt.application.arguments.includes("--import-t3"))
            openImport()
        if (argument("--add-on") !== "")
            openRemoteFolder(argument("--add-on"))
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
            // Not Qt.quit(): that closes the window first, which with a
            // thread working asks whether to quit, and no one answers.
            Qt.exit(0)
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
            id: split

            anchors.fill: parent

            // Dragged: the width is kept for the next start.
            onResizingChanged: {
                if (!resizing)
                    Backend.setSidebarWidth(Math.round(sidebarPane.width))
            }

            QQC2.Pane {
                id: sidebarPane

                visible: window.sidebarShown
                QQC2.SplitView.preferredWidth: window.sidebarWidth
                QQC2.SplitView.minimumWidth: Kirigami.Units.gridUnit * 10
                padding: 0

                Item {
                    id: paneSlot

                    anchors.fill: parent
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

                    // Once, in a window onto the service running without one.
                    Kirigami.InlineMessage {
                        Layout.fillWidth: true
                        Layout.margins: Kirigami.Units.smallSpacing
                        type: Kirigami.MessageType.Information
                        text: "Kapelle keeps running here without its window."
                        visible: window.session.serviceNote
                        showCloseButton: true
                        onVisibleChanged: if (!visible && window.session.serviceNote) Backend.serviceNoteSeen()
                    }

                    // A window onto the service that lost it, or that it restarts.
                    Kirigami.InlineMessage {
                        Layout.fillWidth: true
                        Layout.margins: Kirigami.Units.smallSpacing
                        type: Kirigami.MessageType.Warning
                        text: window.session.serviceState
                        visible: text !== ""
                    }

                    // A window on another Kapelle that can't reach it.
                    Kirigami.InlineMessage {
                        Layout.fillWidth: true
                        Layout.margins: Kirigami.Units.smallSpacing
                        type: Kirigami.MessageType.Warning
                        text: window.session.remoteState
                        visible: text !== ""
                    }

                    ChatView {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        id: chat

                        session: window.session
                        sidebarShown: window.sidebarShown || drawer.opened
                        onSidebarToggleRequested: window.toggleSidebar()
                        onEditRequested: text => composer.append(text)
                    }

                    Composer {
                        id: composer

                        Layout.fillWidth: true
                        session: window.session
                        drafts: window.drafts
                        imageDrafts: window.imageDrafts
                        fileDrafts: window.fileDrafts
                        covered: window.pageStack.layers.depth > 1
                        onDraftChanged: (thread, text) => window.setDraft(thread, text)
                        onImageDraftChanged: (thread, images) => window.setImageDraft(thread, images)
                        onFileDraftChanged: (thread, files) => window.setFileDraft(thread, files)
                        onRevealRequested: item => chat.reveal(item)
                    }
                }

                // Files dropped on the chat or the composer go with the message.
                DropArea {
                    id: fileDrop

                    anchors.fill: parent
                    enabled: composer.visible && !composer.readOnly
                    onEntered: drag => drag.accepted = drag.hasUrls
                    onDropped: drop => {
                        if (!drop.hasUrls)
                            return
                        drop.acceptProposedAction()
                        composer.attachUrls(Array.from(drop.urls, url => url.toString()))
                    }

                    Rectangle {
                        anchors.fill: parent
                        visible: fileDrop.containsDrag
                        color: Qt.alpha(Kirigami.Theme.highlightColor, 0.12)
                        border.color: Kirigami.Theme.highlightColor
                        border.width: 2

                        Kirigami.Heading {
                            anchors.centerIn: parent
                            level: 3
                            text: "Drop to attach"
                        }
                    }
                }
            }
        }
    }
}
