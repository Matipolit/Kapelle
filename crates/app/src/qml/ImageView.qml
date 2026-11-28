import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

// A picture to look at: fitted to the view (never enlarged past its own
// size), or zoomed with Ctrl and the wheel, and moved around by dragging
// and scrolling.
Item {
    id: view

    // Ctrl+wheel and zoomIn/zoomOut go by this much a notch.
    readonly property real step: 1.25
    readonly property real largest: 8

    // The picture's own size, kept while a new one loads.
    property size imageSize: Qt.size(0, 0)
    // It follows the view's size.
    property bool fitted: true
    // The zoom while not fitted.
    property real chosen: 1
    readonly property real fitZoom: imageSize.width > 0 && imageSize.height > 0 ? Math.min(1, width / imageSize.width, height / imageSize.height) : 1
    // The picture's scale: 1 is its own size.
    readonly property real zoom: fitted ? fitZoom : chosen
    // The picture couldn't be decoded: cut short as it is written, or a
    // kind Qt can't read.
    readonly property bool failed: picture.status === Image.Error

    // Where the view was, for a picture shown again to come back to.
    property bool keeping: false
    property point kept: Qt.point(0, 0)

    // Shows `url`: with `keepView`, at the zoom and place it had (the same
    // file read again), else fitted.
    function show(url, keepView) {
        view.keeping = keepView
        view.kept = Qt.point(flick.contentX, flick.contentY)
        if (!keepView)
            view.fitted = true
        picture.source = url
    }

    function fit() {
        view.fitted = true
    }
    function actualSize() {
        zoomAt(1 / view.zoom, Qt.point(width / 2, height / 2))
    }
    function zoomIn() {
        zoomAt(view.step, Qt.point(width / 2, height / 2))
    }
    function zoomOut() {
        zoomAt(1 / view.step, Qt.point(width / 2, height / 2))
    }

    // A point of the view, in the picture's own pixels.
    function mapToPicture(at) {
        return Qt.point((flick.contentX + at.x - picture.x) / view.zoom, (flick.contentY + at.y - picture.y) / view.zoom)
    }

    // Zooms by `factor`, keeping the picture's pixel at `at` (in the view) where it is.
    function zoomAt(factor, at) {
        if (view.imageSize.width <= 0)
            return
        const pixel = mapToPicture(at)
        view.chosen = Math.max(Math.min(0.1, view.fitZoom), Math.min(view.largest, view.zoom * factor))
        view.fitted = false
        moveTo(picture.x + pixel.x * view.zoom - at.x, picture.y + pixel.y * view.zoom - at.y)
    }

    // Puts the view's corner at `x`, `y` of the content, within it.
    function moveTo(x, y) {
        flick.contentX = Math.max(0, Math.min(flick.contentWidth - flick.width, x))
        flick.contentY = Math.max(0, Math.min(flick.contentHeight - flick.height, y))
    }

    clip: true

    Flickable {
        id: flick

        anchors.fill: parent
        // Not in a QQC2.ScrollView: its wheel handling stalls on a fast
        // high-resolution wheel (see WheelScroller).
        QQC2.ScrollBar.vertical: VisibleScrollBar {}
        QQC2.ScrollBar.horizontal: VisibleScrollBar {}

        WheelScroller {
            target: flick
            zooms: true
            onZoomed: (notches, at) => view.zoomAt(Math.pow(view.step, notches), at)
        }

        contentWidth: Math.max(width, picture.width)
        contentHeight: Math.max(height, picture.height)
        boundsBehavior: Flickable.StopAtBounds

        Image {
            id: picture

            visible: !view.failed
            // Centred while smaller than the view.
            x: Math.max(0, (flick.width - width) / 2)
            y: Math.max(0, (flick.height - height) / 2)
            width: view.imageSize.width * view.zoom
            height: view.imageSize.height * view.zoom
            asynchronous: true
            // The old picture stays until the new one is there: no flash on Reload.
            retainWhileLoading: true
            smooth: true
            mipmap: true
            fillMode: Image.Stretch

            onStatusChanged: {
                if (status !== Image.Ready)
                    return
                view.imageSize = sourceSize
                if (view.keeping)
                    view.moveTo(view.kept.x, view.kept.y)
                view.keeping = false
            }
        }

        HoverHandler {
            cursorShape: flick.contentWidth > flick.width || flick.contentHeight > flick.height ? Qt.OpenHandCursor : Qt.ArrowCursor
        }
    }
}
