// Run with tools/qml-tests.sh.
import QtQuick
import QtQuick.Controls as QQC2
import QtTest
import kapelle
import "../../src/qml"

Item {
    width: 600
    height: 500

    // Stands in for the composer's text area.
    QQC2.TextField {
        id: composer

        y: 400
        width: parent.width
    }

    // Another field of the window: a thread's title being renamed, say.
    QQC2.TextField {
        id: rename

        y: 450
        width: parent.width
    }

    SecretCards {
        id: cards

        width: parent.width
        composer: composer
    }

    TestCase {
        name: "SecretCards"
        when: windowShown

        readonly property var sudo: { "id": "a-1", "label": "sudo password", "reason": "to install the package", "placeholder": "your login password" }
        readonly property var router: { "id": "a-2", "label": "router login", "reason": "to read its log", "placeholder": null }

        function init() {
            cards.asks = []
            cards.threadId = ""
            cards.covered = false
            composer.text = ""
            rename.text = ""
            composer.forceActiveFocus()
            Backend.given = []
            Backend.refused = []
            // What the cards do later about the focus is done before the test.
            wait(0)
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

        // A new ask takes the focus from an empty composer: what the user
        // types next is the secret, not a message to the agent.
        function test_a_new_ask_takes_the_focus_from_an_empty_composer() {
            cards.threadId = "t1"
            wait(0)
            composer.forceActiveFocus()
            cards.asks = [sudo]
            tryVerify(() => field(0).activeFocus)
            // Another after it: the newest card has it.
            cards.asks = [sudo, router]
            tryVerify(() => field(1).activeFocus)
            keyClick("p")
            keyClick(Qt.Key_Return)
            compare(Backend.given, [["a-2", "p"]])
            compare(composer.text, "")
        }

        function test_a_new_ask_leaves_a_composer_being_typed_in() {
            cards.threadId = "t1"
            wait(0)
            composer.forceActiveFocus()
            keyClick("h")
            keyClick("i")
            cards.asks = [sudo]
            wait(50)
            verify(composer.activeFocus)
            verify(!field(0).activeFocus)
            keyClick("!")
            compare(composer.text, "hi!")
        }

        // One answered, the rest stay where they were: nothing new to type.
        function test_an_ask_that_goes_moves_no_focus() {
            cards.threadId = "t1"
            cards.asks = [sudo, router]
            wait(0)
            composer.forceActiveFocus()
            cards.asks = [router]
            wait(50)
            verify(composer.activeFocus)
        }

        // Back to the thread (from the settings, say): to its first card.
        function test_take_focus_goes_to_the_first_card_if_there_is_one() {
            cards.threadId = "t1"
            wait(0)
            verify(!cards.takeFocus())
            verify(composer.activeFocus)
            cards.asks = [sudo, router]
            wait(0)
            composer.forceActiveFocus()
            verify(cards.takeFocus())
            verify(field(0).activeFocus)
        }

        // Typing elsewhere, the user goes on typing there: a title being
        // renamed would lose its focus, be cancelled, and the rest of it go
        // into the card.
        function test_a_new_ask_leaves_another_field_being_typed_in() {
            cards.threadId = "t1"
            wait(0)
            rename.forceActiveFocus()
            keyClick("a")
            cards.asks = [sudo]
            wait(50)
            verify(rename.activeFocus)
            verify(!field(0).activeFocus)
            keyClick("b")
            compare(rename.text, "ab")
        }

        // Nothing has the focus (the card given went with it): the new one
        // takes it.
        function test_a_new_ask_takes_the_focus_no_one_has() {
            cards.threadId = "t1"
            cards.asks = [sudo]
            tryVerify(() => field(0).activeFocus)
            cards.asks = []
            wait(0)
            cards.asks = [router]
            tryVerify(() => field(0).activeFocus)
        }

        // With the settings or the reader over the chat, the cards are on a
        // page out of sight: the focus stays on the layer.
        function test_a_covered_card_takes_no_focus() {
            cards.covered = true
            cards.threadId = "t1"
            composer.forceActiveFocus()
            cards.asks = [sudo]
            wait(50)
            verify(composer.activeFocus)
            cards.asks = [sudo, router]
            wait(50)
            verify(composer.activeFocus)
        }

        // A thread opened with asks: its first card, even over a draft.
        function test_a_thread_opened_with_asks_focuses_its_first_card() {
            composer.text = "a draft"
            cards.threadId = "t2"
            composer.forceActiveFocus()
            cards.asks = [sudo, router]
            tryVerify(() => field(0).activeFocus)
        }

        function test_a_thread_opened_without_asks_leaves_the_composer() {
            cards.threadId = "t1"
            cards.asks = [sudo]
            wait(0)
            cards.threadId = "t3"
            composer.forceActiveFocus()
            cards.asks = []
            wait(50)
            verify(composer.activeFocus)
            // Another opened without asks, as was the last; an ask that
            // comes later, while a message is being typed, leaves it there.
            cards.threadId = "t4"
            wait(50)
            verify(composer.activeFocus)
            composer.text = "typing"
            cards.asks = [router]
            wait(50)
            verify(composer.activeFocus)
        }
    }
}
