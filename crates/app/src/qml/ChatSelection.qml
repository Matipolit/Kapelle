import QtQuick

// One selection over a list's rows, so that a drag can go from a heading
// into the text under it, through code, and over the next messages.
//
// Each row of the chat is a TextEdit of its own (a paragraph, a list, code),
// and Qt's selection stays in one. This lies over the list and takes the
// presses that fall on a row's text: the selection is kept here, by row and
// place in its text, and each row shows its part of it (`show`). A press
// elsewhere, and any other button, goes on to what is under it.
//
// A row takes part with `selectable` (its TextEdit), `index` and, for links
// in it, `openLink(link)`; it calls `show(row)` when it is made, when its
// index or text changes, and at `updated`.
MouseArea {
    id: area

    required property ListView view
    // A row's `{kind, text}` by its index, rows out of view too; null past
    // the end. What is copied is read from here.
    property var rowAt: index => null
    // The kinds of rows that have text to select.
    readonly property var kinds: ["text", "code", "detail", "diff"]

    // Where the selection began and where it is now: a row's index and a
    // place in its text (`end`: wherever the text ends).
    property int anchorRow: -1
    property int anchorPos: 0
    property int focusRow: -1
    property int focusPos: 0
    readonly property int end: 2147483647
    readonly property bool empty: anchorRow < 0 || (anchorRow === focusRow && anchorPos === focusPos)

    // The selection moved: rows show it again.
    signal updated()
    signal copyRequested(string text)
    // A press of the mouse has selected `text`: for the middle button.
    signal selectionMade(string text)

    acceptedButtons: Qt.LeftButton
    // A MouseArea sets the arrow from the start, and the topmost cursor is
    // the one shown: without it, the rows' own (the I-beam over text, the
    // hand over a link) show through.
    Component.onCompleted: cursorShape = undefined

    // In a list laid out from the bottom up the rows read from the highest
    // index down.
    readonly property int step: view.verticalLayoutDirection === ListView.BottomToTop ? -1 : 1

    // Whether row `a` comes before row `b`, reading down.
    function before(a, b) {
        return step > 0 ? a < b : a > b
    }

    // The selection's two ends, the first first.
    function ends() {
        const anchor = { row: anchorRow, pos: anchorPos }
        const focus = { row: focusRow, pos: focusPos }
        return before(focusRow, anchorRow) || (focusRow === anchorRow && focusPos < anchorPos) ? [focus, anchor] : [anchor, focus]
    }

    // The part of row `index` that is selected, as [start, end] in a text
    // `length` long; null for none.
    function range(index, length) {
        if (empty)
            return null
        const [first, last] = ends()
        if (before(index, first.row) || before(last.row, index))
            return null
        const start = index === first.row ? Math.min(first.pos, length) : 0
        const stop = index === last.row ? Math.min(last.pos, length) : length
        return start < stop ? [start, stop] : null
    }

    // Shows a row's part of the selection.
    function show(row) {
        const edit = row.selectable
        // Selecting changes the text, as far as `textChanged` goes, and a row
        // shows the selection again when its text changes: not from in here.
        if (!edit || showing)
            return
        showing = true
        const part = range(row.index, edit.length)
        if (part)
            edit.select(part[0], part[1])
        else if (edit.selectionStart !== edit.selectionEnd)
            edit.deselect()
        showing = false
    }
    property bool showing: false

    function clear() {
        if (anchorRow < 0)
            return
        anchorRow = -1
        focusRow = -1
        updated()
    }

    // The selected text, the rows' parts a blank line apart.
    function text() {
        if (empty)
            return ""
        const [first, last] = ends()
        const parts = []
        for (let index = first.row; !before(last.row, index); index += step) {
            if (!load(index))
                continue
            const part = range(index, scratch.length)
            if (!part)
                continue
            scratch.select(part[0], part[1])
            // As Qt's own copying makes plain text: rich text's lines and
            // paragraphs end in Unicode's separators, a table's cells in the
            // marks of its frames; with the line breaks at either end left
            // out.
            parts.push(scratch.selectedText.replace(/[\u2028\u2029\ufdd0\ufdd1]/g, "\n").replace(/\u00a0/g, " ").replace(/^\n+|\n+$/g, ""))
        }
        return parts.join("\n\n")
    }

    function copy() {
        if (!empty)
            copyRequested(text())
    }

    // Rows are read through this, to copy what isn't in view and to find
    // words and paragraphs in them.
    TextEdit {
        id: scratch

        // What it was given, as `text` reads back otherwise for rich text.
        property string source
        visible: false
    }

    // Puts row `index` into `scratch`; false for a row with no text.
    function load(index) {
        const row = rowAt(index)
        if (!row || !kinds.includes(row.kind))
            return false
        const format = row.kind === "text" ? TextEdit.RichText : TextEdit.PlainText
        // As CodeRow shows it: without the last line's end.
        const text = row.kind === "code" && row.text.endsWith("\n") ? row.text.slice(0, -1) : row.text
        if (scratch.textFormat !== format || scratch.source !== text) {
            scratch.textFormat = format
            scratch.text = text
            scratch.source = text
        }
        return true
    }

    // The word, or the paragraph, at a place in row `index`, as [start,
    // end]: as Qt's TextEdit finds them, for two clicks and for three.
    function around(index, pos, unit) {
        if (!load(index))
            return [pos, pos]
        pos = Math.min(pos, scratch.length)
        if (unit === "word") {
            scratch.cursorPosition = pos
            scratch.selectWord()
            return [scratch.selectionStart, scratch.selectionEnd]
        }
        // A paragraph ends where its text does, a list's item, a table's
        // cell or a line of code: each a place of its own in the text.
        scratch.select(0, scratch.length)
        const all = scratch.selectedText
        const ends = /[\n\u2029\ufdd0\ufdd1]/
        let start = pos
        let stop = pos
        while (start > 0 && !ends.test(all[start - 1]))
            start--
        while (stop < all.length && !ends.test(all[stop]))
            stop++
        return [start, stop]
    }

    // -- The mouse

    // The row at a point of the area, and the point in its text; null over
    // no row, or one with no text.
    function rowUnder(x, y) {
        const at = mapToItem(view.contentItem, x, y)
        const row = view.itemAt(at.x, at.y)
        if (!row || !row.selectable)
            return null
        const edit = row.selectable
        const inText = mapToItem(edit, x, y)
        return { row: row, edit: edit, x: inText.x, y: inText.y, inside: edit.contains(inText) }
    }

    // The place under a point of the area, as {row, pos}; null over no row.
    // Over a row with no text: the edge of the nearest one with text towards
    // the anchor, so that going past a message's first line takes all of it.
    function placeAt(x, y) {
        const inView = Math.max(0, Math.min(height - 1, y))
        const at = mapToItem(view.contentItem, x, inView)
        const index = view.indexAt(at.x, at.y)
        if (index < 0)
            return null
        const under = rowUnder(x, inView)
        if (under)
            return { row: index, pos: under.edit.positionAt(under.x, under.y) }
        const up = before(index, anchorRow)
        for (let n = index; n !== anchorRow; n += up ? step : -step) {
            const row = rowAt(n)
            if (row && kinds.includes(row.kind))
                return { row: n, pos: up ? 0 : end, edge: true }
        }
        return { row: anchorRow, pos: up ? 0 : end, edge: true }
    }

    // Clicks one after another in the same place: two take a word, three a
    // paragraph, and a drag from there goes on by words or paragraphs.
    property int clicks: 0
    // What a drag takes in: `letter`, `word` or `paragraph`; and for the
    // last two, the one it started from, in the anchor's row.
    property string unit: "letter"
    property int unitStart: 0
    property int unitEnd: 0
    property real clickedAt: 0
    property point clickedWhere
    // The press, until the mouse has gone far enough for a drag.
    property point pressedWhere
    property bool dragging: false

    onPressed: mouse => {
        const under = rowUnder(mouse.x, mouse.y)
        if (!under || !under.inside) {
            mouse.accepted = false
            clear()
            return
        }
        forceActiveFocus()
        const now = Date.now()
        const near = Math.abs(mouse.x - clickedWhere.x) <= Qt.styleHints.startDragDistance && Math.abs(mouse.y - clickedWhere.y) <= Qt.styleHints.startDragDistance
        clicks = now - clickedAt <= Qt.styleHints.mouseDoubleClickInterval && near ? clicks + 1 : 1
        clickedAt = now
        clickedWhere = Qt.point(mouse.x, mouse.y)
        pressedWhere = clickedWhere
        dragging = false

        const index = under.row.index
        const pos = under.edit.positionAt(under.x, under.y)
        if ((mouse.modifiers & Qt.ShiftModifier) && anchorRow >= 0) {
            unit = "letter"
            focusRow = index
            focusPos = pos
        } else if (clicks >= 2) {
            unit = clicks === 2 ? "word" : "paragraph"
            ;[unitStart, unitEnd] = around(index, pos, unit)
            anchorRow = focusRow = index
            anchorPos = unitStart
            focusPos = unitEnd
        } else {
            unit = "letter"
            anchorRow = focusRow = index
            anchorPos = focusPos = pos
        }
        updated()
    }

    onPositionChanged: mouse => {
        if (!dragging) {
            if (Math.abs(mouse.x - pressedWhere.x) < Qt.styleHints.startDragDistance && Math.abs(mouse.y - pressedWhere.y) < Qt.styleHints.startDragDistance)
                return
            dragging = true
        }
        reach(mouse.x, mouse.y)
    }

    onReleased: mouse => {
        // What is selected can be pasted with the middle button, as from any
        // text: also when it was a click that added to it.
        if (!empty)
            selectionMade(text())
        if (dragging || clicks !== 1 || (mouse.modifiers & Qt.ShiftModifier))
            return
        const under = rowUnder(mouse.x, mouse.y)
        const link = under ? under.edit.linkAt(under.x, under.y) : ""
        if (link !== "" && under.row.openLink)
            under.row.openLink(link)
    }

    onCanceled: dragging = false

    // Takes the selection's moving end to a point of the area: after two
    // or three clicks, to the end of the word or paragraph there, with all
    // of the one the drag started from.
    function reach(x, y) {
        const place = placeAt(x, y)
        if (!place)
            return
        let anchor = anchorPos
        let focus = place.pos
        if (unit !== "letter") {
            const [start, stop] = place.edge ? [place.pos, place.pos] : around(place.row, place.pos, unit)
            const back = before(place.row, anchorRow) || (place.row === anchorRow && start < unitStart)
            anchor = back ? unitEnd : unitStart
            focus = back ? start : stop
        }
        if (place.row === focusRow && focus === focusPos && anchor === anchorPos)
            return
        anchorPos = anchor
        focusRow = place.row
        focusPos = focus
        updated()
    }

    // Held above or below the list, the list scrolls, faster further out.
    Timer {
        interval: 16
        repeat: true
        running: area.pressed && area.dragging && (area.mouseY < 0 || area.mouseY > area.height)
        onTriggered: {
            const view = area.view
            const out = area.mouseY < 0 ? area.mouseY : area.mouseY - area.height
            const first = view.originY - view.topMargin
            const last = Math.max(first, view.originY + view.contentHeight + view.bottomMargin - view.height)
            view.contentY = Math.max(first, Math.min(last, view.contentY + Math.max(-40, Math.min(40, out / 2))))
            area.reach(area.mouseX, area.mouseY)
        }
    }

    // -- The keys

    Keys.onPressed: event => {
        if (event.matches(StandardKey.Copy) && !empty) {
            copy()
            event.accepted = true
        } else if (event.key === Qt.Key_Escape && !empty) {
            clear()
            event.accepted = true
        }
    }

    // -- The rows changing

    Connections {
        target: area.view.model

        function onRowsInserted(parent, first, last) {
            const count = last - first + 1
            if (area.anchorRow >= first)
                area.anchorRow += count
            if (area.focusRow >= first)
                area.focusRow += count
        }

        function onRowsRemoved(parent, first, last) {
            const count = last - first + 1
            const gone = row => row >= first && row <= last
            if (gone(area.anchorRow) || gone(area.focusRow)) {
                area.clear()
                return
            }
            if (area.anchorRow > last)
                area.anchorRow -= count
            if (area.focusRow > last)
                area.focusRow -= count
        }

        function onModelReset() {
            area.clear()
        }
    }
}
