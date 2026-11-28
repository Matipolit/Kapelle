// Run with tools/qml-tests.sh.
import QtQuick
import QtTest
import "../../src/qml"

Item {
    width: 600
    height: 600

    ImageView {
        id: view

        width: 400
        height: 400
    }

    TestCase {
        name: "ImageView"
        when: windowShown

        readonly property url wide: Qt.resolvedUrl("data/wide.png")

        // Each test starts on the 800×400 picture, fitted in a 400×400 view.
        function init() {
            view.width = 400
            view.show(wide, false)
            tryVerify(() => view.imageSize.width === 800)
            compare(view.fitted, true)
        }

        function test_fits_and_never_enlarges() {
            fuzzyCompare(view.zoom, 0.5, 0.001)
            view.width = 2000
            // Fitted, but never past its own size.
            fuzzyCompare(view.zoom, 1, 0.001)
            view.width = 400
            fuzzyCompare(view.zoom, 0.5, 0.001)
        }

        function test_zoom_and_back() {
            view.zoomIn()
            fuzzyCompare(view.zoom, 0.625, 0.001)
            compare(view.fitted, false)
            // Zoomed, the window's size doesn't change it.
            view.width = 300
            fuzzyCompare(view.zoom, 0.625, 0.001)
            view.width = 400
            view.actualSize()
            fuzzyCompare(view.zoom, 1, 0.001)
            view.fit()
            compare(view.fitted, true)
            fuzzyCompare(view.zoom, 0.5, 0.001)
        }

        function test_zoom_keeps_the_pixel_under_the_pointer() {
            view.actualSize()
            const before = view.mapToPicture(Qt.point(100, 120))
            view.zoomAt(2, Qt.point(100, 120))
            const after = view.mapToPicture(Qt.point(100, 120))
            fuzzyCompare(after.x, before.x, 1)
            fuzzyCompare(after.y, before.y, 1)
        }

        // Reload keeps the zoom; another file starts fitted.
        function test_show_keeps_or_fits() {
            view.zoomIn()
            view.show(wide, true)
            fuzzyCompare(view.zoom, 0.625, 0.001)
            view.show(wide, false)
            compare(view.fitted, true)
        }

        // A picture that can't be decoded (cut short as it is written) says so.
        function test_a_broken_picture_fails() {
            view.show(Qt.resolvedUrl("data/broken.png"), true)
            tryVerify(() => view.failed)
            view.show(wide, false)
            tryVerify(() => !view.failed)
        }

        function test_ctrl_wheel_zooms_at_the_pointer() {
            view.actualSize()
            const was = view.zoom
            const before = view.mapToPicture(Qt.point(150, 200))
            mouseWheel(view, 150, 200, 0, 120, Qt.NoButton, Qt.ControlModifier, 0)
            verify(view.zoom > was, `zoom ${view.zoom} after ${was}`)
            const after = view.mapToPicture(Qt.point(150, 200))
            fuzzyCompare(after.x, before.x, 1)
            fuzzyCompare(after.y, before.y, 1)
        }
    }
}
