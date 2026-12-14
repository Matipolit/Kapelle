// Run with tools/qml-tests.sh.
import QtQuick
import QtQuick.Controls as QQC2
import QtTest
import kapelle
import "../../src/qml"

Item {
    width: 600
    height: 500

    SecretCards {
        id: cards

        width: parent.width
    }

    TestCase {
        name: "SecretCards"
        when: windowShown

        readonly property var sudo: { "id": "a-1", "label": "sudo password", "reason": "to install the package", "placeholder": "your login password" }
        readonly property var router: { "id": "a-2", "label": "router login", "reason": "to read its log", "placeholder": null }

        function init() {
            cards.asks = []
            Backend.given = []
            Backend.refused = []
        }

        // The nth card's item named by what it holds.
        function inCard(index, match) {
            const card = cards.children[index]
            return findIn(card, match)
        }
        function findIn(item, match) {
            if (match(item))
                return item
            const kids = item.children
            for (let i = 0; i < kids.length; i++) {
                const found = findIn(kids[i], match)
                if (found)
                    return found
            }
            return null
        }
        function field(index) {
            return inCard(index, item => item instanceof QQC2.TextField)
        }
        function button(index, text) {
            return inCard(index, item => item instanceof QQC2.Button && item.text === text)
        }
        function texts(index) {
            const found = []
            const walk = item => {
                if (item instanceof QQC2.Label)
                    found.push(item.text)
                for (let i = 0; i < item.children.length; i++)
                    walk(item.children[i])
            }
            walk(cards.children[index])
            return found
        }

        function test_nothing_asked_nothing_shown() {
            compare(cards.visible, false)
        }

        function test_a_card_each_with_label_reason_and_hint() {
            cards.asks = [sudo, router]
            compare(cards.visible, true)
            compare(texts(0).slice(0, 2), ["sudo password", "to install the package"])
            compare(field(0).placeholderText, "your login password")
            compare(field(1).placeholderText, "")
            verify(texts(1).includes("router login"))
        }

        function test_the_field_hides_what_is_typed() {
            cards.asks = [sudo]
            compare(field(0).echoMode, TextInput.Password)
        }

        function test_give_waits_for_something_typed() {
            cards.asks = [sudo]
            compare(button(0, "Give").enabled, false)
            field(0).text = "x"
            compare(button(0, "Give").enabled, true)
        }

        function test_give_sends_and_clears() {
            cards.asks = [sudo]
            field(0).text = "kapelle-test-value"
            button(0, "Give").clicked()
            compare(Backend.given, [["a-1", "kapelle-test-value"]])
            compare(field(0).text, "")
        }

        function test_enter_gives() {
            cards.asks = [sudo]
            field(0).forceActiveFocus()
            keyClick("p")
            keyClick("w")
            keyClick(Qt.Key_Return)
            compare(Backend.given, [["a-1", "pw"]])
            compare(field(0).text, "")
        }

        function test_enter_on_an_empty_field_gives_nothing() {
            cards.asks = [sudo]
            field(0).forceActiveFocus()
            keyClick(Qt.Key_Return)
            compare(Backend.given, [])
        }

        function test_refuse_tells_which() {
            cards.asks = [sudo, router]
            field(1).text = "half typed"
            button(1, "Refuse").clicked()
            compare(Backend.refused, ["a-2"])
            compare(Backend.given, [])
        }

        function test_two_cards_are_answered_each_on_its_own() {
            cards.asks = [sudo, router]
            field(0).text = "one"
            field(1).text = "two"
            button(1, "Give").clicked()
            compare(Backend.given, [["a-2", "two"]])
        }

        // A thread switched or a card answered: nothing typed comes back.
        function test_typed_text_is_gone_when_the_asks_change() {
            cards.asks = [sudo, router]
            field(0).text = "half typed"
            cards.asks = [sudo]
            compare(field(0).text, "")
            field(0).text = "again"
            cards.asks = []
            cards.asks = [sudo]
            compare(field(0).text, "")
            // Nor can undo bring it back.
            field(0).forceActiveFocus()
            keySequence(StandardKey.Undo)
            compare(field(0).text, "")
        }
    }
}
