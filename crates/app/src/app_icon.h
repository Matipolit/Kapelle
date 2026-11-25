#pragma once

#include <QGuiApplication>
#include <QIcon>

namespace kapelle {

inline void set_app_icon()
{
    QGuiApplication::setDesktopFileName(QStringLiteral("kapelle"));
    QGuiApplication::setWindowIcon(QIcon(QStringLiteral(":/kapelle/icons/kapelle.svg")));
}

} // namespace kapelle
