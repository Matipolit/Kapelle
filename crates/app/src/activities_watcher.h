// What hears Plasma's activity manager say the current activity changed:
// see activities.rs. A QObject of its own only for its slot, which is what
// a D-Bus signal is delivered to.
#pragma once

#include <QObject>
#include <QString>

namespace kapelle {

class ActivityWatcher : public QObject
{
    Q_OBJECT

public:
    using QObject::QObject;

public Q_SLOTS:
    void currentChanged(const QString &activity);
};

} // namespace kapelle
