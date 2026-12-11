pragma Singleton
import QtQml

// In the tests, in place of what the app registers (`cursor_blink.h`): the
// system's blink time.
QtObject {
    property int flashTime: 1000
}
