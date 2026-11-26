// See activities.rs.

#include "kapelle/src/activities.h"
#include "kapelle/src/activities.rs.h"
#include "kapelle/src/activities_watcher.h"

#include <QCoreApplication>
#include <QDBusConnection>
#include <QDBusMessage>
#include <QStringList>

namespace kapelle {

namespace {

const QString service = QStringLiteral("org.kde.ActivityManager");
const QString path = QStringLiteral("/ActivityManager/Activities");
const QString interface = QStringLiteral("org.kde.ActivityManager.Activities");
// How long a question to the activity manager may take: it is asked on
// the window's thread.
const int timeout_ms = 1000;

rust::String to_rust(const QString &text)
{
    const QByteArray utf8 = text.toUtf8();
    return rust::String(utf8.constData(), static_cast<std::size_t>(utf8.size()));
}

// The activity manager's answer to `method`, or nothing when it isn't there.
QVariant ask(const QString &method, const QVariantList &arguments = {})
{
    QDBusMessage message = QDBusMessage::createMethodCall(service, path, interface, method);
    message.setArguments(arguments);
    // Only a running one: on another desktop with it installed, asking
    // mustn't start it.
    message.setAutoStartService(false);
    const QDBusMessage reply = QDBusConnection::sessionBus().call(message, QDBus::Block, timeout_ms);
    if (reply.type() != QDBusMessage::ReplyMessage || reply.arguments().isEmpty())
        return {};
    return reply.arguments().first();
}

} // namespace

void ActivityWatcher::currentChanged(const QString &activity)
{
    const QByteArray utf8 = activity.toUtf8();
    activity_changed(rust::Str(utf8.constData(), static_cast<std::size_t>(utf8.size())));
}

void watch_activities()
{
    static ActivityWatcher *watcher = nullptr;
    if (watcher)
        return;
    watcher = new ActivityWatcher(QCoreApplication::instance());
    QDBusConnection::sessionBus().connect(service, path, interface, QStringLiteral("CurrentActivityChanged"), watcher,
                                          SLOT(currentChanged(QString)));
}

rust::String current_activity()
{
    return to_rust(ask(QStringLiteral("CurrentActivity")).toString());
}

rust::Vec<rust::String> list_activities()
{
    rust::Vec<rust::String> out;
    const QStringList ids = ask(QStringLiteral("ListActivities")).toStringList();
    for (const QString &id : ids) {
        out.push_back(to_rust(id));
        out.push_back(to_rust(ask(QStringLiteral("ActivityName"), { id }).toString()));
    }
    return out;
}

} // namespace kapelle
