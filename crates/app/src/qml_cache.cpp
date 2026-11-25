// See qml_cache.rs. Does what the loader qmlcachegen writes for Qt's own
// builds does, for compiled files that come from Rust instead of C++ arrays.

#include "kapelle/src/qml_cache.h"

#include <QDir>
#include <QHash>
#include <QString>
#include <QUrl>
#include <QtQml/qqmlprivate.h>

namespace kapelle {

namespace {

// Nothing is compiled to C++, only to bytecode (see build.rs).
const QQmlPrivate::AOTCompiledFunction no_functions[] = { { 0, 0, nullptr, nullptr } };

// By resource path. Filled before the hook is registered and never changed
// after, so what lookup() returns stays put.
QHash<QString, QQmlPrivate::CachedQmlUnit> &units()
{
    static QHash<QString, QQmlPrivate::CachedQmlUnit> units;
    return units;
}

const QQmlPrivate::CachedQmlUnit *lookup(const QUrl &url)
{
    if (url.scheme() != QLatin1String("qrc"))
        return nullptr;
    QString path = QDir::cleanPath(url.path());
    if (!path.startsWith(QLatin1Char('/')))
        path.prepend(QLatin1Char('/'));
    const auto found = units().constFind(path);
    return found == units().cend() ? nullptr : &found.value();
}

} // namespace

void add_qml_unit(rust::Str path, rust::Slice<const std::uint8_t> data)
{
    const auto *unit = reinterpret_cast<const QV4::CompiledData::Unit *>(data.data());
    units().insert(QString::fromUtf8(path.data(), qsizetype(path.size())), { unit, no_functions, nullptr });
}

void register_qml_cache()
{
    QQmlPrivate::RegisterQmlUnitCacheHook hook;
    hook.structVersion = 0;
    hook.lookupCachedQmlUnit = &lookup;
    QQmlPrivate::qmlregister(QQmlPrivate::QmlUnitCacheHookRegistration, &hook);
}

} // namespace kapelle
