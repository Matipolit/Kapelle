import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.delegates as Delegates
import kapelle

// The settings, by category: their list on the left and the one picked
// beside it. In a window too narrow for both, the list alone, and a
// category opens over it as a layer of its own.
//
// A category's page takes the session; `asking` says that it has a
// question open, which Esc is then for.
Kirigami.Page {
    id: page

    required property var session
    // The category shown, by id.
    property string category: "general"

    readonly property var categories: [
        { id: "general", name: "General", icon: "configure", page: "GeneralSettings.qml" },
        { id: "chats", name: "Chats", icon: "view-conversation-balloon", page: "ChatSettings.qml" },
        { id: "profiles", name: "Profiles", icon: "system-users", page: "ProfileSettings.qml" },
        { id: "computers", name: "Computers", icon: "computer", page: "ComputersPage.qml" }
    ]
    // The category shown asks something: Esc, or a notification's click,
    // leaves the page alone.
    readonly property bool asking: pane.item?.asking ?? false
    // The window's width, not the page's: that is 0 while the page is made.
    readonly property bool narrow: (applicationWindow()?.width ?? 0) < Kirigami.Units.gridUnit * 34
    // The category opened over the list in a narrow window, while it is.
    property Item categoryLayer: null

    // Shows the category `id`: beside the list, or over it in a narrow window.
    function show(id) {
        const at = categories.findIndex(category => category.id === id)
        if (at < 0)
            return
        category = id
        if (narrow)
            categoryLayer = applicationWindow().pageStack.layers.push(Qt.resolvedUrl(categories[at].page), { session: page.session })
    }
    // The pane's category, made only while the pane shows: in a narrow
    // window it is the layer's alone.
    function load() {
        const at = Math.max(0, categories.findIndex(category => category.id === page.category))
        pane.setSource(Qt.resolvedUrl(categories[at].page), { session: page.session })
    }
    onCategoryChanged: load()
    Component.onCompleted: load()
    // Wide enough again: the category opened as a layer goes back into the
    // pane, if it is in front and asks nothing. (Narrow again, the list
    // shows alone, as it opens in a narrow window.)
    onNarrowChanged: {
        const layers = applicationWindow().pageStack.layers
        if (!narrow && categoryLayer !== null && layers.currentItem === categoryLayer && !(categoryLayer.asking ?? false))
            layers.pop()
    }

    title: "Settings"
    padding: 0

    RowLayout {
        anchors.fill: parent
        spacing: 0

        QQC2.ScrollView {
            Layout.fillHeight: true
            Layout.fillWidth: page.narrow
            Layout.preferredWidth: Kirigami.Units.gridUnit * 12
            Kirigami.Theme.colorSet: Kirigami.Theme.View
            Kirigami.Theme.inherit: false

            background: Rectangle {
                color: Kirigami.Theme.backgroundColor
            }

            ListView {
                model: page.categories
                topMargin: Kirigami.Units.smallSpacing
                bottomMargin: Kirigami.Units.smallSpacing

                delegate: Delegates.RoundedItemDelegate {
                    required property var modelData

                    width: ListView.view.width
                    text: modelData.name
                    icon.name: modelData.icon
                    highlighted: !page.narrow && modelData.id === page.category
                    onClicked: page.show(modelData.id)
                }
            }
        }

        Kirigami.Separator {
            Layout.fillHeight: true
            visible: !page.narrow
        }

        Loader {
            id: pane

            Layout.fillWidth: true
            Layout.fillHeight: true
            active: !page.narrow
            visible: active
        }
    }
}
