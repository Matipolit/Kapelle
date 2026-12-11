#pragma once

#include <QGuiApplication>
#include <QJSEngine>
#include <QJSValue>
#include <QStyleHints>
#include <QtQml/qqml.h>

namespace kapelle {

// Text cursors blink in QML, not in Qt (qml/TextCursor.qml). A field
// keeps a blink timer of its own while it has the focus, with a cursor
// delegate too: it draws nothing then, but each blink draws the window
// again, all of it, twice a second for as long as the composer has the
// focus. A blink time of none stops those timers in every field, so the
// system's time is kept for QML first, as `Blink.flashTime` in
// `import kapelle.cursor`.
inline void take_cursor_blink()
{
    QStyleHints *hints = QGuiApplication::styleHints();
    const int time = hints->cursorFlashTime();
    qmlRegisterSingletonType("kapelle.cursor", 1, 0, "Blink", [time](QQmlEngine *, QJSEngine *engine) -> QJSValue {
        QJSValue blink = engine->newObject();
        blink.setProperty(QStringLiteral("flashTime"), time);
        return blink;
    });
    hints->setCursorFlashTime(0);
}

} // namespace kapelle
