#include "app_main.h"

#include <QApplication>
#include <QDir>
#include <QIcon>
#include <QLibraryInfo>
#include <QQmlApplicationEngine>
#include <QQuickStyle>
#include <QQuickWindow>
#include <QTimer>
#include <QUrl>

// The Plasma style is used when it is installed (it needs QApplication, since it
// draws through QStyle). Elsewhere, e.g. on Niri or Hyprland without
// qqc2-desktop-style, Qt's own default style is left alone.
static void pickStyle()
{
    if (!qEnvironmentVariableIsEmpty("QT_QUICK_CONTROLS_STYLE")) {
        return;
    }
    const QDir imports(QLibraryInfo::path(QLibraryInfo::QmlImportsPath));
    if (imports.exists(QStringLiteral("org/kde/desktop"))) {
        QQuickStyle::setStyle(QStringLiteral("org.kde.desktop"));
    }
}

// PRINTWALL_GRAB=out.png saves the window after PRINTWALL_GRAB_DELAY ms
// (default 6000) and quits; PRINTWALL_SIZE=WxH sets the window size first.
// Used to check layouts at different window shapes.
static void setUpGrab(QQmlApplicationEngine &engine)
{
    auto *window = qobject_cast<QQuickWindow *>(engine.rootObjects().constFirst());
    if (!window) {
        return;
    }
    const QStringList size = qEnvironmentVariable("PRINTWALL_SIZE").split(QLatin1Char('x'));
    if (size.size() == 2) {
        window->resize(size[0].toInt(), size[1].toInt());
    }
    const QString path = qEnvironmentVariable("PRINTWALL_GRAB");
    if (path.isEmpty()) {
        return;
    }
    bool ok = false;
    int delay = qEnvironmentVariableIntValue("PRINTWALL_GRAB_DELAY", &ok);
    QTimer::singleShot(ok ? delay : 6000, window, [window, path] {
        window->grabWindow().save(path);
        QCoreApplication::quit();
    });
}

int printwall_run_app()
{
    static int argc = 1;
    static char name[] = "printwall";
    static char *argv[] = {name, nullptr};

    QApplication app(argc, argv);
    QApplication::setOrganizationDomain(QStringLiteral("printwall.org"));
    QApplication::setApplicationName(QStringLiteral("printwall"));
    QApplication::setApplicationDisplayName(QStringLiteral("PrintWall"));
    QApplication::setDesktopFileName(QStringLiteral("org.printwall.PrintWall"));
    QApplication::setWindowIcon(QIcon::fromTheme(QStringLiteral("camera-web")));
    pickStyle();

    QQmlApplicationEngine engine;
    engine.load(QUrl(QStringLiteral("qrc:/qt/qml/org/printwall/app/qml/Main.qml")));
    if (engine.rootObjects().isEmpty()) {
        return 1;
    }
    setUpGrab(engine);
    return QApplication::exec();
}
